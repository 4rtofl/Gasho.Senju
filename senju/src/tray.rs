// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju on Windows, in the notification area (4rtofl/Gasho.Epic#1087): one for a registration, its settings
//! from senju-settings.json (the arguments of a start win over them), and the icon's menu, which stops and starts it,
//! changes the settings and keeps them, registers it again and has it connect again.
//!
//! Opened without arguments (`resident`: a double click, the start at logon), it registers first when it has no
//! registration, and does not end when the Gasho server turns it away: it tells the person (a notification) and opens
//! the window to register (a process of its own, 4rtofl/Gasho.Epic#1453), or waits for "つなぎ直す". Started as `run`, it
//! ends with the error, as it did; without a console to tell, the error is shown in a window (main).
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use gasho_senju_core::credentials::{Credentials, credentials_path, load_credentials, register, save_credentials};
use gasho_senju_core::hub::{self, Backoff, Connect, End};
use gasho_senju_core::record::{self, Record};
use gasho_senju_core::senju::Senju;
use gasho_senju_core::update::{UPDATED_ENV, Updater};
use gasho_senju_windows::app::{self, Ended, Registering, Single};
use gasho_senju_windows::settings::{self, Settings};
use gasho_senju_windows::{Handle, Menu, MenuState, Options as WindowsOptions, Pick, Windows};
use tokio::sync::mpsc;

use super::{Failure, begin, hostname, run_args, stop_key};

/// How long after the menu's "再開する" the person's touch does not stop gasho-senju: their hand is still on the mouse.
const QUIET_AFTER_RESUME: Duration = Duration::from_secs(3);

/// How long a gasho-senju that an update started waits for the one it replaced to end.
const REPLACED_ENDS_WITHIN: Duration = Duration::from_secs(30);

/// What the menu asks of the connection.
enum Ask {
    /// Connect with this registration (made again: it is kept already).
    Connect(Credentials),
    /// Connect again with the registration there is.
    Reconnect,
}

/// The program behind the icon's menu.
struct Tray {
    senju: OnceLock<Arc<Senju>>,
    windows: OnceLock<Handle>,
    /// Where the settings are kept, and the record when it is on.
    settings: PathBuf,
    log_path: Option<PathBuf>,
    log: AtomicBool,
    registration: PathBuf,
    /// Why it stopped connecting, for the menu's line: it offers "つなぎ直す" then.
    ended: Mutex<Option<String>>,
    /// A window of the menu's is open (one at a time).
    window_open: AtomicBool,
    /// The Gasho server turned the registration away, and the person has not had the window to register since: it opens
    /// once the window that is open closes.
    register_waits: AtomicBool,
    asks: mpsc::UnboundedSender<Ask>,
}

impl Tray {
    fn handle(&self) -> Option<&Handle> {
        self.windows.get()
    }

    fn tell(&self, title: &str, text: &str, warning: bool) {
        if let Some(h) = self.handle() {
            h.notify(title, text, warning);
        }
    }

    /// Writes what the menu changed into the settings' file.
    fn keep(&self, f: impl FnOnce(&mut Settings)) {
        if let Err(e) = settings::update(&self.settings, f) {
            gasho_senju_core::log_warn!("the settings were not kept: {e}");
            self.tell(
                "設定を残せませんでした",
                &format!("今は変えましたが、次の起動では元に戻ります（{e}）。"),
                true,
            );
        }
    }

