// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju's part for Hyprland (4rtofl/Gasho.Epic#1078), using the native Wayland protocols Hyprland exposes
//! instead of `xdg-desktop-portal`'s `RemoteDesktop` portal (which `xdg-desktop-portal-hyprland` does not provide):
//!
//! - Outputs (positions, logical sizes, scales): `zxdg_output_manager_v1` + `wl_output`
//! - Screen capture: `zwlr_screencopy_manager_v1` (`wl_shm` + `memfd`)
//! - Pointer input: `zwlr_virtual_pointer_manager_v1`
//! - Keyboard input: `zwp_virtual_keyboard_manager_v1` (self-contained US XKB keymap, no `libxkbcommon`)
//! - Non-ASCII text (Japanese, etc.): clipboard paste via `ext_data_control_manager_v1` (preferred) or
//!   `zwlr_data_control_manager_v1`, restoring the previous clipboard contents afterward
//! - Stop key: `xdg-desktop-portal-hyprland`'s `GlobalShortcuts` portal, asked for again when it was started again
//! - Lock detection: `org.freedesktop.login1` (`LockedHint`) and `ScreenSaver.GetActive`
//!
//! Because Hyprland lacks a `RemoteDesktop` consent dialog and wlroots protocols cannot observe the person's raw
//! input, gasho-senju cannot automatically stop when the person touches the mouse or keyboard. Instead, the stop
//! key (via `GlobalShortcuts`), lock-screen refusal (`needsHuman`), Gasho's own permission gate, and stopping the
//! process control access.
pub mod capture;
pub mod clipboard;
pub mod input;
pub mod lock;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gasho_senju_core::image::Frame;
use gasho_senju_core::keys::{self, Combo, Key};
use gasho_senju_core::platform::{Button, Display, Event, Events, Failure, Platform, Result};
use gasho_senju_core::protocol::SenjuPlatform;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, Transform, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;

use crate::bus::Portals;
use crate::hyprland::clipboard::Clipboard;
use crate::hyprland::input::Input;
use crate::stop_key;

/// Returns `true` when the environment looks like a Hyprland session.
pub fn is_hyprland(env: impl Fn(&str) -> Option<String>) -> bool {
    if env("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty()) {
        return true;
    }
    env("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .any(|d| d.eq_ignore_ascii_case("Hyprland"))
}

/// Configuration for the Hyprland backend.
#[derive(Clone, Debug)]
pub struct Options {
    /// Shortcut that pastes clipboard text: Ctrl+V.
    pub paste: Combo,
    /// Interval between directly typed ASCII keys.
    pub key_interval: Duration,
    /// Writes gasho-senju's `.desktop` file so `GlobalShortcuts` can identify it.
    pub desktop_file: bool,
    /// Stop key requested via `GlobalShortcuts`: Ctrl+Alt+Shift+S.
    pub stop_key: Combo,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            paste: keys::parse_combo("ctrl+v").expect("the paste key reads"),
            key_interval: Duration::from_millis(10),
            desktop_file: true,
            stop_key: keys::parse_combo("ctrl+alt+shift+s").expect("the stop key reads"),
        }
    }
}

#[derive(Clone, Debug)]
struct OutputInfo {
    name: Option<String>,
    logical_pos: Option<(i32, i32)>,
    logical_size: Option<(i32, i32)>,
    physical_size: Option<(i32, i32)>,
    scale: i32,
    transform: Transform,
}

impl Default for OutputInfo {
    fn default() -> OutputInfo {
        OutputInfo {
            name: None,
            logical_pos: None,
            logical_size: None,
            physical_size: None,
            scale: 1,
            transform: Transform::Normal,
        }
    }
}

struct BoundOutput {
    wl: WlOutput,
    xdg: ZxdgOutputV1,
    info: OutputInfo,
}

impl Drop for BoundOutput {
    fn drop(&mut self) {
        if self.xdg.is_alive() {
            self.xdg.destroy();
        }
        if self.wl.is_alive() && self.wl.version() >= 3 {
            self.wl.release();
        }
    }
}

struct WaylandState {
    registry: WlRegistry,
    xdg_output_manager: ZxdgOutputManagerV1,
    outputs: BTreeMap<u32, BoundOutput>,
    outputs_dirty: bool,
}

