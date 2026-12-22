// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju's part for Wayland (4rtofl/Gasho.Epic#782), on GNOME 45 and KDE Plasma 6.1 or later (wlroots' desktops
//! have no RemoteDesktop portal): a session of the RemoteDesktop portal with a ScreenCast on it. Its screens come by
//! PipeWire, input goes by the portal (the pointer in each screen's logical coordinates, keys as keysyms), and what the
//! keyboard cannot type (Japanese, for one) is pasted, the clipboard put back after.
//!
//! The first time, the desktop asks the person whether gasho-senju may see and use the screen: gasho-senju waits,
//! and says it waits for the person (needsHuman). It asks to keep the consent (persist_mode 2) and keeps the restore
//! token the desktop gives, so that the next time it comes back without asking. gasho-senju never answers the
//! question itself.
//!
//! What X11's part has and this does not: Wayland lets no client see the person's input or take a key for itself, so
//! there is no stop key and no stop on the person's touch. The person stops gasho-senju by ending the sharing where the
//! desktop shows it (GNOME's top bar, KDE's notification), and the desktop's own mark says that the screen is shared.
#![cfg(target_os = "linux")]
pub mod capture;
pub mod clipboard;
pub mod hyprland;
pub mod portal;

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

use ashpd::desktop::remote_desktop::Axis;
use futures_util::StreamExt;
use gasho_senju_core::image::Frame;
use gasho_senju_core::keys::{self, Combo, Key, Modifier, Named};
use gasho_senju_core::platform::{Button, Display, Event, Events, Failure, Platform, Result};
use gasho_senju_core::protocol::SenjuPlatform;
use gasho_senju_x11::keysym;

use crate::capture::Capture;
use crate::clipboard::Clipboard;
use crate::portal::{Live, NotStarted, StreamInfo};

/// gasho-senju's app ID: the portals know it by this, with its .desktop file.
pub const APP_ID: &str = "local.gasho.senju";

/// What can be set.
#[derive(Clone, Debug)]
pub struct Options {
    /// Where the restore token is kept: $XDG_STATE_HOME/gasho/senju-wayland.token when None.
    pub token: Option<PathBuf>,
    /// What pastes: Ctrl+V.
    pub paste: Combo,
    /// Between the keys of a text the keyboard has.
    pub key_interval: Duration,
    /// Puts gasho-senju's .desktop file in $XDG_DATA_HOME/applications, for its app ID.
    pub desktop_file: bool,
    /// The stop key asked of the desktop (GlobalShortcuts): Ctrl+Alt+Shift+S.
    pub stop_key: Combo,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            token: None,
            paste: keys::parse_combo("ctrl+v").expect("the paste key reads"),
            key_interval: Duration::from_millis(10),
            desktop_file: true,
            stop_key: keys::parse_combo("ctrl+alt+shift+s").expect("the stop key reads"),
        }
    }
}

/// How far the session is.
#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// Asking the desktop; `asked`: long enough that the desktop must be asking the person.
    Starting {
        asked: bool,
    },
    Ready,
    Denied,
    Failed(String),
    /// The session ended (the person ended the sharing).
    Ended,
}

const ASKING: &str = "デスクトップが、gasho-senju に画面を見せて操作させてよいかを人に聞いています。人がデスクトップの問いに答えてください（次からは聞かずに戻ります）。";
const DENIED: &str = "デスクトップの問いで、gasho-senju に画面を見せて操作させることが許されませんでした。許すときは、人が gasho-senju を起動し直して、問いに答えてください。";
const ENDED: &str =
    "人がデスクトップで画面の共有を止めました。また使わせるときは、人が gasho-senju を起動し直してください。";
/// What the desktop shows the person of the stop key.
pub(crate) const STOP_DESCRIPTION: &str = "gasho-senju を止める（止まっているときは、また動かす）";
/// The stop key pressed this soon after gasho-senju's own input may be that input's doing: it stops, but does not
/// start again.
pub(crate) const OWN_INPUT: Duration = Duration::from_millis(500);

pub(crate) const LOCKED: &str = "画面がロックされています。人が画面のロックを解いてください。";