    /// Opens a window of the menu's on a thread of its own, unless one is open.
    fn open(self: &Arc<Self>, f: impl FnOnce(&Arc<Tray>) + Send + 'static) {
        if self.window_open.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            f(&me);
            me.window_open.store(false, Ordering::SeqCst);
            me.open_waiting_register();
        });
    }

    /// Opens the window to register for a registration that the Gasho server does not know: now, or once the window that
    /// is open closes.
    fn open_register_rejected(self: &Arc<Self>) {
        self.register_waits.store(true, Ordering::SeqCst);
        self.open_waiting_register();
    }

    fn open_waiting_register(self: &Arc<Self>) {
        if self.register_waits.load(Ordering::SeqCst) {
            self.open_register(true);
        }
    }

    /// The window to register again, a process of its own: the registration it made is connected with. `rejected`: the
    /// Gasho server does not know the one there is.
    fn open_register(self: &Arc<Self>, rejected: bool) {
        self.open(move |me| {
            let ended = app::open_register_window(rejected);
            me.register_waits.store(false, Ordering::SeqCst);
            match ended {
                Ended::Registered => match load_credentials(&me.registration) {
                    Ok(c) => {
                        let _ = me.asks.send(Ask::Connect(c));
                    }
                    Err(e) => me.tell("新しい登録を読めませんでした", &e, true),
                },
                Ended::Closed => {}
                Ended::Broken => me.tell(
                    "登録のウィンドウが途中で終わりました",
                    "今の登録のまま動いています。登録し直すときは、通知領域のアイコンのメニューの「登録し直す」をもう一度選んでください。",
                    true,
                ),
                Ended::NotOpened(why) => app::message_box(&app::register_by_command(&why, true), true),
            }
        });
    }

    fn open_stop_key(self: &Arc<Self>) {
        let Some(h) = self.handle().cloned() else { return };
        self.open(move |me| {
            let current = h.stop_key();
            let apply = h.clone();
            if let Some(keys) = app::stop_key_window(&current, Box::new(move |c| apply.set_stop_key(c))) {
                me.keep(|s| s.stop_key = Some(keys));
            }
        });
    }

    fn line(&self) -> String {
        let Some(senju) = self.senju.get() else {
            return "起動しています".into();
        };
        let ended = self.ended.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let connection = match ended {
            Some(why) => format!("つながっていません（{why}）"),
            None if senju.is_connected() => "Gasho サーバーにつながっています".into(),
            None => "Gasho サーバーにつながっていません".into(),
        };
        if let Some(why) = senju.stop_reason() {
            format!("{connection}・止まっています（{why}）")
        } else if senju.waits_for_person().is_some() {
            format!("{connection}・人の操作を待っています")
        } else {
            connection
        }
    }
}

/// The process of the window to register (`app::REGISTER_WINDOW`, which `app::open_register_window` starts): registers
/// with what the person fills in, and keeps the registration in its file. It starts with what the registration there is
/// says.
pub(crate) fn register_window(args: &[String]) -> Result<(), String> {
    let rejected = match args {
        [] => false,
        [a] if a == app::REJECTED => true,
        _ => return Err(format!("{}: unknown arguments", app::REGISTER_WINDOW)),
    };
    let file = credentials_path();
    let now = load_credentials(&file).ok();
    let start = Registering {
        server: now.as_ref().map(|c| c.server.clone()).unwrap_or_default(),
        name: now.as_ref().map_or_else(hostname, |c| c.name.clone()),
        again: now.is_some(),
        why: rejected.then(|| {
            "Gasho サーバーが、この登録を知らないと答えました。新しい登録のコードで登録し直してください。".into()
        }),
    };
    app::register_window(
        start,
        Arc::new(register),
        Box::new(move |c| save_credentials(&file, c).map_err(|e| format!("{}: {e}", file.display()))),
    )
}

/// The menu holds the program in an `Arc` of its own: `Menu` is what the Windows part keeps.
struct TrayMenu(Arc<Tray>);

impl Menu for TrayMenu {
    fn state(&self) -> MenuState {
        let t = &self.0;
        MenuState {
            line: t.line(),
            stopped: t.senju.get().is_some_and(|s| s.is_stopped()),
            log: t.log.load(Ordering::SeqCst),
            at_logon: app::at_logon(),
            reconnect: t.ended.lock().unwrap_or_else(|e| e.into_inner()).is_some(),
        }
    }