impl WaylandState {
    fn bind_output(&mut self, name: u32, version: u32, qh: &QueueHandle<WaylandState>) {
        let wl: WlOutput = self.registry.bind(name, version.min(4), qh, name);
        let xdg = self.xdg_output_manager.get_xdg_output(&wl, qh, name);
        self.outputs.insert(
            name,
            BoundOutput {
                wl,
                xdg,
                info: OutputInfo::default(),
            },
        );
        self.outputs_dirty = true;
    }

    fn build_displays(&self) -> Vec<(Display, u32)> {
        let entries: Vec<(u32, &OutputInfo)> = self.outputs.iter().map(|(id, o)| (*id, &o.info)).collect();
        displays_from_outputs(&entries)
    }
}

/// Whether the screen stands on its side: what it shows is as wide as the output's own pixels are high.
pub(crate) fn is_rotated(transform: Transform) -> bool {
    matches!(
        transform,
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
    )
}

fn displays_from_outputs(outputs: &[(u32, &OutputInfo)]) -> Vec<(Display, u32)> {
    let mut items: Vec<(Display, u32)> = outputs
        .iter()
        .filter_map(|(global_id, info)| {
            let phys = info
                .physical_size
                .map(|(w, h)| if is_rotated(info.transform) { (h, w) } else { (w, h) })
                .filter(|(w, h)| *w > 0 && *h > 0);
            // Skip outputs that have not yet reported their dimensions.
            let (lw, lh) = info.logical_size.filter(|(w, h)| *w > 0 && *h > 0).or_else(|| {
                phys.map(|(pw, ph)| {
                    let s = info.scale.max(1);
                    ((pw / s).max(1), (ph / s).max(1))
                })
            })?;
            let (x, y) = info.logical_pos.unwrap_or((0, 0));
            let scale = phys
                .map(|(pw, _)| f64::from(pw) / f64::from(lw))
                .or_else(|| (info.scale > 1).then_some(f64::from(info.scale)))
                .filter(|sc| (sc - 1.0).abs() > 0.01);
            Some((
                Display {
                    id: info.name.clone().unwrap_or_else(|| global_id.to_string()),
                    name: info.name.clone(),
                    primary: x == 0 && y == 0,
                    x,
                    y,
                    width: lw as u32,
                    height: lh as u32,
                    scale,
                },
                *global_id,
            ))
        })
        .collect();
    items.sort_by_key(|(d, _)| (d.y, d.x, d.id.clone()));
    let mut kept_primary = false;
    for (d, _) in &mut items {
        if d.primary {
            if kept_primary {
                d.primary = false;
            } else {
                kept_primary = true;
            }
        }
    }
    if !kept_primary && let Some((d, _)) = items.first_mut() {
        d.primary = true;
    }
    items
}

/// Computes `(rel_x, rel_y, total_w, total_h)` for `zwlr_virtual_pointer_v1.motion_absolute` across all outputs.
fn virtual_pointer_bounds(displays: &[Display], x: i32, y: i32) -> Option<(u32, u32, u32, u32)> {
    let min_x = displays.iter().map(|d| d.x).min()?;
    let min_y = displays.iter().map(|d| d.y).min()?;
    let max_x = displays.iter().map(|d| d.x + d.width as i32).max()?;
    let max_y = displays.iter().map(|d| d.y + d.height as i32).max()?;
    let extent_x = (max_x - min_x).max(1);
    let extent_y = (max_y - min_y).max(1);
    let rel_x = (x - min_x).clamp(0, extent_x - 1) as u32;
    let rel_y = (y - min_y).clamp(0, extent_y - 1) as u32;
    Some((rel_x, rel_y, extent_x as u32, extent_y as u32))
}

impl Dispatch<WlRegistry, GlobalListContents> for WaylandState {
    fn event(
        state: &mut WaylandState,
        _: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<WaylandState>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                state.bind_output(name, version, qh);
            }
            wl_registry::Event::GlobalRemove { name } if state.outputs.remove(&name).is_some() => {
                state.outputs_dirty = true;
            }
            _ => {}
        }
    }
}

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for WaylandState {
            fn event(_: &mut WaylandState, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<WaylandState>) {}
        }
    )*};
}
ignore_events!(
    WlShm,
    WlSeat,
    ZxdgOutputManagerV1,
    ZwlrScreencopyManagerV1,
    ZwlrVirtualPointerManagerV1,
    ZwlrVirtualPointerV1,
    ZwpVirtualKeyboardManagerV1,
    ZwpVirtualKeyboardV1
);