struct Inner {
    rt: tokio::runtime::Runtime,
    phase: Mutex<Phase>,
    changed: Condvar,
    live: OnceLock<Live>,
    capture: OnceLock<Capture>,
    /// The screens, with their stream's PipeWire node.
    displays: Mutex<Vec<(Display, u32)>>,
    clipboard: Mutex<Option<Clipboard>>,
    bus: Option<ashpd::zbus::Connection>,
    events: Events,
    options: Options,
    /// KDE's portal takes a wheel's turn as a distance, not as notches.
    kde: bool,
    /// The last input not yet seen in a screenshot: the next screenshot waits a while for a frame newer than it.
    input_at: Mutex<Option<Instant>>,
    /// The last input sent.
    sent_at: Mutex<Option<Instant>>,
    /// The stop key the desktop gave (GlobalShortcuts), when it gave one gasho-senju can read.
    stop_key: Mutex<Option<Combo>>,
}

/// The Wayland part.
pub struct Wayland {
    s: Arc<Inner>,
}

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

/// gasho-senju's .desktop file: the portals read its app ID's name from it.
fn desktop_file(exe: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Gasho Senju\nComment=Shows this desktop's screens to Gasho's sessions and sends them their input\nExec={exe} run\nIcon=preferences-desktop-remote-desktop\nTerminal=false\nNoDisplay=true\nCategories=Utility;\n"
    )
}

/// Puts gasho-senju's .desktop file in place, unless it is there as it should be.
pub(crate) fn put_desktop_file() -> std::result::Result<(), String> {
    let Some(dir) = data_home().map(|d| d.join("applications")) else {
        return Err("no HOME".into());
    };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let want = desktop_file(&exe.to_string_lossy());
    let file = dir.join(format!("{APP_ID}.desktop"));
    if std::fs::read_to_string(&file).ok().as_deref() == Some(want.as_str()) {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(&file, want).map_err(|e| format!("{}: {e}", file.display()))
}

/// The screens of the streams, in the order of where they are (top to bottom, left to right).
fn displays_of(streams: &[StreamInfo], frame_size: impl Fn(u32) -> Option<(u32, u32)>) -> Vec<(Display, u32)> {
    let mut sorted: Vec<&StreamInfo> = streams.iter().collect();
    sorted.sort_by_key(|s| s.position.map(|(x, y)| (y, x)).unwrap_or_default());
    let mut out: Vec<(Display, u32)> = sorted
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let frame = frame_size(s.node);
            let (w, h) = s
                .size
                .filter(|(w, h)| *w > 0 && *h > 0)
                .map(|(w, h)| (w as u32, h as u32))
                .or(frame)
                .unwrap_or((1, 1));
            let (x, y) = s.position.unwrap_or_default();
            let scale = frame
                .map(|(fw, _)| f64::from(fw) / f64::from(w))
                .filter(|sc| (sc - 1.0).abs() > 0.01);
            (
                Display {
                    id: i.to_string(),
                    name: None,
                    primary: x == 0 && y == 0,
                    x,
                    y,
                    width: w,
                    height: h,
                    scale,
                },
                s.node,
            )
        })
        .collect();
    if !out.iter().any(|(d, _)| d.primary)
        && let Some((d, _)) = out.first_mut()
    {
        d.primary = true;
    }
    if out.iter().filter(|(d, _)| d.primary).count() > 1 {
        for (d, _) in out.iter_mut().skip(1) {
            d.primary = false;
        }
    }
    out
}

/// Characters typed as keys: the keyboard has these everywhere. A text with any other is pasted.
pub(crate) fn typeable(c: char) -> bool {
    matches!(c, ' '..='~' | '\n' | '\t' | '\r')
}

/// Result of probing `xdg-desktop-portal` for `RemoteDesktop` and `ScreenCast` without touching `ashpd`'s cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortalProbe {
    Available,
    Missing,
    Error(String),
}