    fn pick(&self, pick: Pick) {
        let t = &self.0;
        let (Some(senju), Some(h)) = (t.senju.get(), t.handle()) else {
            return;
        };
        match pick {
            Pick::Stop => senju.stop("メニューから止めました"),
            Pick::Resume => {
                h.quiet_for(QUIET_AFTER_RESUME);
                senju.resume();
            }
            Pick::StopKey => t.open_stop_key(),
            Pick::Mark(on) => {
                h.set_mark(on);
                t.keep(|s| s.mark = on);
            }
            Pick::TouchStop(on) => {
                h.set_touch_stop(on);
                t.keep(|s| s.touch_stop = on);
            }
            Pick::Log(on) => {
                senju.record().set_path(if on { t.log_path.clone() } else { None });
                t.log.store(on, Ordering::SeqCst);
                t.keep(|s| s.log = on);
            }
            Pick::AtLogon(on) => {
                if let Err(e) = app::set_at_logon(on) {
                    t.tell("ログオン時の起動を変えられませんでした", &e, true);
                }
            }
            Pick::Register => t.open_register(false),
            Pick::Reconnect => {
                let _ = t.asks.send(Ask::Reconnect);
            }
        }
    }
}

/// Runs gasho-senju on Windows until it is ended (from its icon, or Ctrl+C in its console).
pub(crate) fn run(args: &[String], resident: bool, console: bool) -> Result<(), Failure> {
    let a = run_args(args)?;
    if a.display.is_some() {
        return Err(
            "--display is for X11: on Windows, gasho-senju shows every screen of the desktop"
                .to_string()
                .into(),
        );
    }
    let _ = &a.desktop;
    if let Some(why) = app::elevated() {
        return Err(why.into());
    }
    let file = credentials_path();
    let instance = app::instance(&file);
    // Started by an update in place of the one that ran: that one ends as soon as it has started this one.
    let only = if std::env::var_os(UPDATED_ENV).is_some() {
        app::single_within(&instance, REPLACED_ENDS_WITHIN)
    } else {
        app::single(&instance)
    };
    match only {
        Single::Only => {}
        Single::Running => {
            let told = app::tell_running(&instance);
            if !resident {
                return Err(format!(
                    "another gasho-senju runs with the registration in {}: run only one of them",
                    file.display()
                )
                .into());
            }
            gasho_senju_core::log_info!("another one runs already");
            if !told && !console {
                app::message_box(
                    "gasho-senju はもう動いています。登録のウィンドウが開いていれば、そちらで登録してください。",
                    false,
                );
            }
            return Ok(());
        }
        Single::Unknown(why) => return Err(why.into()),
    }
    begin(&a.log);

    let settings_file = settings::path(&file);
    let (kept, unread) = match settings::load(&settings_file) {
        Ok(s) => (s, None),
        Err(e) => {
            gasho_senju_core::log_warn!("the settings do not read, the defaults are used: {e}");
            (Settings::default(), Some(e))
        }
    };
    let combo = match a.stop_key.as_deref().or(kept.stop_key.as_deref()) {
        Some(k) => stop_key(k)?,
        None => WindowsOptions::default().stop_key,
    };
    let log_path = match &a.log {
        Some(Some(p)) => Some(p.clone()),
        _ => record::default_path(),
    };
    let log_on = match &a.log {
        Some(p) => p.is_some(),
        None => kept.log,
    };

    let credentials = match load_credentials(&file) {
        Ok(c) => c,
        Err(_) if resident => match app::open_register_window(false) {
            Ended::Registered => load_credentials(&file)?,
            Ended::Closed => return Ok(()),
            Ended::Broken => {
                return Err(
                    "登録のウィンドウが途中で終わったので、登録できていません。gasho-senju をもう一度開いてください。"
                        .to_string()
                        .into(),
                );
            }
            // The window's own words may be among them: the log has why without them.
            Ended::NotOpened(why) => {
                return Err(Failure {
                    said: app::register_by_command(&why, false),
                    shown_only: true,
                });
            }
        },
        Err(e) => return Err(e.into()),
    };

    // Whether Gasho can update it where it is installed, and the arguments it starts again with.
    let update = Updater::here();
    let again: Vec<String> = std::env::args().skip(1).collect();

    let (asks, mut asked) = mpsc::unbounded_channel();
    let tray = Arc::new(Tray {
        senju: OnceLock::new(),
        windows: OnceLock::new(),
        settings: settings_file,
        log_path: log_path.clone(),
        log: AtomicBool::new(log_on),
        registration: file.clone(),
        ended: Mutex::new(None),
        window_open: AtomicBool::new(false),
        register_waits: AtomicBool::new(false),
        asks,
    });
    let o = WindowsOptions {
        stop_key: combo,
        mark: a.mark.unwrap_or(kept.mark),
        touch_stop: a.touch_stop.unwrap_or(kept.touch_stop),
        menu: Some(Arc::new(TrayMenu(tray.clone()))),
        instance: Some(instance),
        ..WindowsOptions::default()
    };
    let record = match log_path.filter(|_| log_on) {
        Some(p) => Record::at(p),
        None => Record::none(),
    };
    let slot = tray.clone();
    let senju = Senju::start(
        move |events| {
            let w = Windows::open(o, events)?;
            let _ = slot.windows.set(w.handle());
            Ok(w)
        },
        a.options.clone(),
        record,
    )?;
    let _ = tray.senju.set(senju.clone());
    if let Some(e) = unread {
        tray.tell(
            "設定を読めませんでした",
            &format!("既定の設定で動いています（{e}）。"),
            true,
        );
    }
    gasho_senju_core::log_info!(
        "for \"{}\" ({}), the Gasho server at {}",
        credentials.name,
        credentials.device_id,
        credentials.server
    );

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        // Without a console (or its Ctrl+C), it ends from its icon only.
        let ctrl_c = async {
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        tokio::pin!(ctrl_c);
        let mut credentials = credentials;
        loop {
            *tray.ended.lock().unwrap_or_else(|e| e.into_inner()) = None;
            // Connecting again tells anew whether the Gasho server knows the registration.
            tray.register_waits.store(false, Ordering::SeqCst);
            let connect = Connect {
                credentials: credentials.clone(),
                file: Some(file.clone()),
                backoff: Backoff::default(),
                update: Some(update.clone()),
                host: Some(gasho_senju_core::machine::host()),
                logs: gasho_senju_core::logs::Logs::here(),
            };
            let end = tokio::select! {
                end = hub::run(senju.clone(), connect) => end,
                ask = asked.recv() => {
                    senju.set_connected(false);
                    match ask {
                        Some(Ask::Connect(c)) => credentials = c,
                        Some(Ask::Reconnect) => {}
                        None => return Ok(()),
                    }
                    continue;
                }
                _ = &mut ctrl_c => return Ok(()),
            };
            senju.set_connected(false);
            let why = match end {
                // An update from Gasho put a newer gasho-senju in this one's place: it is started, and this one ends.
                End::Updated(version) => match update.restart(&again) {
                    Ok(()) => return Ok(()),
                    Err(why) => {
                        update.fail(&version, &why);
                        tray.tell("更新した gasho-senju を起動できませんでした", &why, true);
                        continue;
                    }
                },
                End::Rejected(why) => {
                    if !resident {
                        return Err(format!(
                            "the Gasho server does not know this registration ({why}): register gasho-senju again"
                        )
                        .into());
                    }
                    tray.tell(
                        "Gasho サーバーが、この登録を知りません",
                        "登録し直してください。登録のウィンドウを開きます。",
                        true,
                    );
                    tray.open_register_rejected();
                    "Gasho サーバーが登録を知りません"
                }
                End::Replaced(why) => {
                    if !resident {
                        return Err(format!(
                            "another gasho-senju with this registration connected ({why}): run only one of them"
                        )
                        .into());
                    }
                    tray.tell(
                        "ほかの gasho-senju に置き換えられました",
                        "同じ登録の gasho-senju が、ほかの所でつながりました。こちらでつなぎ直すときは、通知領域のアイコンのメニューの「つなぎ直す」を選んでください。",
                        true,
                    );
                    "ほかの gasho-senju に置き換えられました"
                }
            };
            *tray.ended.lock().unwrap_or_else(|e| e.into_inner()) = Some(why.into());
            tokio::select! {
                ask = asked.recv() => match ask {
                    Some(Ask::Connect(c)) => credentials = c,
                    Some(Ask::Reconnect) => {}
                    None => return Ok(()),
                },
                _ = &mut ctrl_c => return Ok(()),
            }
        }
    })
}