impl Dispatch<WlOutput, u32> for WaylandState {
    fn event(
        state: &mut WaylandState,
        _: &WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<WaylandState>,
    ) {
        let Some(output) = state.outputs.get_mut(id) else {
            return;
        };
        match event {
            wl_output::Event::Mode {
                flags, width, height, ..
            } => {
                if let WEnum::Value(f) = flags
                    && f.contains(wl_output::Mode::Current)
                {
                    output.info.physical_size = Some((width, height));
                    state.outputs_dirty = true;
                }
            }
            wl_output::Event::Scale { factor } => {
                output.info.scale = factor;
                state.outputs_dirty = true;
            }
            wl_output::Event::Geometry {
                transform: WEnum::Value(t),
                ..
            } => {
                output.info.transform = t;
                state.outputs_dirty = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for WaylandState {
    fn event(
        state: &mut WaylandState,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<WaylandState>,
    ) {
        let Some(output) = state.outputs.get_mut(id) else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                output.info.logical_pos = Some((x, y));
                state.outputs_dirty = true;
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                output.info.logical_size = Some((width, height));
                state.outputs_dirty = true;
            }
            zxdg_output_v1::Event::Name { name } => {
                output.info.name = Some(name);
                state.outputs_dirty = true;
            }
            _ => {}
        }
    }
}

struct Session {
    conn: Connection,
    queue: EventQueue<WaylandState>,
    state: WaylandState,
    shm: WlShm,
    screencopy: ZwlrScreencopyManagerV1,
    input: Input,
}

impl Session {
    fn open() -> std::result::Result<Session, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("cannot connect to the Wayland display: {e}"))?;
        let (globals, mut queue) = registry_queue_init::<WaylandState>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let registry = globals.registry().clone();

        let shm: WlShm = globals
            .bind(&qh, 1..=2, ())
            .map_err(|e| format!("wl_shm is not available ({e})"))?;
        let seat: WlSeat = globals
            .bind(&qh, 1..=9, ())
            .map_err(|e| format!("wl_seat is not available ({e})"))?;
        let xdg_output_manager: ZxdgOutputManagerV1 = globals
            .bind(&qh, 1..=3, ())
            .map_err(|e| format!("zxdg_output_manager_v1 is not available ({e})"))?;
        let screencopy: ZwlrScreencopyManagerV1 = globals
            .bind(&qh, 1..=3, ())
            .map_err(|e| format!("zwlr_screencopy_manager_v1 is not available ({e})"))?;
        let pointer_manager: ZwlrVirtualPointerManagerV1 = globals
            .bind(&qh, 1..=2, ())
            .map_err(|e| format!("zwlr_virtual_pointer_manager_v1 is not available ({e})"))?;
        let keyboard_manager: ZwpVirtualKeyboardManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(|e| format!("zwp_virtual_keyboard_manager_v1 is not available ({e})"))?;

        let input = Input::new(&conn, &pointer_manager, &keyboard_manager, &seat, &qh)?;
        let initial_outputs: Vec<(u32, u32)> = globals.contents().with_list(|list| {
            list.iter()
                .filter(|g| g.interface == WlOutput::interface().name)
                .map(|g| (g.name, g.version))
                .collect()
        });

        let mut state = WaylandState {
            registry,
            xdg_output_manager,
            outputs: BTreeMap::new(),
            outputs_dirty: false,
        };
        for (name, version) in initial_outputs {
            state.bind_output(name, version, &qh);
        }
        // Two roundtrips ensure xdg_output events triggered by wl_output binds arrive.
        queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
        queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
        state.outputs_dirty = false;

        Ok(Session {
            conn,
            queue,
            state,
            shm,
            screencopy,
            input,
        })
    }

    /// Returns `true` when outputs changed. Callers must drop the `session` mutex before emitting
    /// `Event::ScreensChanged`, because the core calls `displays()` synchronously from that event handler.
    fn sync_outputs(&mut self) -> bool {
        let _ = self.queue.roundtrip(&mut self.state);
        if self.state.outputs_dirty {
            self.state.outputs_dirty = false;
            true
        } else {
            false
        }
    }
}

struct Inner {
    rt: tokio::runtime::Runtime,
    session: Mutex<Session>,
    clipboard: Mutex<Option<Clipboard>>,
    /// The session bus with the portals on it, or why there is none.
    portals: std::result::Result<Portals, String>,
    system_bus: Option<ashpd::zbus::Connection>,
    events: Events,
    options: Options,
    sent_at: Mutex<Option<Instant>>,
    stop_key: Mutex<Option<Combo>>,
}

