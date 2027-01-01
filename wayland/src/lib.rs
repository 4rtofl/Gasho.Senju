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
//! A session is of the screens as they were when it started. When they change, the desktop ends the streams of those
//! that did (GNOME) or goes on as before (KDE, when only the scale or the place changes: `outputs` tells): gasho-senju
//! closes the session and opens another with the restore token, and refuses commands meanwhile. GNOME also closes every
//! session as it locks: gasho-senju waits for the person to unlock it, and opens another. A session is gone too when
//! the portals are started again (an update or a crash: `bus` tells), and another takes its place. One that the desktop
//! closes otherwise is one the person ended, and stops gasho-senju.
//!
//! What X11's part has and this does not: Wayland lets no client see the person's input or take a key for itself, so
//! there is no stop on the person's touch, and the stop key is the desktop's to give (GlobalShortcuts). The person also
//! stops gasho-senju by ending the sharing where the desktop shows it (GNOME's top bar, KDE's notification), and the
//! desktop's own mark says that the screen is shared.
#![cfg(target_os = "linux")]
pub mod bus;
pub mod capture;
pub mod clipboard;
pub mod hyprland;
pub mod outputs;
pub mod portal;
pub mod stop_key;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use ashpd::desktop::remote_desktop::Axis;
use ashpd::zbus;
use futures_util::StreamExt;
use gasho_senju_core::image::Frame;
use gasho_senju_core::keys::{self, Combo, Key, Modifier, Named};
use gasho_senju_core::platform::{Button, Display, Event, Events, Failure, Platform, Result};
use gasho_senju_core::protocol::SenjuPlatform;
use gasho_senju_x11::keysym;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use crate::bus::{Portals, path_of};
use crate::capture::Capture;
use crate::clipboard::Clipboard;
use crate::outputs::Outputs;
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
#[derive(Clone)]
enum Phase {
    /// Asking the desktop; `asked`: long enough that the desktop must be asking the person.
    Starting {
        asked: bool,
    },
    Ready(Arc<Sharing>),
    /// The session is over, and another is about to take its place. No one is waited for.
    Reopening,
    /// The session is over as the desktop locked, and another takes its place once the person unlocks it.
    Locked,
    Denied,
    Failed(String),
    /// The session ended (the person ended the sharing).
    Ended,
}

impl Phase {
    /// What the person is waited for to do, if they are.
    fn waits_for(&self) -> Option<String> {
        match self {
            Phase::Ready(_) | Phase::Reopening => None,
            Phase::Starting { .. } => Some(ASKING.into()),
            Phase::Locked => Some(LOCKED.into()),
            Phase::Denied => Some(DENIED.into()),
            Phase::Ended => Some(ENDED.into()),
            Phase::Failed(e) => Some(format!(
                "デスクトップで画面の共有を始められませんでした（{e}）。人が gasho-senju を起動し直してください。"
            )),
        }
    }
}

/// A session that started, with its screens.
struct Sharing {
    live: Live,
    capture: Capture,
    /// The screens, with their stream's PipeWire node.
    displays: Vec<(Display, u32)>,
    /// Which one it is of those there have been, from 1.
    nth: u64,
}