/// Probes whether the desktop exposes `RemoteDesktop` (with keyboard and pointer) and `ScreenCast`.
/// Uses a private `zbus` connection so dropping this temporary runtime never poisons `ashpd`'s process-global
/// cached connection.
pub fn probe_remote_desktop() -> PortalProbe {
    let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("wayland-portal-probe")
        .enable_all()
        .build()
    else {
        return PortalProbe::Error("cannot start portal probe runtime".into());
    };
    rt.block_on(async {
        let probe = async {
            let conn = match ashpd::zbus::Connection::session().await {
                Ok(c) => c,
                Err(e) => return PortalProbe::Error(format!("cannot connect to session D-Bus ({e})")),
            };
            for iface in [
                "org.freedesktop.portal.RemoteDesktop",
                "org.freedesktop.portal.ScreenCast",
            ] {
                let Ok(proxy) = ashpd::zbus::Proxy::new(
                    &conn,
                    "org.freedesktop.portal.Desktop",
                    "/org/freedesktop/portal/desktop",
                    iface,
                )
                .await
                else {
                    return PortalProbe::Error(format!("cannot create proxy for {iface}"));
                };
                if let Err(e) = proxy.get_property::<u32>("version").await {
                    let msg = e.to_string();
                    if is_missing_interface(&msg) {
                        return PortalProbe::Missing;
                    }
                    return PortalProbe::Error(format!("cannot query {iface} ({msg})"));
                }
            }
            let Ok(remote_proxy) = ashpd::zbus::Proxy::new(
                &conn,
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.RemoteDesktop",
            )
            .await
            else {
                return PortalProbe::Error("cannot create proxy for RemoteDesktop".into());
            };
            match remote_proxy.get_property::<u32>("AvailableDeviceTypes").await {
                Ok(devices) => {
                    // DeviceType::KEYBOARD (1) | DeviceType::POINTER (2)
                    if devices & 0b11 != 0b11 {
                        return PortalProbe::Missing;
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    if is_missing_interface(&msg) {
                        return PortalProbe::Missing;
                    }
                    return PortalProbe::Error(format!("cannot query AvailableDeviceTypes ({msg})"));
                }
            }
            PortalProbe::Available
        };
        tokio::time::timeout(Duration::from_secs(3), probe)
            .await
            .unwrap_or_else(|_| PortalProbe::Error("portal probe timed out".into()))
    })
}

fn is_missing_interface(msg: &str) -> bool {
    msg.contains("UnknownInterface")
        || msg.contains("No such interface")
        || msg.contains("ServiceUnknown")
        || msg.contains("InvalidArgs")
}

impl Wayland {
    /// Asks the portals for a session, and starts waiting for the desktop's answer (which may be the person's).
    pub fn open(options: Options, events: Events) -> std::result::Result<Wayland, String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Err("no Wayland display: WAYLAND_DISPLAY is not set".into());
        }
        if options.desktop_file
            && let Err(e) = put_desktop_file()
        {
            eprintln!(
                "gasho-senju: cannot put the .desktop file of {APP_ID} ({e}); the desktop may not name gasho-senju"
            );
        }
        trigger_of(&options.stop_key).map_err(|e| format!("--stop-key: {e}"))?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("wayland-portal")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let bus = rt.block_on(async {
            portal::register(APP_ID).await;
            portal::check().await?;
            Ok::<_, String>(ashpd::zbus::Connection::session().await.ok())
        })?;
        let kde = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .split(':')
            .any(|d| d.eq_ignore_ascii_case("KDE"));
        let s = Arc::new(Inner {
            rt,
            phase: Mutex::new(Phase::Starting { asked: false }),
            changed: Condvar::new(),
            live: OnceLock::new(),
            capture: OnceLock::new(),
            displays: Mutex::default(),
            clipboard: Mutex::default(),
            bus,
            events,
            options,
            kde,
            input_at: Mutex::new(None),
            sent_at: Mutex::new(None),
            stop_key: Mutex::new(None),
        });
        let me = s.clone();
        s.rt.spawn(async move { me.start().await });
        Ok(Wayland { s })
    }
}

impl Inner {
    fn token_path(&self) -> PathBuf {
        self.options.token.clone().unwrap_or_else(portal::default_token_path)
    }

    fn set_phase(&self, p: Phase) {
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = p;
        self.changed.notify_all();
    }