/// The Hyprland Wayland backend.
pub struct Hyprland {
    inner: Arc<Inner>,
}

impl Hyprland {
    pub fn open(options: Options, events: Events) -> std::result::Result<Hyprland, String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Err("no Wayland display: WAYLAND_DISPLAY is not set".into());
        }
        if options.desktop_file
            && let Err(e) = crate::put_desktop_file()
        {
            gasho_senju_core::log_warn!(
                "cannot put the .desktop file of {} ({e}); GlobalShortcuts may not name gasho-senju",
                crate::APP_ID
            );
        }
        crate::trigger_of(&options.stop_key).map_err(|e| format!("--stop-key: {e}"))?;

        let session = Session::open()?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("hyprland-portal")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let (portals, system_bus) = rt.block_on(async {
            let portals = Portals::open(None, crate::APP_ID).await;
            let system_bus = ashpd::zbus::Connection::system().await.ok();
            (portals, system_bus)
        });

        let inner = Arc::new(Inner {
            rt,
            session: Mutex::new(session),
            clipboard: Mutex::default(),
            portals,
            system_bus,
            events,
            options,
            sent_at: Mutex::default(),
            stop_key: Mutex::default(),
        });

        let me = inner.clone();
        inner.rt.spawn(async move {
            me.keep_stop_key().await;
        });

        gasho_senju_core::log_info!(
            "running on Hyprland via native Wayland protocols (no RemoteDesktop consent dialog; \
             person-touch auto-stop is unavailable on wlroots)"
        );
        Ok(Hyprland { inner })
    }
}

impl Inner {
    /// Asks for the stop key, and hears it from then on.
    async fn keep_stop_key(&self) {
        let asked = &self.options.stop_key;
        let trigger = crate::trigger_of(asked).expect("the stop key was validated at start");
        let given = |got: std::result::Result<String, String>| {
            let (combo, said) = stop_key_note(asked, &trigger, got.as_deref().map_err(String::as_str));
            gasho_senju_core::log_info!("{said}");
            (self.events)(Event::Note(said));
            *self.stop_key.lock().unwrap_or_else(|e| e.into_inner()) = combo;
        };
        match &self.portals {
            Ok(portals) => stop_key::keep(portals, &trigger, given, || self.stop_key_pressed()).await,
            Err(why) => given(Err(why.clone())),
        }
    }

    fn stop_key_pressed(&self) {
        let own = self
            .sent_at
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|t| t.elapsed() < crate::OWN_INPUT);
        (self.events)(Event::StopKey { person: !own });
    }

    fn note_sent(&self) {
        *self.sent_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    fn clipboard(&self) -> Result<std::sync::MutexGuard<'_, Option<Clipboard>>> {
        let mut c = self.clipboard.lock().unwrap_or_else(|e| e.into_inner());
        if c.is_none() {
            *c = Some(Clipboard::open().map_err(|e| Failure::Failed(format!("クリップボードを使えません（{e}）。")))?);
        }
        Ok(c)
    }

    fn send_key(&self, key: &Key, down: bool) -> Result<()> {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let conn = session.conn.clone();
        self.note_sent();
        session.input.key(&conn, key, down).map_err(Failure::Failed)
    }

    fn paste(&self, text: &str, stopped: &dyn Fn() -> bool) -> Result<()> {
        let guard = self.clipboard()?;
        let clip = guard.as_ref().expect("the clipboard is open");
        clip.put(text)
            .map_err(|e| Failure::Failed(format!("貼るための文をクリップボードに置けませんでした（{e}）。")))?;
        let mut down = Vec::new();
        let mut pasted = Ok(());
        for k in &self.options.paste {
            if stopped() {
                pasted = Err(Failure::Stopped);
                break;
            }
            if let Err(e) = self.send_key(k, true) {
                pasted = Err(e);
                break;
            }
            down.push(*k);
            sleep(Duration::from_millis(20));
        }
        for k in down.iter().rev() {
            let _ = self.send_key(k, false);
        }
        if let Err(e) = clip.put_back() {
            gasho_senju_core::log_warn!("could not put back what was on the clipboard: {e}");
        }
        pasted
    }
}