/// How a session came to its end.
enum End {
    /// It is over, and not by the person: why.
    Changed(&'static str),
    /// The desktop closed it.
    Closed,
    /// It did not start: the person said no.
    Denied,
    /// It did not start.
    Failed(String),
}

impl From<NotStarted> for End {
    fn from(e: NotStarted) -> End {
        match e {
            NotStarted::Denied => End::Denied,
            NotStarted::Failed(e) => End::Failed(e),
        }
    }
}

const SCREENS_CHANGED: &str = "the desktop's screens changed";
const PORTAL_AGAIN: &str = "the portal was started again";

const ASKING: &str = "デスクトップが、gasho-senju に画面を見せて操作させてよいかを人に聞いています。人がデスクトップの問いに答えてください（次からは聞かずに戻ります）。";
const DENIED: &str = "デスクトップの問いで、gasho-senju に画面を見せて操作させることが許されませんでした。許すときは、人が gasho-senju を起動し直して、問いに答えてください。";
const ENDED: &str =
    "人がデスクトップで画面の共有を止めました。また使わせるときは、人が gasho-senju を起動し直してください。";
const REOPENING: &str = "画面の構成が変わったか、画面の共有が途切れたので、共有を開き直しています。少し待って、今の画面を撮り直してください。";
const CHANGED: &str =
    "命令の途中で画面の構成が変わったので、続きをしませんでした。今の画面を撮り直してから、やり直してください。";
/// What the desktop shows the person of the stop key.
pub(crate) const STOP_DESCRIPTION: &str = "gasho-senju を止める（止まっているときは、また動かす）";
/// The stop key pressed this soon after gasho-senju's own input may be that input's doing: it stops, but does not
/// start again.
pub(crate) const OWN_INPUT: Duration = Duration::from_millis(500);

pub(crate) const LOCKED: &str = "画面がロックされています。人が画面のロックを解いてください。";

/// The outputs of one change are told one after another, and so are a session's end and its streams': all of it is
/// there once nothing more has been told for this long.
const QUIET: Duration = Duration::from_millis(500);
/// GNOME closes the sessions as its lock comes, and says that it is locked some 300 ms later, with its animation. Not
/// much longer than that: the person who ends the sharing may lock the screen right after, and has ended it.
const LOCK_SEEN: Duration = Duration::from_millis(1500);
/// How often a session that does not start again is tried once more.
const REOPEN_TRIES: u32 = 10;

struct Inner {
    rt: tokio::runtime::Runtime,
    phase: Mutex<Phase>,
    changed: Condvar,
    /// The screens as the last session had them.
    displays: Mutex<Vec<Display>>,
    /// How many sessions have started.
    opened: AtomicU64,
    /// The session that was there as the command under way began (`Sharing::nth`): what it points at is on the screens
    /// of that one.
    began_with: AtomicU64,
    clipboard: Mutex<Option<Clipboard>>,
    portals: Portals,
    events: Events,
    options: Options,
    /// KDE's portal takes a wheel's turn as a distance, not as notches, and KDE says itself whether it is locked.
    kde: bool,
    /// The last input not yet seen in a screenshot: the next screenshot waits a while for a frame newer than it.
    input_at: Mutex<Option<Instant>>,
    /// The last input sent.
    sent_at: Mutex<Option<Instant>>,
    /// The stop key the desktop gave (GlobalShortcuts), when it gave one gasho-senju can read.
    stop_key: Mutex<Option<Combo>>,
    /// It is asked for with the first session of the screens, and kept apart from them after (`stop_key::keep`).
    stop_key_asked: AtomicBool,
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

/// The screens of the streams, in the order of where they are (top to bottom, left to right). Those the desktop says
/// no place of come after them, side by side: input goes to a stream, so where they are only has to tell them apart.
fn displays_of(streams: &[StreamInfo], frame_size: impl Fn(u32) -> Option<(u32, u32)>) -> Vec<(Display, u32)> {
    let mut sorted: Vec<&StreamInfo> = streams.iter().collect();
    sorted.sort_by_key(|s| s.position.map_or((true, 0, 0), |(x, y)| (false, y, x)));
    let mut right = 0;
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
            let (x, y) = s.position.unwrap_or((right, 0));
            right = right.max(x + w as i32);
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

/// The stream a point is on, and where on its screen: on the nearest edge of the first one when it is on none.
fn stream_at(displays: &[(Display, u32)], x: i32, y: i32) -> Option<(u32, f64, f64)> {
    let inside = |d: &Display| (d.x..d.x + d.width as i32).contains(&x) && (d.y..d.y + d.height as i32).contains(&y);
    let (d, node) = displays.iter().find(|(d, _)| inside(d)).or(displays.first())?;
    let lx = (x - d.x).clamp(0, d.width as i32 - 1);
    let ly = (y - d.y).clamp(0, d.height as i32 - 1);
    Some((*node, f64::from(lx), f64::from(ly)))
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
            gasho_senju_core::log_warn!(
                "cannot put the .desktop file of {APP_ID} ({e}); the desktop may not name gasho-senju"
            );
        }
        trigger_of(&options.stop_key).map_err(|e| format!("--stop-key: {e}"))?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("wayland-portal")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let portals = rt.block_on(async {
            let portals = Portals::open(None, APP_ID).await?;
            portal::check(&portals.now().conn).await?;
            Ok::<_, String>(portals)
        })?;
        let kde = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .split(':')
            .any(|d| d.eq_ignore_ascii_case("KDE"));
        let s = Arc::new(Inner {
            rt,
            phase: Mutex::new(Phase::Starting { asked: false }),
            changed: Condvar::new(),
            displays: Mutex::default(),
            opened: AtomicU64::new(0),
            began_with: AtomicU64::new(0),
            clipboard: Mutex::default(),
            portals,
            events,
            options,
            kde,
            input_at: Mutex::new(None),
            sent_at: Mutex::new(None),
            stop_key: Mutex::new(None),
            stop_key_asked: AtomicBool::new(false),
        });
        let outputs = Outputs::new(|| {
            wayland_client::Connection::connect_to_env()
                .map_err(|e| format!("cannot connect to the Wayland display: {e}"))
        });
        let me = s.clone();
        s.rt.spawn(async move { me.run(outputs).await });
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

    /// Keeps a session of the desktop's: opens another when the screens changed, when a lock is over and when the
    /// portal was started again, until the person ends the sharing or has to start gasho-senju again.
    async fn run(self: Arc<Inner>, mut outputs: Outputs) {
        let (mut failed, mut short) = (0, 0);
        loop {
            let began = Instant::now();
            let at = self.portals.now();
            let mut session = None;
            let mut end = tokio::select! {
                biased;
                // Nothing of the session's tells: it only stops working.
                () = self.portals.started_again(&at) => End::Changed(PORTAL_AGAIN),
                end = self.share(&at.conn, &mut outputs, &mut session) => end,
            };
            let mut locked = false;
            if matches!(end, End::Closed) {
                tokio::select! {
                    biased;
                    // It may be back only by the call that asked for the session's end.
                    () = self.portals.started_again(&at) => {}
                    l = self.locked_within(LOCK_SEEN) => locked = l,
                }
            }
            if self.portals.now().portal != at.portal {
                self.set_phase(Phase::Reopening);
                if let Some(session) = &session {
                    self.portals.close(session).await;
                }
                // The session went with the portal: no one ended the sharing.
                if !locked && !matches!(end, End::Denied) {
                    end = End::Changed(PORTAL_AGAIN);
                }
            }
            match end {
                End::Changed(why) => {
                    gasho_senju_core::log_info!("{why}: opening the session again");
                    failed = 0;
                    // Screens that keep changing are not asked for one time after another.
                    short = if began.elapsed() < Duration::from_secs(10) {
                        short + 1
                    } else {
                        0
                    };
                    if short > 3 {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
                End::Closed => {
                    if locked {
                        self.until_unlocked().await;
                        failed = 0;
                        continue;
                    }
                    gasho_senju_core::log_info!("the desktop ended the sharing");
                    self.set_phase(Phase::Ended);
                    (self.events)(Event::Stop("人がデスクトップで画面の共有を止めました".into()));
                    return;
                }
                End::Denied => {
                    gasho_senju_core::log_warn!("the desktop did not let gasho-senju see and use the screen");
                    self.set_phase(Phase::Denied);
                    (self.events)(Event::NeedsHuman(Some(DENIED.into())));
                    return;
                }
                End::Failed(e) if self.opened.load(Ordering::SeqCst) == 0 || failed == REOPEN_TRIES => {
                    return self.fail(e);
                }
                End::Failed(e) => {
                    gasho_senju_core::log_warn!("the desktop's session did not start again: {e}");
                    failed += 1;
                    // GNOME starts none while it is locked.
                    if self.locked_within(LOCK_SEEN).await {
                        self.until_unlocked().await;
                        failed = 0;
                    }
                }
            }
        }
    }

    /// One session of the desktop's, from its start to its end. `path`: where it is on the bus, once it is there.
    async fn share(
        self: &Arc<Inner>,
        conn: &zbus::Connection,
        outputs: &mut Outputs,
        path: &mut Option<String>,
    ) -> End {
        // The session starts with the screens as they are now.
        if let Err(e) = outputs.watch().await {
            gasho_senju_core::log_warn!(
                "cannot see the desktop's outputs change ({e}): only the ends of their streams"
            );
        }
        let asking = self.say_asking();
        let (remote, session) = match portal::create(conn).await {
            Ok((remote, session)) => (remote, Arc::new(session)),
            Err(e) => return e.into(),
        };
        *path = Some(path_of(&session));
        // Heard from the first: the desktop may close it while it asks the person, or before the first frames.
        let closed = match session.receive_closed().await {
            Ok(closed) => closed,
            Err(e) => return End::Failed(format!("the session's Closed: {e}")),
        };
        let mut closed = std::pin::pin!(closed);
        let token_path = self.token_path();
        let token = portal::load_token(&token_path);
        let mut start = std::pin::pin!(portal::start(conn, remote, session.clone(), token.as_deref()));
        let started = tokio::select! {
            biased;
            started = &mut start => started,
            _ = closed.next() => {
                // A session that does not start is closed too, right after the answer that says why.
                match tokio::time::timeout(Duration::from_millis(200), &mut start).await {
                    Ok(Err(e)) => Err(e),
                    _ => return End::Closed,
                }
            }
        };
        let (live, new_token, fd) = match started {
            Ok(s) => s,
            Err(e) => {
                let _ = session.close().await;
                return e.into();
            }
        };
        match new_token {
            Some(t) => {
                if let Err(e) = portal::save_token(&token_path, &t) {
                    gasho_senju_core::log_warn!(
                        "cannot keep the restore token in {} ({e}): the desktop will ask again next time",
                        token_path.display()
                    );
                }
            }
            None => gasho_senju_core::log_warn!("the desktop gave no restore token: it will ask again next time"),
        }
        // The stop key: the desktop may ask the person too.
        if !self.stop_key_asked.swap(true, Ordering::SeqCst) {
            self.take_stop_key().await;
        }
        drop(asking);
        let (over, mut changed) = mpsc::unbounded_channel();
        let streams = live.streams.clone();
        let captured = tokio::task::spawn_blocking(move || {
            let capture = Capture::start(fd, streams.iter().map(|s| s.node).collect(), over)?;
            // The first frames say the screens' sizes in pixels.
            for s in &streams {
                let _ = capture.frame(s.node, Duration::from_secs(3));
            }
            let displays = displays_of(&streams, |n| capture.size(n));
            Ok::<_, String>((capture, displays))
        });
        let (capture, displays) = match captured.await.unwrap_or_else(|e| Err(e.to_string())) {
            Ok(c) => c,
            Err(e) => {
                let _ = session.close().await;
                return End::Failed(e);
            }
        };
        gasho_senju_core::log_info!("the desktop shares {} screen(s) with gasho-senju", displays.len());
        *self.displays.lock().unwrap_or_else(|e| e.into_inner()) = displays.iter().map(|(d, _)| d.clone()).collect();
        self.set_phase(Phase::Ready(Arc::new(Sharing {
            live,
            capture,
            displays,
            nth: self.opened.fetch_add(1, Ordering::SeqCst) + 1,
        })));
        (self.events)(Event::NeedsHuman(None));
        (self.events)(Event::ScreensChanged);

        // Until the desktop closes the session or a screen changes.
        let (mut ended, mut moved) = (false, false);
        tokio::select! {
            _ = closed.next() => ended = true,
            _ = changed.recv() => {}
            () = outputs.changed() => moved = true,
        }
        // No picture and no input of the screens as they were, from here on.
        self.set_phase(Phase::Reopening);
        loop {
            tokio::select! {
                _ = closed.next(), if !ended => ended = true,
                Some(()) = changed.recv() => {}
                () = outputs.changed() => moved = true,
                () = tokio::time::sleep(QUIET) => break,
            }
        }
        // A session that is no more has no Close to answer with.
        let ended = ended || session.close().await.is_err();
        // KDE's portal closes the session itself when the last of its screens goes: no one ended the sharing.
        if ended && !(self.kde && moved) {
            End::Closed
        } else {
            End::Changed(SCREENS_CHANGED)
        }
    }

    /// Says that the desktop asks the person, once it takes as long as only a question does. It does so when it has no
    /// consent kept, or cannot bring it back (a screen the person chose is gone). Not once the answer is dropped.
    fn say_asking(self: &Arc<Inner>) -> JoinSet<()> {
        let me = self.clone();
        let mut later = JoinSet::new();
        later.spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            {
                let mut p = me.phase.lock().unwrap_or_else(|e| e.into_inner());
                if !matches!(*p, Phase::Starting { asked: false } | Phase::Reopening) {
                    return;
                }
                *p = Phase::Starting { asked: true };
            }
            me.changed.notify_all();
            (me.events)(Event::NeedsHuman(Some(ASKING.into())));
        });
        later
    }

    /// Whether the desktop says that it is locked, now or within `wait`.
    async fn locked_within(&self, wait: Duration) -> bool {
        let locked = async {
            while !portal::locked(self.portals.bus(), self.kde).await {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::time::timeout(wait, locked).await.is_ok()
    }

    /// Waits for the person to unlock the desktop.
    async fn until_unlocked(&self) {
        gasho_senju_core::log_info!("the desktop is locked: the session opens again once it is unlocked");
        self.set_phase(Phase::Locked);
        (self.events)(Event::NeedsHuman(Some(LOCKED.into())));
        while portal::locked(self.portals.bus(), self.kde).await {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        self.set_phase(Phase::Reopening);
    }

    /// Asks the desktop for the stop key, and keeps it from then on. Without one (no GlobalShortcuts portal, as on
    /// GNOME 45 to 47, or the person said no), the person stops gasho-senju by ending the desktop's sharing. Returns
    /// once the desktop has answered.
    async fn take_stop_key(self: &Arc<Inner>) {
        let (tell, answered) = oneshot::channel();
        let me = self.clone();
        tokio::spawn(async move {
            let asked = &me.options.stop_key;
            let trigger = trigger_of(asked).expect("the stop key was read at the start");
            let mut tell = Some(tell);
            let given = |got: std::result::Result<String, String>| {
                let (combo, said) = stop_key_given(asked, &trigger, got.as_deref().map_err(String::as_str));
                gasho_senju_core::log_info!("{said}");
                (me.events)(Event::Note(said));
                *me.stop_key.lock().unwrap_or_else(|e| e.into_inner()) = combo;
                if let Some(tell) = tell.take() {
                    let _ = tell.send(());
                }
            };
            stop_key::keep(&me.portals, &trigger, given, || me.stop_key_pressed()).await;
        });
        let _ = answered.await;
    }

    /// The stop key pressed is the core's.
    fn stop_key_pressed(&self) {
        let own = self
            .sent_at
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|t| t.elapsed() < OWN_INPUT);
        (self.events)(Event::StopKey { person: !own });
    }

    fn fail(&self, e: String) {
        gasho_senju_core::log_warn!("the desktop's session did not start: {e}");
        let failed = Phase::Failed(e);
        let why = failed.waits_for();
        self.set_phase(failed);
        (self.events)(Event::NeedsHuman(why));
    }

    /// Waits a moment for a session that is starting (without asking the person) to be there.
    fn settled_phase(&self) -> Phase {
        let p = self.phase.lock().unwrap_or_else(|e| e.into_inner());
        let (p, _) = self
            .changed
            .wait_timeout_while(p, Duration::from_secs(3), |p| {
                matches!(p, Phase::Starting { asked: false })
            })
            .unwrap_or_else(|e| e.into_inner());
        p.clone()
    }

    /// The session there is, for the command under way: not one that took the place of the one it began with, whose
    /// screens may be elsewhere.
    fn sharing(&self) -> Result<Arc<Sharing>> {
        let phase = self.settled_phase();
        if let Some(why) = phase.waits_for() {
            return Err(Failure::NeedsHuman(why));
        }
        match phase {
            Phase::Ready(s) if s.nth == self.began_with.load(Ordering::SeqCst) => Ok(s),
            Phase::Ready(_) => Err(Failure::Failed(CHANGED.into())),
            _ => Err(Failure::Failed(REOPENING.into())),
        }
    }

    fn input(&self, f: impl AsyncFnOnce(&Live) -> ashpd::Result<()>) -> Result<()> {
        let sharing = self.sharing()?;
        let sent = self.rt.block_on(f(&sharing.live));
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
            gasho_senju_core::log_warn!("could not put back what was on the clipboard: {e}");
        }
        pasted
    }
}

impl Platform for Wayland {
    fn platform(&self) -> SenjuPlatform {
        SenjuPlatform::Wayland
    }

    fn displays(&self) -> Result<Vec<Display>> {
        Ok(self.s.displays.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    fn capture(&self, display: &Display) -> Result<Frame> {
        let sharing = self.s.sharing()?;
        let node = sharing
            .displays
            .iter()
            .find(|(d, _)| d.id == display.id)
            .map(|(_, n)| *n)
            .ok_or_else(|| Failure::Failed(format!("画面 {} はもうありません。", display.id)))?;
        // After an input, the first screenshot waits for the screen to settle (the frames that show what the input did
        // to stop coming); the next ones take the last frame.
        let after = self.s.input_at.lock().unwrap_or_else(|e| e.into_inner()).take();
        let frame = sharing
            .capture
            .frame_after(node, after, Duration::from_secs(2))
            .map_err(Failure::Failed)?;
        // The screens may have changed while it waited.
        self.s.sharing()?;
        Ok(frame)
    }

    fn move_to(&self, x: i32, y: i32) -> Result<()> {
        let Some((node, lx, ly)) = stream_at(&self.s.sharing()?.displays, x, y) else {
            return Err(Failure::Failed("画面が見つかりません。".into()));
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
        // The core asks as each command begins.
        let phase = self.s.settled_phase();
        let nth = if let Phase::Ready(s) = &phase { s.nth } else { 0 };
        self.s.began_with.store(nth, Ordering::SeqCst);
        if let Some(why) = phase.waits_for() {
            return Some(why);
        }
        let locked = self.s.rt.block_on(portal::locked(self.s.portals.bus(), self.s.kde));
        locked.then(|| LOCKED.to_string())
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
