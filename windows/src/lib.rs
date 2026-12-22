// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju's part for Windows (4rtofl/Gasho.Epic#782): screens from the monitors (Per-Monitor DPI Aware v2, so that
//! the system's coordinates are the screens' own pixels), captures with DXGI Desktop Duplication, input with SendInput
//! (text as KEYEVENTF_UNICODE, Japanese too), the person's input told apart by low-level hooks, the stop key as a hot
//! key, gasho-senju's state as an icon in the notification area (the tray), and the lock screen, the secure desktop
//! (UAC) and windows of a higher integrity level (an administrator's) as reasons to wait for the person.
//!
//! It runs as a process of the person's session, never as a service: input goes to the session's desktop, and the
//! person sees the icon and can press the stop key. The icon's menu (4rtofl/Gasho.Epic#1087) stops and starts it, and
//! changes its settings; [`app`] has what the program needs around it on Windows (the console, one at a time, the
//! settings' file, the start at logon, the windows to register and to choose the stop key).
#![cfg(windows)]

pub mod app;
mod capture;
mod displays;
mod guard;
mod input;
mod register;
pub mod settings;
mod shell;
mod stop_key;
mod theme;
mod ui;

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gasho_senju_core::image::Frame;
use gasho_senju_core::keys::{self, Combo, Key};
use gasho_senju_core::platform::{Button, Display, Events, Failure, Platform, Result, Shown};
use gasho_senju_core::protocol::SenjuPlatform;
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetThreadDpiAwarenessContext,
    SetProcessDpiAwarenessContext,
};

/// What can be set.
#[derive(Clone)]
pub struct Options {
    /// Stops gasho-senju, and starts it again pressed by the person.
    pub stop_key: Combo,
    /// Shows gasho-senju's state on its icon in the notification area (its colour). Without it, the icon is a plain
    /// outline: it stays, for its menu.
    pub mark: bool,
    /// The person's touch of the mouse or the keyboard stops gasho-senju.
    pub touch_stop: bool,
    /// Between characters typed.
    pub char_interval: Duration,
    /// The icon's menu, beyond "gasho-senju を終わる": the program's.
    pub menu: Option<Arc<dyn Menu>>,
    /// Names the hidden window (`gasho-senju <instance>`): a second gasho-senju finds it by that (see [`app::single`]).
    pub instance: Option<String>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("stop_key", &self.stop_key)
            .field("mark", &self.mark)
            .field("touch_stop", &self.touch_stop)
            .field("char_interval", &self.char_interval)
            .field("menu", &self.menu.is_some())
            .field("instance", &self.instance)
            .finish()
    }
}

impl Default for Options {
    fn default() -> Options {
        Options {
            stop_key: keys::parse_combo(DEFAULT_STOP_KEY).expect("the stop key reads"),
            mark: true,
            touch_stop: true,
            char_interval: Duration::from_millis(10),
            menu: None,
            instance: None,
        }
    }
}

/// What the icon's menu shows of the program, read each time it opens.
#[derive(Clone, Debug, Default)]
pub struct MenuState {
    /// The first line, which cannot be picked: connected or not, stopped or not, and why.
    pub line: String,
    /// The stop switch is on: the menu offers "再開する" instead of "止める".
    pub stopped: bool,
    /// The record is kept.
    pub log: bool,
    /// gasho-senju starts at logon (HKCU's Run).
    pub at_logon: bool,
    /// It stopped connecting (another gasho-senju took its place): the menu offers "つなぎ直す".
    pub reconnect: bool,
}

/// What the person picked in the icon's menu. The toggles carry their new value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Stop,
    Resume,
    StopKey,
    Mark(bool),
    TouchStop(bool),
    Log(bool),
    AtLogon(bool),
    Register,
    Reconnect,
}

/// The program behind the icon's menu. Called on the window's thread: it does not block (a window of its own goes on
/// a thread of its own).
pub trait Menu: Send + Sync + 'static {
    fn state(&self) -> MenuState;
    fn pick(&self, pick: Pick);
}

pub const DEFAULT_STOP_KEY: &str = "ctrl+alt+shift+s";

/// What gasho-senju puts in its input's dwExtraInfo: the low-level hooks tell its input from the person's by it.
pub(crate) const OWN_INPUT: usize = 0x6a5e_5e4a;
/// How long after gasho-senju moved the pointer by SetCursorPos an injected event without its mark is still its own.
const OWN_AFTER: Duration = Duration::from_millis(500);

/// What the window's thread, the hooks and the commands share.
pub(crate) struct Shared {
    pub events: Events,
    pub options: Options,
    /// The stop key now (the menu changes it): `options.stop_key` is the first.
    pub stop_key: Mutex<Combo>,
    pub mark: AtomicBool,
    pub touch_stop: AtomicBool,
    /// Until when (ms since `epoch`) the person's touch does not stop gasho-senju: just after the menu started it.
    quiet_until: AtomicU64,
    /// The hidden window that gets the hot key, the icon's messages and the session's changes (an HWND).
    pub hwnd: AtomicIsize,
    epoch: Instant,
    /// Until when (ms since `epoch`) injected input without gasho-senju's mark is taken as its own.
    own_until: AtomicU64,
    /// The stop key's last press was the person's (not gasho-senju's input).
    pub stop_by_person: AtomicBool,
    /// A touch was told the window's thread and not yet handled: the hooks tell it once.
    pub touch_posted: AtomicBool,
    /// The session is locked (WTS_SESSION_LOCK), or not connected to the console or a remote desktop.
    pub locked: Mutex<Option<String>>,
    /// What the desktop waits for, as last told the core.
    pub told: Mutex<Option<String>>,
}