fn stop_key_note(asked: &Combo, trigger: &str, got: std::result::Result<&str, &str>) -> (Option<Combo>, String) {
    match got {
        Ok(said) if said.trim().is_empty() => (
            Some(asked.clone()),
            format!(
                "the stop key is {trigger} (the desktop returned no trigger description; bind `global, {}:{}` in Hyprland)",
                crate::APP_ID,
                stop_key::SHORTCUT
            ),
        ),
        Ok(said) => crate::stop_key_given(asked, trigger, Ok(said)),
        Err(why) => (
            None,
            format!("no stop key ({why}): stop gasho-senju with Ctrl+C or from Gasho"),
        ),
    }
}

impl Platform for Hyprland {
    fn platform(&self) -> SenjuPlatform {
        SenjuPlatform::Wayland
    }

    fn displays(&self) -> Result<Vec<Display>> {
        let (list, changed) = {
            let mut session = self.inner.session.lock().unwrap_or_else(|e| e.into_inner());
            let changed = session.sync_outputs();
            let list = session.state.build_displays().into_iter().map(|(d, _)| d).collect();
            (list, changed)
        };
        if changed {
            (self.inner.events)(Event::ScreensChanged);
        }
        Ok(list)
    }

    fn capture(&self, display: &Display) -> Result<Frame> {
        let (result, changed) = {
            let mut session = self.inner.session.lock().unwrap_or_else(|e| e.into_inner());
            let changed = session.sync_outputs();
            let displays = session.state.build_displays();
            let res = match displays.iter().find(|(d, _)| d.id == display.id) {
                Some((_, global_id)) => match session.state.outputs.get(global_id) {
                    Some(bound) => capture::capture_output(&session.conn, &session.screencopy, &session.shm, &bound.wl)
                        .map(|frame| match bound.info.physical_size {
                            Some(size) => capture::upright(frame, bound.info.transform, size),
                            None => frame,
                        })
                        .map_err(Failure::Failed),
                    None => Err(Failure::Failed(format!("画面 {} はもうありません。", display.id))),
                },
                None => Err(Failure::Failed(format!("画面 {} はもうありません。", display.id))),
            };
            (res, changed)
        };
        if changed {
            (self.inner.events)(Event::ScreensChanged);
        }
        result
    }

    fn move_to(&self, x: i32, y: i32) -> Result<()> {
        let session = self.inner.session.lock().unwrap_or_else(|e| e.into_inner());
        let displays: Vec<Display> = session.state.build_displays().into_iter().map(|(d, _)| d).collect();
        let Some((rx, ry, ex, ey)) = virtual_pointer_bounds(&displays, x, y) else {
            return Err(Failure::Failed("画面が見つかりません。".into()));
        };
        self.inner.note_sent();
        session
            .input
            .move_absolute(&session.conn, rx, ry, ex, ey)
            .map_err(Failure::Failed)
    }

    fn button(&self, button: Button, down: bool) -> Result<()> {
        let session = self.inner.session.lock().unwrap_or_else(|e| e.into_inner());
        self.inner.note_sent();
        session
            .input
            .button(&session.conn, button, down)
            .map_err(Failure::Failed)
    }

    fn wheel(&self, dx: i32, dy: i32) -> Result<()> {
        let session = self.inner.session.lock().unwrap_or_else(|e| e.into_inner());
        self.inner.note_sent();
        session.input.wheel(&session.conn, dx, dy).map_err(Failure::Failed)
    }

    fn key(&self, key: &Key, down: bool) -> Result<()> {
        if let Key::Char(c) = key
            && !crate::typeable(*c)
        {
            return Err(Failure::Unsupported(format!(
                "「{c}」のキーはありません。キーで押せるのはキーボードにある字だけです。字は type_text で打ってください。"
            )));
        }
        self.inner.send_key(key, down)
    }