    async fn start(self: Arc<Inner>) {
        let token_path = self.token_path();
        let token = portal::load_token(&token_path);
        // The desktop asks the person when it has no consent kept: it takes a while, so it is said.
        let me = self.clone();
        let asking = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let mut p = me.phase.lock().unwrap_or_else(|e| e.into_inner());
            if *p == (Phase::Starting { asked: false }) {
                *p = Phase::Starting { asked: true };
                drop(p);
                me.changed.notify_all();
                (me.events)(Event::NeedsHuman(Some(ASKING.into())));
            }
        });
        let started = portal::start(token.as_deref()).await;
        let (live, new_token, fd) = match started {
            Ok(s) => s,
            Err(NotStarted::Denied) => {
                asking.abort();
                eprintln!("gasho-senju: the desktop did not let gasho-senju see and use the screen");
                self.set_phase(Phase::Denied);
                (self.events)(Event::NeedsHuman(Some(DENIED.into())));
                return;
            }
            Err(NotStarted::Failed(e)) => {
                asking.abort();
                return self.fail(e);
            }
        };
        match new_token {
            Some(t) => {
                if let Err(e) = portal::save_token(&token_path, &t) {
                    eprintln!(
                        "gasho-senju: cannot keep the restore token in {} ({e}): the desktop will ask again next time",
                        token_path.display()
                    );
                }
            }
            None => eprintln!("gasho-senju: the desktop gave no restore token: it will ask again next time"),
        }
        // The stop key: the desktop may ask the person too.
        let stop = self.take_stop_key().await;
        asking.abort();
        let nodes: Vec<u32> = live.streams.iter().map(|s| s.node).collect();
        let streams = live.streams.clone();
        let capture = match tokio::task::spawn_blocking(move || Capture::start(fd, nodes)).await {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => return self.fail(e),
            Err(e) => return self.fail(e.to_string()),
        };
        // The first frames say the screens' sizes in pixels.
        let first = streams.clone();
        let capture = tokio::task::spawn_blocking(move || {
            for s in &first {
                let _ = capture.frame(s.node, Duration::from_secs(3));
            }
            capture
        })
        .await
        .expect("the first frames are waited for");
        *self.displays.lock().unwrap_or_else(|e| e.into_inner()) = displays_of(&streams, |n| capture.size(n));
        let _ = self.capture.set(capture);
        let _ = self.live.set(live);
        self.set_phase(Phase::Ready);
        eprintln!(
            "gasho-senju: the desktop shares {} screen(s) with gasho-senju",
            streams.len()
        );
        (self.events)(Event::NeedsHuman(None));
        (self.events)(Event::ScreensChanged);
        if let Some(stop) = stop {
            let me = self.clone();
            tokio::spawn(async move { me.listen(stop).await });
        }

        // Until the session ends: the person ended the sharing (or the desktop did).
        let live = self.live.get().expect("the session is there");
        if let Ok(closed) = live.session.receive_closed().await {
            let mut closed = std::pin::pin!(closed);
            closed.next().await;
        }
        eprintln!("gasho-senju: the desktop ended the sharing");
        self.set_phase(Phase::Ended);
        (self.events)(Event::Stop("人がデスクトップで画面の共有を止めました".into()));
    }

    /// Asks the desktop for the stop key. Without one (no GlobalShortcuts portal, as on GNOME 45 to 47, or the person
    /// said no), the person stops gasho-senju by ending the desktop's sharing.
    async fn take_stop_key(&self) -> Option<portal::StopKey> {
        let trigger = trigger_of(&self.options.stop_key).expect("the stop key was read at the start");
        let got = portal::stop_key(&trigger, STOP_DESCRIPTION).await;
        let (combo, said) = stop_key_given(
            &self.options.stop_key,
            &trigger,
            got.as_ref().map(|k| k.trigger.as_str()).map_err(String::as_str),
        );
        eprintln!("gasho-senju: {said}");
        (self.events)(Event::Note(said));
        *self.stop_key.lock().unwrap_or_else(|e| e.into_inner()) = combo;
        got.ok()
    }

    /// Until the session ends: the stop key pressed is the core's.
    async fn listen(&self, stop: portal::StopKey) {
        let activated = match stop.portal.receive_activated().await {
            Ok(a) => a,
            Err(e) => {
                eprintln!("gasho-senju: the stop key is not heard ({e})");
                return;
            }
        };
        let mut activated = std::pin::pin!(activated);
        while let Some(a) = activated.next().await {
            // gasho-senju has one session of the portal: its shortcut is the stop key.
            if a.shortcut_id() != portal::STOP_SHORTCUT {
                continue;
            }
            let own = self
                .sent_at
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some_and(|t| t.elapsed() < OWN_INPUT);
            (self.events)(Event::StopKey { person: !own });
        }
    }

    fn fail(&self, e: String) {
        eprintln!("gasho-senju: the desktop's session did not start: {e}");
        let why =
            format!("デスクトップで画面の共有を始められませんでした（{e}）。人が gasho-senju を起動し直してください。");
        self.set_phase(Phase::Failed(e));
        (self.events)(Event::NeedsHuman(Some(why)));
    }

    /// Waits a moment for a session that is starting (without asking the person) to be there.
    fn settled_phase(&self) -> Phase {
        let p = self.phase.lock().unwrap_or_else(|e| e.into_inner());
        let (p, _) = self
            .changed
            .wait_timeout_while(p, Duration::from_secs(3), |p| *p == Phase::Starting { asked: false })
            .unwrap_or_else(|e| e.into_inner());
        p.clone()
    }

    fn waiting(&self) -> Option<String> {
        match self.settled_phase() {
            Phase::Ready => None,
            Phase::Starting { .. } => Some(ASKING.into()),
            Phase::Denied => Some(DENIED.into()),
            Phase::Ended => Some(ENDED.into()),
            Phase::Failed(e) => Some(format!(
                "デスクトップで画面の共有を始められませんでした（{e}）。人が gasho-senju を起動し直してください。"
            )),
        }
    }

    fn live(&self) -> Result<&Live> {
        if let Some(why) = self.waiting() {
            return Err(Failure::NeedsHuman(why));
        }
        self.live.get().ok_or_else(|| Failure::NeedsHuman(ASKING.into()))
    }

    fn input(&self, f: impl AsyncFnOnce(&Live) -> ashpd::Result<()>) -> Result<()> {
        let live = self.live()?;
        let sent = self.rt.block_on(f(live));
        // When the desktop has it: what it shows of it comes after.
        let now = Some(Instant::now());
        *self.input_at.lock().unwrap_or_else(|e| e.into_inner()) = now;
        *self.sent_at.lock().unwrap_or_else(|e| e.into_inner()) = now;
        sent.map_err(|e| Failure::Failed(format!("the RemoteDesktop portal: {e}")))
    }

    fn keysym(&self, sym: u32, down: bool) -> Result<()> {
        self.input(async |l| l.keysym(sym, down).await)
    }

    fn clipboard(&self) -> Result<std::sync::MutexGuard<'_, Option<Clipboard>>> {
        let mut c = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if c.is_none() {
            *c = Some(
                Clipboard::open(APP_ID).map_err(|e| Failure::Failed(format!("クリップボードを使えません（{e}）。")))?,
            );
        }
        Ok(c)
    }

    fn paste(&self, text: &str, stopped: &dyn Fn() -> bool) -> Result<()> {
        let guard = self.clipboard()?;
        let clip = guard.as_ref().expect("the clipboard is open");
        clip.put(text)
            .map_err(|e| Failure::Failed(format!("貼るための文をクリップボードに置けませんでした（{e}）。")))?;
        let pasted = (|| {
            if stopped() {
                return Err(Failure::Stopped);
            }
            let syms: Vec<u32> = self.options.paste.iter().map(keysym::of_key).collect();
            let mut down = Vec::new();
            let mut out = Ok(());
            for s in &syms {
                if let Err(e) = self.keysym(*s, true) {
                    out = Err(e);
                    break;
                }
                down.push(*s);
                sleep(Duration::from_millis(20));
            }
            for s in down.iter().rev() {
                let _ = self.keysym(*s, false);
            }
            out
        })();
        if let Err(e) = clip.put_back() {
            eprintln!("gasho-senju: could not put back what was on the clipboard: {e}");
        }
        pasted
    }
}