impl Shared {
    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    /// Whether the person's touch stops gasho-senju now.
    pub fn touch_stops(&self) -> bool {
        self.touch_stop.load(Ordering::SeqCst) && self.now_ms() >= self.quiet_until.load(Ordering::SeqCst)
    }

    pub fn stop_key(&self) -> Combo {
        self.stop_key.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn own_for_a_while(&self) {
        self.own_until
            .store(self.now_ms() + OWN_AFTER.as_millis() as u64, Ordering::SeqCst);
    }

    /// Whether input the hooks saw is gasho-senju's own: injected, with its mark (or just after its SetCursorPos).
    pub fn is_own(&self, injected: bool, extra: usize) -> bool {
        injected && (extra == OWN_INPUT || self.now_ms() < self.own_until.load(Ordering::SeqCst))
    }
}

/// The Windows part. Its thread keeps the hidden window, the hooks and the icon as long as it lives.
pub struct Windows {
    s: Arc<Shared>,
    capture: Mutex<capture::Capture>,
}

impl Windows {
    /// Declares the process Per-Monitor DPI Aware v2 (unless its manifest did), sets up the hooks, the stop key and the
    /// icon, and starts their thread.
    pub fn open(options: Options, events: Events) -> std::result::Result<Windows, String> {
        // gasho-senju's manifest declares it; this is for the processes without it (the tests).
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if !unsafe {
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
        }
        .as_bool()
        {
            return Err(
                "this process is not Per-Monitor DPI Aware v2 (Windows 10 1703 or later is needed): its coordinates would not be the screens' pixels"
                    .into(),
            );
        }
        guard::check_own_elevation()?;
        let s = Arc::new(Shared {
            events,
            stop_key: Mutex::new(options.stop_key.clone()),
            mark: AtomicBool::new(options.mark),
            touch_stop: AtomicBool::new(options.touch_stop),
            quiet_until: AtomicU64::new(0),
            options,
            hwnd: AtomicIsize::new(0),
            epoch: Instant::now(),
            own_until: AtomicU64::new(0),
            stop_by_person: AtomicBool::new(true),
            touch_posted: AtomicBool::new(false),
            locked: Mutex::new(None),
            told: Mutex::new(None),
        });
        shell::start(s.clone())?;
        Ok(Windows {
            s,
            capture: Mutex::new(capture::Capture::default()),
        })
    }

    /// What the program changes while it runs.
    pub fn handle(&self) -> Handle {
        Handle(self.s.clone())
    }
}

/// The Windows part's settings and its icon, for the program while it runs (from any thread).
#[derive(Clone)]
pub struct Handle(Arc<Shared>);

impl Handle {
    pub fn set_mark(&self, on: bool) {
        self.0.mark.store(on, Ordering::SeqCst);
        shell::refresh(&self.0);
    }

    pub fn set_touch_stop(&self, on: bool) {
        self.0.touch_stop.store(on, Ordering::SeqCst);
    }

    /// The person's touch does not stop gasho-senju for `d` (after the menu started it again: the person still has the
    /// mouse in hand).
    pub fn quiet_for(&self, d: Duration) {
        let s = &self.0;
        s.quiet_until.store(s.now_ms() + d.as_millis() as u64, Ordering::SeqCst);
    }

    pub fn stop_key(&self) -> Combo {
        self.0.stop_key()
    }

    /// Makes `combo` the stop key, if the keyboard has its key and no other program holds it.
    pub fn set_stop_key(&self, combo: Combo) -> std::result::Result<(), String> {
        shell::set_stop_key(&self.0, combo)
    }

    /// Tells the person something, as a notification of the icon.
    pub fn notify(&self, title: &str, text: &str, warning: bool) {
        shell::notify(&self.0, title, text, warning);
    }
}

impl Platform for Windows {
    fn platform(&self) -> SenjuPlatform {
        SenjuPlatform::Windows
    }

    fn displays(&self) -> Result<Vec<Display>> {
        displays::displays()
    }

    fn capture(&self, display: &Display) -> Result<Frame> {
        self.capture.lock().unwrap_or_else(|e| e.into_inner()).capture(display)
    }

    fn move_to(&self, x: i32, y: i32) -> Result<()> {
        input::move_to(&self.s, x, y)
    }

    fn button(&self, button: Button, down: bool) -> Result<()> {
        if down && let Some(why) = guard::window_at_cursor() {
            return Err(Failure::NeedsHuman(why));
        }
        input::button(button, down)
    }

    fn wheel(&self, dx: i32, dy: i32) -> Result<()> {
        input::wheel(dx, dy)
    }

    fn key(&self, key: &Key, down: bool) -> Result<()> {
        if down && let Some(why) = guard::foreground() {
            return Err(Failure::NeedsHuman(why));
        }
        input::key(key, down)
    }

    fn type_text(&self, text: &str, stopped: &dyn Fn() -> bool) -> Result<()> {
        if let Some(why) = guard::foreground() {
            return Err(Failure::NeedsHuman(why));
        }
        input::type_text(text, self.s.options.char_interval, stopped)
    }

    fn typing_time(&self, text: &str) -> Duration {
        (self.s.options.char_interval + Duration::from_millis(2)) * text.chars().count() as u32
    }

    fn needs_human(&self) -> Option<String> {
        guard::needs_human(&self.s)
    }

    fn stop_key(&self) -> Option<Combo> {
        Some(self.s.stop_key())
    }

    fn show(&self, shown: Shown) {
        shell::show(&self.s, shown);
    }
}