    fn type_text(&self, text: &str, stopped: &dyn Fn() -> bool) -> Result<()> {
        if !text.chars().all(crate::typeable) {
            return self.inner.paste(&text.replace("\r\n", "\n"), stopped);
        }
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            if stopped() {
                return Err(Failure::Stopped);
            }
            let mut session = self.inner.session.lock().unwrap_or_else(|e| e.into_inner());
            let conn = session.conn.clone();
            self.inner.note_sent();
            session
                .input
                .type_char(&conn, c, self.inner.options.key_interval)
                .map_err(Failure::Failed)?;
        }
        Ok(())
    }

    fn typing_time(&self, text: &str) -> Duration {
        if text.chars().all(crate::typeable) {
            (self.inner.options.key_interval + Duration::from_millis(5)) * text.chars().count() as u32
        } else {
            Duration::from_secs(5)
        }
    }

    fn needs_human(&self) -> Option<String> {
        match self.inner.rt.block_on(lock::status(
            self.inner.portals.as_ref().ok().map(Portals::bus),
            self.inner.system_bus.as_ref(),
        )) {
            lock::Status::Unlocked => None,
            lock::Status::Locked => Some(crate::LOCKED.to_string()),
            lock::Status::Unknown(why) => Some(format!(
                "画面のロック状態を確かめられませんでした（{why}）。安全のため、人が確かめるまで操作を止めています。"
            )),
        }
    }

    fn stop_key(&self) -> Option<Combo> {
        self.inner.stop_key.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_hyprland_environment() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_string())
        };
        assert!(is_hyprland(env(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc123")])));
        assert!(is_hyprland(env(&[("XDG_CURRENT_DESKTOP", "Hyprland")])));
        assert!(is_hyprland(env(&[("XDG_CURRENT_DESKTOP", "wlroots:hyprland")])));
        assert!(!is_hyprland(env(&[("XDG_CURRENT_DESKTOP", "GNOME")])));
        assert!(!is_hyprland(env(&[("HYPRLAND_INSTANCE_SIGNATURE", "")])));
    }

    #[test]
    fn computes_displays_and_virtual_pointer_bounds() {
        let a = OutputInfo {
            name: Some("DP-1".into()),
            logical_pos: Some((0, 0)),
            logical_size: Some((1920, 1080)),
            physical_size: Some((3840, 2160)),
            scale: 2,
            transform: Transform::Normal,
        };
        let b = OutputInfo {
            name: Some("HDMI-A-1".into()),
            logical_pos: Some((-1280, 0)),
            logical_size: Some((1280, 1024)),
            physical_size: Some((1024, 1280)),
            scale: 1,
            transform: Transform::_90,
        };
        let ds = displays_from_outputs(&[(2, &a), (1, &b)]);
        assert_eq!(ds.len(), 2);
        assert_eq!(ds[0].0.id, "HDMI-A-1");
        assert!(!ds[0].0.primary);
        assert_eq!(ds[0].0.scale, None);
        assert_eq!(ds[1].0.id, "DP-1");
        assert!(ds[1].0.primary);
        assert_eq!(ds[1].0.scale, Some(2.0));

        let plain: Vec<Display> = ds.into_iter().map(|(d, _)| d).collect();
        assert_eq!(virtual_pointer_bounds(&plain, -1280, 0), Some((0, 0, 3200, 1080)));
        assert_eq!(
            virtual_pointer_bounds(&plain, 1919, 1079),
            Some((3199, 1079, 3200, 1080))
        );
    }

    #[test]
    fn empty_stop_key_trigger_keeps_asked_combo() {
        let asked = keys::parse_combo("ctrl+alt+shift+s").unwrap();
        let (combo, note) = stop_key_note(&asked, "CTRL+ALT+SHIFT+s", Ok(""));
        assert_eq!(combo, Some(asked));
        assert!(note.contains("local.gasho.senju:stop"), "{note}");
    }

    #[test]
    fn keeps_first_primary_at_origin_and_skips_incomplete_outputs() {
        let left = OutputInfo {
            name: Some("HDMI-A-1".into()),
            logical_pos: Some((-1280, 0)),
            logical_size: Some((1280, 720)),
            ..OutputInfo::default()
        };
        let origin_a = OutputInfo {
            name: Some("DP-1".into()),
            logical_pos: Some((0, 0)),
            logical_size: Some((1920, 1080)),
            ..OutputInfo::default()
        };
        let origin_b = OutputInfo {
            name: Some("DP-2".into()),
            logical_pos: Some((0, 0)),
            logical_size: Some((1920, 1080)),
            ..OutputInfo::default()
        };
        let incomplete = OutputInfo::default();
        let ds = displays_from_outputs(&[(1, &left), (2, &origin_a), (3, &origin_b), (4, &incomplete)]);
        assert_eq!(ds.len(), 3);
        let primaries: Vec<&str> = ds
            .iter()
            .filter(|(d, _)| d.primary)
            .map(|(d, _)| d.id.as_str())
            .collect();
        assert_eq!(primaries, vec!["DP-1"]);
    }
}