impl Platform for Wayland {
    fn platform(&self) -> SenjuPlatform {
        SenjuPlatform::Wayland
    }

    fn displays(&self) -> Result<Vec<Display>> {
        Ok(self
            .s
            .displays
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(d, _)| d.clone())
            .collect())
    }

    fn capture(&self, display: &Display) -> Result<Frame> {
        self.s.live()?;
        let node = self
            .s
            .displays
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(d, _)| d.id == display.id)
            .map(|(_, n)| *n)
            .ok_or_else(|| Failure::Failed(format!("画面 {} はもうありません。", display.id)))?;
        let capture = self.s.capture.get().ok_or_else(|| Failure::NeedsHuman(ASKING.into()))?;
        // After an input, the first screenshot waits for the screen to settle (the frames that show what the input did
        // to stop coming); the next ones take the last frame.
        let after = self.s.input_at.lock().unwrap_or_else(|e| e.into_inner()).take();
        capture
            .frame_after(node, after, Duration::from_secs(2))
            .map_err(Failure::Failed)
    }

    fn move_to(&self, x: i32, y: i32) -> Result<()> {
        let (node, lx, ly) = {
            let ds = self.s.displays.lock().unwrap_or_else(|e| e.into_inner());
            let inside =
                |d: &Display| (d.x..d.x + d.width as i32).contains(&x) && (d.y..d.y + d.height as i32).contains(&y);
            let Some((d, n)) = ds.iter().find(|(d, _)| inside(d)).or(ds.first()) else {
                return Err(Failure::Failed("画面が見つかりません。".into()));
            };
            let lx = (x - d.x).clamp(0, d.width as i32 - 1);
            let ly = (y - d.y).clamp(0, d.height as i32 - 1);
            (*n, f64::from(lx), f64::from(ly))
        };
        self.s.input(async |l| l.motion(node, lx, ly).await)
    }

    fn button(&self, button: Button, down: bool) -> Result<()> {
        // Linux's BTN_LEFT, BTN_RIGHT and BTN_MIDDLE.
        let code = match button {
            Button::Left => 0x110,
            Button::Right => 0x111,
            Button::Middle => 0x112,
        };
        self.s.input(async |l| l.button(code, down).await)
    }

    fn wheel(&self, dx: i32, dy: i32) -> Result<()> {
        if self.s.kde {
            // A notch of a wheel is 15 of its distance.
            return self
                .s
                .input(async |l| l.wheel_by(f64::from(dx) * 15.0, f64::from(dy) * 15.0).await);
        }
        if dy != 0 {
            self.s.input(async |l| l.wheel_steps(Axis::Vertical, dy).await)?;
        }
        if dx != 0 {
            self.s.input(async |l| l.wheel_steps(Axis::Horizontal, dx).await)?;
        }
        Ok(())
    }

    fn key(&self, key: &Key, down: bool) -> Result<()> {
        if let Key::Char(c) = key
            && !typeable(*c)
        {
            return Err(Failure::Unsupported(format!(
                "「{c}」のキーはありません。キーで押せるのはキーボードにある字だけです。字は type_text で打ってください。"
            )));
        }
        self.s.keysym(keysym::of_key(key), down)
    }

    fn type_text(&self, text: &str, stopped: &dyn Fn() -> bool) -> Result<()> {
        if !text.chars().all(typeable) {
            return self.s.paste(&text.replace("\r\n", "\n"), stopped);
        }
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            if stopped() {
                return Err(Failure::Stopped);
            }
            let sym = keysym::of_char(c);
            self.s.keysym(sym, true)?;
            self.s.keysym(sym, false)?;
            sleep(self.s.options.key_interval);
        }
        Ok(())
    }

    fn typing_time(&self, text: &str) -> Duration {
        if text.chars().all(typeable) {
            (self.s.options.key_interval + Duration::from_millis(5)) * text.chars().count() as u32
        } else {
            Duration::from_secs(5)
        }
    }

    fn needs_human(&self) -> Option<String> {
        if let Some(why) = self.s.waiting() {
            return Some(why);
        }
        let bus = self.s.bus.as_ref()?;
        self.s.rt.block_on(portal::locked(bus)).then(|| LOCKED.to_string())
    }

    fn stop_key(&self) -> Option<Combo> {
        self.s.stop_key.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The stop key the desktop gave (`got`: what it says its keys are, or why there is none), and what the record says
/// of it. Without one, the person stops gasho-senju by ending the desktop's sharing (the core's Event::Stop).
pub(crate) fn stop_key_given(
    asked: &Combo,
    trigger: &str,
    got: std::result::Result<&str, &str>,
) -> (Option<Combo>, String) {
    match got {
        Ok(said) => {
            let combo = combo_of_trigger(said);
            let line = match &combo {
                Some(c) if keys::same_keys(c, asked) => format!("the stop key is {said}"),
                Some(_) => format!("the stop key is {said} (the desktop's, not {trigger} as asked)"),
                None => format!(
                    "the stop key is {said} (the desktop's, which gasho-senju cannot read: commands may press it)"
                ),
            };
            (combo, line)
        }
        Err(why) => (
            None,
            format!("no stop key ({why}): the person stops gasho-senju by ending the desktop's sharing"),
        ),
    }
}

/// The keys as the shortcuts specification writes a trigger ("CTRL+ALT+SHIFT+s"), for the GlobalShortcuts portal.
pub(crate) fn trigger_of(combo: &Combo) -> std::result::Result<String, String> {
    let mut parts = Vec::new();
    for k in combo {
        parts.push(match k {
            Key::Modifier(Modifier::Ctrl) => "CTRL".to_string(),
            Key::Modifier(Modifier::Alt) => "ALT".to_string(),
            Key::Modifier(Modifier::Shift) => "SHIFT".to_string(),
            Key::Modifier(Modifier::Super) => "LOGO".to_string(),
            Key::Char(c) if c.is_ascii_alphanumeric() => c.to_ascii_lowercase().to_string(),
            Key::Named(n) => match n {
                Named::Return => "Return".into(),
                Named::Tab => "Tab".into(),
                Named::Escape => "Escape".into(),
                Named::BackSpace => "BackSpace".into(),
                Named::Delete => "Delete".into(),
                Named::Insert => "Insert".into(),
                Named::Home => "Home".into(),
                Named::End => "End".into(),
                Named::PageUp => "Page_Up".into(),
                Named::PageDown => "Page_Down".into(),
                Named::Left => "Left".into(),
                Named::Right => "Right".into(),
                Named::Up => "Up".into(),
                Named::Down => "Down".into(),
                Named::Space => "space".into(),
                Named::Menu => "Menu".into(),
                Named::CapsLock => "Caps_Lock".into(),
                Named::Print => "Print".into(),
                Named::Pause => "Pause".into(),
                Named::F(i) => format!("F{i}"),
            },
            Key::Char(c) => return Err(format!("on Wayland, a letter, a digit or a named key, not {c:?}")),
        });
    }
    if !combo.iter().any(|k| !matches!(k, Key::Modifier(_))) {
        return Err("name a key besides the modifiers".into());
    }
    Ok(parts.join("+"))
}

/// The keys of what the desktop says a trigger is: KDE writes "Ctrl+Alt+Shift+S", GNOME "Press <ctrl><alt><shift>s"
/// (in the person's language). The first, when it gives more than one ("Ctrl+Alt+S, Meta+S").
fn combo_of_trigger(desc: &str) -> Option<Combo> {
    let first = desc
        .split(|c: char| c.is_whitespace() || c == ',')
        .find(|w| w.contains('+') || w.starts_with('<'))
        .or_else(|| Some(desc.trim()).filter(|d| !d.contains(char::is_whitespace)))?;
    let plain = first.replace('<', "").replace('>', "+");
    let names: Vec<String> = plain
        .split('+')
        .filter(|p| !p.is_empty())
        .map(|p| match p.to_ascii_lowercase().as_str() {
            "control" | "primary" => "ctrl".to_string(),
            "logo" | "meta" | "super" => "super".to_string(),
            "page_up" | "pgup" => "pageup".to_string(),
            "page_down" | "pgdown" => "pagedown".to_string(),
            "caps_lock" => "capslock".to_string(),
            "esc" => "escape".to_string(),
            other => other.to_string(),
        })
        .collect();
    let combo = keys::parse_combo(&names.join("+")).ok()?;
    combo.iter().any(|k| !matches!(k, Key::Modifier(_))).then_some(combo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stop_key_is_asked_as_the_shortcuts_specification_writes_it() {
        let c = |k: &str| keys::parse_combo(k).unwrap();
        assert_eq!(trigger_of(&c("ctrl+alt+shift+s")).unwrap(), "CTRL+ALT+SHIFT+s");
        assert_eq!(trigger_of(&c("super+F12")).unwrap(), "LOGO+F12");
        assert_eq!(trigger_of(&c("ctrl+Page_Down")).unwrap(), "CTRL+Page_Down");
        assert!(trigger_of(&c("ctrl+alt")).is_err());
        assert!(trigger_of(&c("ctrl+/")).is_err());
    }

    #[test]
    fn without_the_global_shortcuts_portal_there_is_no_stop_key_and_the_record_says_why() {
        let asked = keys::parse_combo("ctrl+alt+shift+s").unwrap();
        let (combo, said) = stop_key_given(
            &asked,
            "CTRL+ALT+SHIFT+s",
            Err("this desktop has no GlobalShortcuts portal"),
        );
        assert_eq!(combo, None);
        assert!(said.contains("this desktop has no GlobalShortcuts portal"), "{said}");
        assert!(said.contains("ending the desktop's sharing"), "{said}");

        let (combo, said) = stop_key_given(&asked, "CTRL+ALT+SHIFT+s", Ok("Ctrl+Alt+Shift+S"));
        assert!(keys::same_keys(&combo.unwrap(), &asked));
        assert_eq!(said, "the stop key is Ctrl+Alt+Shift+S");
        // The person chose other keys: those are the stop key, and the record says so.
        let (combo, said) = stop_key_given(&asked, "CTRL+ALT+SHIFT+s", Ok("Ctrl+Alt+G"));
        assert!(keys::same_keys(
            &combo.unwrap(),
            &keys::parse_combo("ctrl+alt+g").unwrap()
        ));
        assert!(said.contains("not CTRL+ALT+SHIFT+s as asked"), "{said}");
    }

    #[test]
    fn what_the_desktop_says_the_stop_key_is_is_read() {
        let c = |k: &str| keys::parse_combo(k).unwrap();
        let asked = c("ctrl+alt+shift+s");
        // KDE's way, GNOME's way, and in another order: the same keys.
        for said in [
            "Ctrl+Alt+Shift+S",
            "<Control><Alt><Shift>s",
            "Shift+Ctrl+Alt+S",
            "CTRL+ALT+SHIFT+s",
        ] {
            let got = combo_of_trigger(said).unwrap_or_else(|| panic!("{said}"));
            assert!(keys::same_keys(&got, &asked), "{said}");
        }
        assert!(keys::same_keys(
            &combo_of_trigger("Meta+F5, Ctrl+F5").unwrap(),
            &c("super+F5")
        ));
        // Something else the person chose.
        assert!(!keys::same_keys(&combo_of_trigger("Ctrl+Alt+G").unwrap(), &asked));
        // What it cannot read.
        assert_eq!(combo_of_trigger(""), None);
        assert_eq!(combo_of_trigger("Ctrl+Alt"), None);
    }

    #[test]
    fn screens_are_in_the_order_of_where_they_are_with_their_scale() {
        let streams = vec![
            StreamInfo {
                node: 50,
                position: Some((1440, 0)),
                size: Some((1280, 1024)),
            },
            StreamInfo {
                node: 40,
                position: Some((0, 0)),
                size: Some((1440, 900)),
            },
        ];
        let ds = displays_of(&streams, |n| (n == 40).then_some((2880, 1800)));
        assert_eq!(
            ds.iter().map(|(d, n)| (d.id.as_str(), *n)).collect::<Vec<_>>(),
            [("0", 40), ("1", 50)]
        );
        assert!(ds[0].0.primary && !ds[1].0.primary);
        assert_eq!((ds[0].0.width, ds[0].0.height, ds[0].0.scale), (1440, 900, Some(2.0)));
        assert_eq!((ds[1].0.x, ds[1].0.scale), (1440, None));

        // Without where and how large: the frame's size, and the first is the main one.
        let ds = displays_of(
            &[StreamInfo {
                node: 7,
                position: None,
                size: None,
            }],
            |_| Some((800, 600)),
        );
        assert_eq!((ds[0].0.width, ds[0].0.height, ds[0].0.primary), (800, 600, true));
    }

    #[test]
    fn screens_without_a_place_do_not_overlap_and_a_point_goes_to_the_stream_it_is_on() {
        let stream = |node, position, size| StreamInfo { node, position, size };
        // Neither says where it is: side by side, in the order they came.
        let ds = displays_of(&[stream(7, None, None), stream(8, None, Some((1280, 1024)))], |n| {
            (n == 7).then_some((800, 600))
        });
        assert_eq!(
            ds.iter().map(|(d, n)| (*n, d.x, d.y, d.primary)).collect::<Vec<_>>(),
            [(7, 0, 0, true), (8, 800, 0, false)]
        );
        assert_eq!(stream_at(&ds, 799, 599), Some((7, 799.0, 599.0)));
        assert_eq!(stream_at(&ds, 800, 0), Some((8, 0.0, 0.0)));
        assert_eq!(stream_at(&ds, 1000, 1000), Some((8, 200.0, 1000.0)));

        // One of them says: the other is beside it.
        let ds = displays_of(
            &[
                stream(7, None, Some((800, 600))),
                stream(9, Some((1440, -100)), Some((1280, 1024))),
                stream(8, Some((0, 0)), Some((1440, 900))),
            ],
            |_| None,
        );
        assert_eq!(
            ds.iter().map(|(d, n)| (*n, d.x, d.y, d.primary)).collect::<Vec<_>>(),
            [(9, 1440, -100, false), (8, 0, 0, true), (7, 2720, 0, false)]
        );
        assert_eq!(stream_at(&ds, 2730, 20), Some((7, 10.0, 20.0)));
        // On none of them: the nearest edge of the first.
        assert_eq!(stream_at(&ds, 0, 5000), Some((9, 0.0, 1023.0)));
        assert_eq!(stream_at(&[], 0, 0), None);
    }

    #[test]
    fn only_what_every_keyboard_has_is_typed_as_keys() {
        assert!("Hello, 1+1=2!\n\t~".chars().all(typeable));
        assert!(!typeable('あ') && !typeable('é') && !typeable('ｶ'));
    }

    #[test]
    fn the_desktop_file_names_the_program() {
        let f = desktop_file("/opt/gasho/gasho-senju");
        assert!(f.starts_with("[Desktop Entry]\n"));
        assert!(f.contains("\nExec=/opt/gasho/gasho-senju run\n"));
        assert!(f.contains("\nName=Gasho Senju\n"));
    }
}
