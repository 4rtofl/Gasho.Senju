// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju on a Wayland desktop of its own (wayland/tests/desktop.sh: KDE's kwin_wayland --virtual, or GNOME's
//! mutter --headless, with the portals and PipeWire), with a fake Gasho server: without the consent, it says it waits
//! for the person; with it, a test window is captured, clicked and typed into, Japanese is pasted and the clipboard
//! put back; the restore token brings the session back without asking. It brings it back too when the desktop's screens
//! change and when a lock ended it, while gasho-senju runs; the person's end of the sharing stops gasho-senju.
//!
//! It sends input to the desktop, so it runs only on the one GASHO_SENJU_TEST_WAYLAND names (which desktop.sh sets),
//! never on WAYLAND_DISPLAY alone. Without it, it is skipped; with GASHO_SENJU_REQUIRE_WAYLAND=1 (CI), it fails
//! instead.
//!
//! The consent is the person's on a real machine. Here, in the test's desktop only, the test gives it beforehand
//! (give_consent): what the desktop keeps when the person says yes.
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::sleep;
use std::time::{Duration, Instant};

use ashpd::desktop::PersistMode;
use ashpd::desktop::remote_desktop::{
    DeviceType, KeyState, NotifyKeyboardKeysymOptions, RemoteDesktop, SelectDevicesOptions, StartOptions,
};
use base64::Engine;
use gasho_senju_core::image::Frame;
use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, Senju, TestHub};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use serde_json::{Value, json};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_data_device, wl_data_device::WlDataDevice,
    wl_data_device_manager::WlDataDeviceManager, wl_data_offer, wl_data_offer::WlDataOffer, wl_data_source,
    wl_data_source::WlDataSource, wl_keyboard, wl_keyboard::WlKeyboard, wl_pointer, wl_pointer::WlPointer,
    wl_registry::WlRegistry, wl_seat, wl_seat::WlSeat, wl_shm, wl_shm::WlShm, wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const SQUARE: (i32, i32, i32, i32) = (200, 150, 100, 100);
const RED: [u8; 3] = [0xdc, 0, 0];
const GREEN: [u8; 3] = [0, 0xa0, 0];
const WHITE: [u8; 3] = [0xff, 0xff, 0xff];
const ORIGINAL: &str = "元からクリップボードにあった文";
const TEXT_TYPE: &str = "text/plain;charset=utf-8";

fn desktop() -> Option<(String, String)> {
    match std::env::var("GASHO_SENJU_TEST_WAYLAND") {
        Ok(d) if !d.is_empty() => {
            let which = std::env::var("GASHO_SENJU_TEST_DESKTOP").unwrap_or_else(|_| "kde".into());
            Some((d, which))
        }
        _ => {
            assert!(
                std::env::var("GASHO_SENJU_REQUIRE_WAYLAND").as_deref() != Ok("1"),
                "GASHO_SENJU_REQUIRE_WAYLAND is set, but GASHO_SENJU_TEST_WAYLAND names no Wayland display"
            );
            eprintln!(
                "skipped: GASHO_SENJU_TEST_WAYLAND names no Wayland desktop of its own (wayland/tests/desktop.sh)"
            );
            None
        }
    }
}

/// What the test window saw.
#[derive(Default)]
struct Seen {
    clicks: Vec<(i32, i32, u32)>,
    text: String,
    green: bool,
    size: Option<(i32, i32)>,
    focused: bool,
}

/// Evdev's keys of a US keyboard, as the test window reads them: the character, and with Shift.
fn us_key(code: u32, shift: bool) -> Option<char> {
    let row = |s: &str, first: u32| s.chars().nth(code.checked_sub(first)? as usize);
    let (plain, shifted) = match code {
        2..=11 => (row("1234567890", 2)?, row("!@#$%^&*()", 2)?),
        12 => ('-', '_'),
        13 => ('=', '+'),
        15 => ('\t', '\t'),
        16..=25 => (row("qwertyuiop", 16)?, row("QWERTYUIOP", 16)?),
        26 => ('[', '{'),
        27 => (']', '}'),
        28 => ('\n', '\n'),
        30..=38 => (row("asdfghjkl", 30)?, row("ASDFGHJKL", 30)?),
        39 => (';', ':'),
        40 => ('\'', '"'),
        41 => ('`', '~'),
        43 => ('\\', '|'),
        44..=50 => (row("zxcvbnm", 44)?, row("ZXCVBNM", 44)?),
        51 => (',', '<'),
        52 => ('.', '>'),
        53 => ('/', '?'),
        57 => (' ', ' '),
        _ => return None,
    };
    Some(if shift { shifted } else { plain })
}

enum Ask {
    /// What is on the clipboard now, as text.
    Clipboard(mpsc::Sender<Option<String>>),
}

struct Window {
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    compositor: WlCompositor,
    shm: WlShm,
    surface: Option<WlSurface>,
    device: Option<WlDataDevice>,
    manager: WlDataDeviceManager,
    configured: Option<(u32, i32, i32)>,
    pointer_at: (f64, f64),
    shift: bool,
    ctrl: bool,
    offers: HashMap<wayland_client::backend::ObjectId, Vec<String>>,
    selection: Option<WlDataOffer>,
    /// The clipboard is set once, the first time the window has the focus.
    set_clipboard: bool,
    seen: Arc<Mutex<Seen>>,
    conn: Connection,
}

/// Reads what an offer has as text (its client writes it in a pipe).
/// Asks for the offer's text; it is read on another thread, as the one who offers it may be this window.
fn read_offer(conn: &Connection, offer: &WlDataOffer, answer: mpsc::Sender<Option<String>>) {
    let Ok((rx, tx)) = rustix::pipe::pipe() else {
        let _ = answer.send(None);
        return;
    };
    offer.receive(TEXT_TYPE.into(), tx.as_fd());
    let _ = conn.flush();
    drop(tx);
    std::thread::spawn(move || {
        let mut f = std::fs::File::from(rx);
        let mut out = Vec::new();
        let end = Instant::now() + Duration::from_secs(3);
        let mut buf = [0u8; 4096];
        let text = loop {
            if Instant::now() >= end {
                break None;
            }
            let mut fds = [PollFd::new(&f, PollFlags::IN)];
            match poll(&mut fds, Some(&Timespec::try_from(Duration::from_millis(100)).unwrap())) {
                Ok(0) => continue,
                Ok(_) => {}
                Err(_) => break None,
            }
            match f.read(&mut buf) {
                Ok(0) => break String::from_utf8(out).ok(),
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(_) => break None,
            }
        };
        let _ = answer.send(text);
    });
}

impl Window {
    fn draw(&mut self, qh: &QueueHandle<Window>) {
        let Some((w, h)) = self.seen.lock().unwrap().size else {
            return;
        };
        let green = self.seen.lock().unwrap().green;
        let mut px = vec![0u8; (w * h * 4) as usize];
        let (sx, sy, sw, sh) = SQUARE;
        for y in 0..h {
            for x in 0..w {
                let c = if (sx..sx + sw).contains(&x) && (sy..sy + sh).contains(&y) {
                    if green { GREEN } else { RED }
                } else {
                    WHITE
                };
                let i = ((y * w + x) * 4) as usize;
                // XRGB8888, little-endian: B, G, R, X.
                px[i..i + 4].copy_from_slice(&[c[2], c[1], c[0], 0xff]);
            }
        }
        let fd = rustix::fs::memfd_create("test-window", rustix::fs::MemfdFlags::CLOEXEC).unwrap();
        let mut file = std::fs::File::from(fd);
        file.write_all(&px).unwrap();
        let pool = self.shm.create_pool(file.as_fd(), w * h * 4, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, qh, ());
        pool.destroy();
        let s = self.surface.as_ref().unwrap();
        s.attach(Some(&buffer), 0, 0);
        s.damage_buffer(0, 0, w, h);
        s.commit();
    }
}

/// A window over the whole screen: white, with a square that is red until it is clicked, the text typed into it, and
/// what is pasted (Ctrl+V reads the clipboard). It closes when dropped.
struct TestWindow {
    seen: Arc<Mutex<Seen>>,
    asks: mpsc::Sender<Ask>,
}

impl TestWindow {
    fn open(display: &str) -> TestWindow {
        let runtime = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        let stream = UnixStream::connect(Path::new(&runtime).join(display)).expect("the test's Wayland display");
        let conn = Connection::from_socket(stream).unwrap();
        let (globals, mut queue) = registry_queue_init::<Window>(&conn).unwrap();
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).unwrap();
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).unwrap();
        let wm: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).unwrap();
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).unwrap();
        let manager: WlDataDeviceManager = globals.bind(&qh, 1..=3, ()).unwrap();
        let seen: Arc<Mutex<Seen>> = Arc::default();
        let mut w = Window {
            pointer: None,
            keyboard: None,
            compositor,
            shm,
            surface: None,
            device: Some(manager.get_data_device(&seat, &qh, ())),
            manager,
            configured: None,
            pointer_at: (0.0, 0.0),
            shift: false,
            ctrl: false,
            offers: HashMap::new(),
            selection: None,
            set_clipboard: false,
            seen: seen.clone(),
            conn: conn.clone(),
        };
        let surface = w.compositor.create_surface(&qh, ());
        let xdg = wm.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        top.set_title("gasho-senju test".into());
        top.set_app_id("gasho-senju-test".into());
        top.set_fullscreen(None);
        surface.commit();
        w.surface = Some(surface);
        let (asks, rx) = mpsc::channel::<Ask>();
        std::thread::spawn(move || {
            let (xdg, _top, _seat) = (xdg, top, seat);
            loop {
                if queue.dispatch_pending(&mut w).is_err() {
                    return;
                }
                if let Some((serial, cw, ch)) = w.configured.take() {
                    xdg.ack_configure(serial);
                    let size = if cw > 0 && ch > 0 { (cw, ch) } else { (1440, 900) };
                    w.seen.lock().unwrap().size = Some(size);
                    w.draw(&qh);
                }
                loop {
                    match rx.try_recv() {
                        Ok(Ask::Clipboard(tx)) => match w.selection.clone() {
                            Some(o) => read_offer(&w.conn, &o, tx),
                            None => {
                                let _ = tx.send(None);
                            }
                        },
                        Err(mpsc::TryRecvError::Empty) => break,
                        // Dropped: the window goes with its connection.
                        Err(mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                let _ = queue.flush();
                let Some(guard) = queue.prepare_read() else { continue };
                let ready = {
                    let fd = guard.connection_fd();
                    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                    poll(&mut fds, Some(&Timespec::try_from(Duration::from_millis(20)).unwrap())).unwrap_or(0)
                };
                if ready > 0 {
                    if guard.read().is_err() {
                        return;
                    }
                } else {
                    drop(guard);
                }
            }
        });
        let tw = TestWindow { seen, asks };
        // The focus comes with a keyboard: GNOME's headless desktop has none until the RemoteDesktop session's.
        tw.until("the test window to show", |s| s.size.is_some());
        tw
    }

    fn clipboard(&self) -> Option<String> {
        let (tx, rx) = mpsc::channel();
        self.asks.send(Ask::Clipboard(tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).ok().flatten()
    }

    fn until(&self, what: &str, f: impl Fn(&Seen) -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if f(&self.seen.lock().unwrap()) {
                return;
            }
            sleep(Duration::from_millis(20));
        }
        let s = self.seen.lock().unwrap();
        panic!(
            "timed out waiting for {what}: text {:?}, clicks {:?}, focused {}",
            s.text, s.clicks, s.focused
        );
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Window {
    fn event(
        _: &mut Window,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
    }
}

macro_rules! no_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for Window {
            fn event(_: &mut Window, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Window>) {}
        }
    )*};
}
no_events!(WlCompositor, WlShm, WlShmPool, WlSurface, WlDataDeviceManager);

impl Dispatch<WlBuffer, ()> for Window {
    fn event(
        _: &mut Window,
        b: &WlBuffer,
        e: wayland_client::protocol::wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let wayland_client::protocol::wl_buffer::Event::Release = e {
            b.destroy();
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Window {
    fn event(
        _: &mut Window,
        wm: &xdg_wm_base::XdgWmBase,
        e: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Window {
    fn event(
        w: &mut Window,
        _: &xdg_surface::XdgSurface,
        e: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let xdg_surface::Event::Configure { serial } = e {
            let (cw, ch) = w.seen.lock().unwrap().size.unwrap_or((0, 0));
            w.configured = Some((serial, cw, ch));
        }
    }
}

// The toplevel's size comes before the xdg_surface's configure.
impl Window {
    fn sized(&mut self, cw: i32, ch: i32) {
        if cw > 0 && ch > 0 {
            self.seen.lock().unwrap().size = Some((cw, ch));
        }
    }
}

impl Dispatch<WlSeat, ()> for Window {
    fn event(w: &mut Window, seat: &WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Window>) {
        if std::env::var_os("GASHO_SENJU_TEST_TRACE").is_some() {
            eprintln!("test window: {e:?}");
        }
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = e
        {
            // A device comes and goes with the RemoteDesktop session on GNOME's headless desktop.
            match (c.contains(wl_seat::Capability::Pointer), w.pointer.is_some()) {
                (true, false) => w.pointer = Some(seat.get_pointer(qh, ())),
                (false, true) => w.pointer.take().unwrap().release(),
                _ => {}
            }
            match (c.contains(wl_seat::Capability::Keyboard), w.keyboard.is_some()) {
                (true, false) => w.keyboard = Some(seat.get_keyboard(qh, ())),
                (false, true) => {
                    w.keyboard.take().unwrap().release();
                    w.seen.lock().unwrap().focused = false;
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<WlPointer, ()> for Window {
    fn event(w: &mut Window, _: &WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, qh: &QueueHandle<Window>) {
        if std::env::var_os("GASHO_SENJU_TEST_TRACE").is_some() {
            eprintln!("test window: {e:?}");
        }
        match e {
            wl_pointer::Event::Enter {
                surface_x, surface_y, ..
            }
            | wl_pointer::Event::Motion {
                surface_x, surface_y, ..
            } => w.pointer_at = (surface_x, surface_y),
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => {
                let (x, y) = (w.pointer_at.0.floor() as i32, w.pointer_at.1.floor() as i32);
                let (sx, sy, sw, sh) = SQUARE;
                let inside = (sx..sx + sw).contains(&x) && (sy..sy + sh).contains(&y);
                let mut s = w.seen.lock().unwrap();
                s.clicks.push((x, y, button));
                if inside && button == 0x110 && !s.green {
                    s.green = true;
                    drop(s);
                    w.draw(qh);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for Window {
    fn event(
        w: &mut Window,
        _: &WlKeyboard,
        e: wl_keyboard::Event,
        _: &(),
        conn: &Connection,
        qh: &QueueHandle<Window>,
    ) {
        match e {
            wl_keyboard::Event::Enter { serial, .. } => {
                w.seen.lock().unwrap().focused = true;
                if !w.set_clipboard {
                    w.set_clipboard = true;
                    let source = w.manager.create_data_source(qh, ());
                    source.offer(TEXT_TYPE.into());
                    w.device.as_ref().unwrap().set_selection(Some(&source), serial);
                }
            }
            wl_keyboard::Event::Leave { .. } => w.seen.lock().unwrap().focused = false,
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                w.shift = mods_depressed & 1 != 0;
                w.ctrl = mods_depressed & 4 != 0;
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                if w.ctrl && key == 47 {
                    // Ctrl+V: what the clipboard has.
                    if let Some(offer) = w.selection.clone() {
                        let (tx, rx) = mpsc::channel();
                        read_offer(conn, &offer, tx);
                        let seen = w.seen.clone();
                        std::thread::spawn(move || {
                            if let Ok(Some(t)) = rx.recv() {
                                seen.lock().unwrap().text.push_str(&t);
                            }
                        });
                    }
                } else if key == 14 {
                    w.seen.lock().unwrap().text.pop();
                } else if !w.ctrl
                    && let Some(c) = us_key(key, w.shift)
                {
                    w.seen.lock().unwrap().text.push(c);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataDevice, ()> for Window {
    fn event(
        w: &mut Window,
        _: &WlDataDevice,
        e: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        match e {
            wl_data_device::Event::DataOffer { id } => {
                w.offers.insert(id.id(), Vec::new());
            }
            wl_data_device::Event::Selection { id } => w.selection = id,
            _ => {}
        }
    }

    wayland_client::event_created_child!(Window, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for Window {
    fn event(
        w: &mut Window,
        o: &WlDataOffer,
        e: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = e {
            w.offers.entry(o.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<WlDataSource, ()> for Window {
    fn event(
        _: &mut Window,
        s: &WlDataSource,
        e: wl_data_source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        match e {
            wl_data_source::Event::Send { fd, .. } => {
                let mut f = std::fs::File::from(fd);
                let _ = f.write_all(ORIGINAL.as_bytes());
            }
            wl_data_source::Event::Cancelled => s.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Window {
    fn event(
        w: &mut Window,
        _: &xdg_toplevel::XdgToplevel,
        e: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = e {
            w.sized(width, height);
        }
    }
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn picture(r: &Value) -> Frame {
    let data = r["image"]["data"].as_str().expect("an image");
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
    Frame::from_png(&bytes).unwrap()
}

/// The stop key gasho-senju asks for, as a keyboard presses it: Control_L, Alt_L, Shift_L and s.
const STOP_KEYS: [u32; 4] = [0xffe3, 0xffe9, 0xffe1, 0x73];

/// The restore token of the presser's session, on GNOME.
const PRESSER_TOKEN: &str = "0b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";

/// Presses keys from outside gasho-senju, as the person's keyboard does: a RemoteDesktop session of the test's own
/// (keyboard only), started with its consent given beforehand, in the test's desktop only. The test does not register
/// an app ID: the portals know it as a host app without one ("").
struct Presser {
    remote: RemoteDesktop,
    session: ashpd::desktop::Session<RemoteDesktop>,
}

impl Presser {
    async fn open(which: &str) -> Presser {
        let out = match which {
            "kde" => gdbus(&[
                "org.freedesktop.impl.portal.PermissionStore.SetPermission",
                "kde-authorized",
                "true",
                "remote-desktop",
                "",
                "['yes']",
            ]),
            // A keyboard, and no screen.
            "gnome" => gdbus(&[
                "org.freedesktop.impl.portal.PermissionStore.Set",
                "remote-desktop",
                "true",
                PRESSER_TOKEN,
                "{'': ['yes']}",
                "<('GNOME', uint32 1, <(int64 0, int64 0, uint32 1, false, @a(uuv) [])>)>",
            ]),
            other => panic!("no presser on the desktop {other}"),
        };
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        // Not ashpd's own connection, which goes with the runtime of the first test that uses it.
        let bus = ashpd::zbus::Connection::session().await.expect("the session bus");
        let remote = RemoteDesktop::with_connection(bus)
            .await
            .expect("the RemoteDesktop portal");
        let session = remote.create_session(Default::default()).await.expect("a session");
        let token = (which == "gnome").then_some(PRESSER_TOKEN);
        remote
            .select_devices(
                &session,
                SelectDevicesOptions::default()
                    .set_devices(DeviceType::KEYBOARD)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(token),
            )
            .await
            .expect("SelectDevices");
        let started = remote
            .start(&session, None, StartOptions::default())
            .await
            .expect("Start")
            .response()
            .expect("the presser's session starts without asking");
        assert!(started.devices().contains(DeviceType::KEYBOARD));
        Presser { remote, session }
    }

    /// Presses the keys together, and lets them go.
    async fn press(&self, syms: &[u32]) {
        for (down, list) in [(true, syms.to_vec()), (false, syms.iter().rev().copied().collect())] {
            for k in list {
                let state = if down { KeyState::Pressed } else { KeyState::Released };
                self.remote
                    .notify_keyboard_keysym(&self.session, k as i32, state, NotifyKeyboardKeysymOptions::default())
                    .await
                    .expect("a key");
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        }
    }
}

/// The record's notes of the desktop (gasho-senju's record of commands and answers).
fn notes(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|l| l["event"] == "desktop")
        .filter_map(|l| l["detail"].as_str().map(str::to_string))
        .collect()
}

/// The session is up: the screens are there, and no one is waited for.
fn ready(s: &Value) -> bool {
    s.get("needsHuman").is_none() && !s["screens"].as_array().unwrap().is_empty()
}

/// The status `f` holds of, within 30 s; else the test fails with the last status (gasho-senju sends one as its
/// state changes, and may wait for the person for ever).
async fn status_within(conn: &mut Senju, what: &str, f: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    let found = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let s = conn.status().await;
            if f(&s) {
                return s;
            }
            last = s;
        }
    })
    .await;
    found.unwrap_or_else(|_| panic!("timed out waiting for {what}; the last status: {last}"))
}

/// Keeps a screenshot for whoever wants to look (GASHO_SENJU_SHOT_DIR).
fn keep(name: &str, f: &Frame) {
    if let Ok(dir) = std::env::var("GASHO_SENJU_SHOT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/{name}.png"), f.png()).unwrap();
    }
}

fn gdbus(args: &[&str]) -> std::process::Output {
    let mut c = Command::new("gdbus");
    c.args([
        "call",
        "--session",
        "--dest",
        "org.freedesktop.impl.portal.PermissionStore",
        "--object-path",
        "/org/freedesktop/impl/portal/PermissionStore",
        "--method",
    ]);
    c.args(args).output().expect("gdbus")
}

/// GNOME's monitor in the test's desktop (mutter --headless --virtual-monitor), as its portal matches it.
const GNOME_MONITOR: &str = "MetaVendor:MetaVirtualMonitor:0x00";

/// Gives the consent beforehand, in the test's desktop only (on a real machine, the person answers the desktop's
/// question). KDE: its permission store's kde-authorized / remote-desktop. GNOME, which has none: what its portal
/// keeps when the person said yes (xdg-desktop-portal's remote-desktop table, the session's restore data for its
/// monitor), with the restore token for it where gasho-senju keeps it.
fn give_consent(which: &str, token: &Path) {
    let app = gasho_senju_wayland::APP_ID;
    let out = match which {
        "kde" => gdbus(&[
            "org.freedesktop.impl.portal.PermissionStore.SetPermission",
            "kde-authorized",
            "true",
            "remote-desktop",
            app,
            "['yes']",
        ]),
        "gnome" => {
            let id = "6a7e3c1e-2b4d-4f6a-9c8e-0d1f2a3b4c5d";
            std::fs::create_dir_all(token.parent().unwrap()).unwrap();
            std::fs::write(token, id).unwrap();
            // ("GNOME", 1, <(created, last used, keyboard and pointer, no clipboard, [(stream 0, a monitor, <it>)])>)
            let data = format!(
                "<('GNOME', uint32 1, <(int64 0, int64 0, uint32 3, false, [(uint32 0, uint32 1, <'{GNOME_MONITOR}'>)])>)>"
            );
            gdbus(&[
                "org.freedesktop.impl.portal.PermissionStore.Set",
                "remote-desktop",
                "true",
                id,
                &format!("{{'{app}': ['yes']}}"),
                &data,
            ])
        }
        other => panic!("no consent for the desktop {other}"),
    };
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// Takes back the consent given beforehand (KDE's); on GNOME, the restore token is all there is of it.
fn take_back_consent(which: &str) {
    if which == "kde" {
        gdbus(&[
            "org.freedesktop.impl.portal.PermissionStore.DeletePermission",
            "kde-authorized",
            "remote-desktop",
            gasho_senju_wayland::APP_ID,
        ]);
    }
}

fn senju(bin: &str, display: &str, config: &Path, log: &Path, state: &Path) -> Running {
    Running(
        Command::new(bin)
            .args(["run", "--log"])
            .arg(log)
            .env("GASHO_SENJU_CONFIG", config)
            .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
            .env("XDG_STATE_HOME", state)
            .env("WAYLAND_DISPLAY", display)
            .env("XDG_SESSION_TYPE", "wayland")
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn on_a_wayland_desktop_it_waits_for_the_consent_captures_clicks_and_pastes_japanese() {
    let Some((display, which)) = desktop() else { return };
    let window = TestWindow::open(&display);
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let log = dir.path().join("senju.jsonl");
    let state: PathBuf = dir.path().join("state");
    let token = state.join("gasho/senju-wayland.token");
    let bin = env!("CARGO_BIN_EXE_gasho-senju");

    let out = Command::new(bin)
        .args(["register", "--server", &hub.url, "--code", CODE, "--name", "wayland"])
        .env("GASHO_SENJU_CONFIG", &config)
        .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // Without the consent, the desktop asks the person: gasho-senju says it waits for them, and does nothing.
    {
        let _senju = senju(bin, &display, &config, &log, &state);
        let mut conn = hub.next().await;
        assert_eq!(conn.hello["platform"], "wayland");
        let status = status_within(&mut conn, "the question", |s| s.get("needsHuman").is_some()).await;
        assert!(
            status["needsHuman"].as_str().unwrap().contains("問いに答えて"),
            "{status}"
        );
        let r = conn.request("asking", json!({ "type": "screenshot" })).await;
        assert_eq!(r["refused"]["kind"], "needsHuman", "{r}");
        assert!(!token.exists());
    }
    // The desktop's question goes with the session.
    sleep(Duration::from_secs(1));

    // With the consent (the person's, on a real machine).
    give_consent(&which, &token);
    let senju_ = senju(bin, &display, &config, &log, &state);
    let mut conn = hub.next().await;
    assert_eq!(conn.hello["deviceId"], DEVICE_ID);
    let status = status_within(&mut conn, "the session", ready).await;
    let size = window.seen.lock().unwrap().size.unwrap();
    let screen = &status["screens"][0];
    assert_eq!(screen["primary"], true);
    assert_eq!(
        (screen["width"].as_i64().unwrap(), screen["height"].as_i64().unwrap()),
        (i64::from(size.0), i64::from(size.1))
    );
    // The consent is kept for the next time.
    assert!(token.exists(), "the restore token is kept");

    // Captured as it is.
    let r = conn.request("shot", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    let f = picture(&r);
    keep("1-screenshot", &f);
    // The colors are read away from where the pointer goes: kwin's virtual output has it in its picture.
    assert_eq!(f.pixel(210, 160), RED);
    assert_eq!(f.pixel(60, 60), WHITE);

    // GNOME's headless desktop makes its pointer and keyboard as the session's first input comes, and that input
    // goes to none: a click on the white and a Shift make them.
    let r = conn
        .request("wake-pointer", json!({ "type": "click", "x": 100, "y": 100 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    let r = conn
        .request("wake-keyboard", json!({ "type": "key", "keys": "shift" }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    sleep(Duration::from_millis(500));

    // Clicked where the screenshot says; the answer shows what the click did.
    let r = conn
        .request("click", json!({ "type": "click", "x": 250, "y": 200 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the click", |s| s.green);
    // The click gave the window the focus (the desktop's question had it).
    window.until("the test window to have the focus", |s| s.focused);
    // The click on the white reaches the window on KDE, whose devices are there from the start.
    assert_eq!(window.seen.lock().unwrap().clicks.last(), Some(&(250, 200, 0x110)));
    let f = picture(&r);
    keep("2-clicked", &f);
    assert_eq!(f.pixel(210, 160), GREEN);

    // Typed as keys: what every keyboard has.
    let ascii = "Hello, 1+1=2!";
    let r = conn
        .request(
            "type",
            json!({ "type": "type_text", "text": ascii, "screenshot": false }),
        )
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the typed text", |s| s.text == ascii);

    // Japanese is pasted, and the clipboard has again what it had.
    assert_eq!(window.clipboard().as_deref(), Some(ORIGINAL));
    let japanese = "こんにちは、世界。ｶﾀｶﾅ と 漢字";
    let r = conn
        .request("paste", json!({ "type": "type_text", "text": japanese }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the pasted text", |s| s.text == format!("{ascii}{japanese}"));
    keep("3-pasted", &picture(&r));
    window.until("the focus back after pasting", |s| s.focused);
    assert_eq!(window.clipboard().as_deref(), Some(ORIGINAL));

    let r = conn
        .request("key", json!({ "type": "key", "keys": "BackSpace", "count": 2 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the keys", |s| s.text == format!("{ascii}こんにちは、世界。ｶﾀｶﾅ と "));
    let r = conn.request("nokey", json!({ "type": "key", "keys": "ctrl+あ" })).await;
    assert!(r.get("refused").is_some(), "{r}");

    // The stop key: the desktop gave the keys asked for (the record says which), and commands may not press them.
    let end = Instant::now() + Duration::from_secs(5);
    let note = loop {
        if let Some(n) = notes(&log).into_iter().find(|n| n.starts_with("the stop key is")) {
            break n;
        }
        assert!(Instant::now() < end, "no note of the stop key: {:?}", notes(&log));
        sleep(Duration::from_millis(100));
    };
    assert!(!note.contains("as asked") && !note.contains("cannot read"), "{note}");
    let r = conn
        .request("own-stop", json!({ "type": "key", "keys": "ctrl+alt+shift+s" }))
        .await;
    assert!(r.get("refused").is_some(), "{r}");
    // Pressed from outside gasho-senju (as the person's keyboard), it stops gasho-senju: every command is refused.
    let presser = Presser::open(&which).await;
    presser.press(&STOP_KEYS).await;
    status_within(&mut conn, "the stop key's stop", |s| s["stopped"] == true).await;
    let r = conn.request("stopped", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");
    assert!(r["refused"]["reason"].as_str().unwrap().contains("で戻すまで"), "{r}");
    assert!(
        !window.seen.lock().unwrap().text.ends_with('S'),
        "the stop key reaches no window"
    );
    // Pressed again, it starts again.
    sleep(Duration::from_millis(1200));
    presser.press(&STOP_KEYS).await;
    status_within(&mut conn, "the stop key's start", |s| s["stopped"] == false).await;
    let r = conn.request("resumed", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");

    // A command it cannot read is answered by its requestId, and does nothing.
    let clicks = window.seen.lock().unwrap().clicks.len();
    conn.send(json!({
        "type": "screen.request",
        "requestId": "unknown-field",
        "session": { "machine": "m1", "sessionId": "s1" },
        "command": { "type": "click", "x": 250, "y": 200, "force": 3 },
    }))
    .await;
    assert_eq!(conn.result("unknown-field").await["refused"]["kind"], "unsupported");
    sleep(Duration::from_millis(300));
    assert_eq!(
        window.seen.lock().unwrap().clicks.len(),
        clicks,
        "the command it could not read did nothing"
    );
    drop(senju_);

    // The next time, the restore token brings the session back without asking (the consent given beforehand gone).
    // The portal keeps the session's consent again as it closes.
    take_back_consent(&which);
    sleep(Duration::from_secs(1));
    let _senju = senju(bin, &display, &config, &log, &state);
    let mut conn = hub.next().await;
    status_within(&mut conn, "the restored session", ready).await;
    let r = conn.request("restored", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    assert_eq!(picture(&r).pixel(210, 160), GREEN);

    // The record has the commands and their answers, not the images.
    let text = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(
        lines
            .iter()
            .any(|l| l["kind"] == "command" && l["requestId"] == "paste")
    );
    assert!(lines.iter().all(|l| l["result"]["image"].get("data").is_none()));
}

/// Calls a method on the session bus (`method` with its interface); its answer, as gdbus writes it.
fn call(dest: &str, path: &str, method: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new("gdbus")
        .args(["call", "--session", "--dest", dest, "--object-path", path])
        .args(["--method", method])
        .args(args)
        .output()
        .expect("gdbus");
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("{method}: {}", String::from_utf8_lossy(&out.stderr)))
    }
}

/// Turns GNOME's monitor, as its settings do (`transform`: 0 as it was, 1 by 90 degrees), until the next change.
fn turn_gnome_monitor(transform: u32) -> Result<(), String> {
    let config = |method: &str, args: &[&str]| {
        call(
            "org.gnome.Mutter.DisplayConfig",
            "/org/gnome/Mutter/DisplayConfig",
            &format!("org.gnome.Mutter.DisplayConfig.{method}"),
            args,
        )
    };
    // (uint32 <serial>, [((<connector>, <vendor>, <product>, <serial>), [(<mode>, 1440, 900, ...
    let state = config("GetCurrentState", &[])?;
    let serial = state
        .trim_start_matches("(uint32 ")
        .split(',')
        .next()
        .unwrap_or_default();
    let mut quoted = state.split('\'').skip(1).step_by(2);
    let (Some(connector), Some(mode)) = (quoted.next(), quoted.find(|q| q.contains('@'))) else {
        return Err(format!("no monitor in {state}"));
    };
    let serial = format!("uint32 {serial}");
    let monitors = format!("[(0, 0, 1.0, uint32 {transform}, true, [('{connector}', '{mode}', @a{{sv}} {{}})])]");
    // Method 1: for now, without asking the person to keep it.
    config("ApplyMonitorsConfig", &[&serial, "uint32 1", &monitors, "@a{sv} {}"]).map(|_| ())
}

/// Scales KDE's output, as its settings do. Only its logical size changes: kwin's stream goes on as it was.
fn scale_kde_output(scale: &str) -> Result<(), String> {
    let out = Command::new("timeout")
        .args(["20", "kscreen-doctor"])
        .arg(format!("output.Virtual-0.scale.{scale}"))
        .env("QT_QPA_PLATFORM", "wayland")
        .output()
        .expect("kscreen-doctor (libkscreen-bin)");
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "kscreen-doctor: {}: {}{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// The desktop's screen, changed as the person changes it in the desktop's settings, and put back when dropped.
struct ScreenChange {
    gnome: bool,
    /// The screen's logical size now.
    size: (i32, i32),
}

impl ScreenChange {
    fn make(which: &str) -> ScreenChange {
        let gnome = which == "gnome";
        let (changed, size) = if gnome {
            (turn_gnome_monitor(1), (900, 1440))
        } else {
            (scale_kde_output("1.25"), (1152, 720))
        };
        // Before the assert: a change half made is put back too.
        let change = ScreenChange { gnome, size };
        assert_eq!(changed, Ok(()));
        change
    }
}

impl Drop for ScreenChange {
    fn drop(&mut self) {
        let back = if self.gnome {
            turn_gnome_monitor(0)
        } else {
            scale_kde_output("1")
        };
        if let Err(e) = back {
            eprintln!("the screen is not put back: {e}");
        }
    }
}

/// GNOME lets no session see or use the screen, and closes those there are, until this is dropped: what its lock
/// screen does as it comes.
struct NoRemoteAccess;

impl NoRemoteAccess {
    fn eval(what: &str) -> Result<String, String> {
        call(
            "org.gnome.Shell",
            "/org/gnome/Shell",
            "org.gnome.Shell.Eval",
            &[&format!("global.backend.get_remote_access_controller().{what}()")],
        )
    }

    fn start() -> NoRemoteAccess {
        let said = NoRemoteAccess::eval("inhibit_remote_access").unwrap();
        assert!(said.starts_with("(true,"), "{said}");
        NoRemoteAccess
    }
}

impl Drop for NoRemoteAccess {
    fn drop(&mut self) {
        let _ = NoRemoteAccess::eval("uninhibit_remote_access");
    }
}

/// GNOME says that its screen is locked (wayland/tests/screensaver.py), until this is dropped.
struct SaysLocked;

impl SaysLocked {
    fn set(locked: &str) -> Result<String, String> {
        call(
            "org.gnome.ScreenSaver",
            "/org/gnome/ScreenSaver",
            "org.gnome.ScreenSaver.SetActive",
            &[locked],
        )
    }

    fn start() -> SaysLocked {
        SaysLocked::set("true").unwrap();
        SaysLocked
    }
}

impl Drop for SaysLocked {
    fn drop(&mut self) {
        let _ = SaysLocked::set("false");
    }
}

/// gasho-senju registered and running, its session up by the consent given beforehand.
struct Started {
    conn: Senju,
    token: PathBuf,
    log: PathBuf,
    // Dropped in this order: the program, then its files and its server.
    _senju: Running,
    _dir: tempfile::TempDir,
    _hub: TestHub,
}

async fn started(display: &str, which: &str) -> Started {
    // The desktop's question of the test before goes with its session.
    sleep(Duration::from_secs(1));
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let state = dir.path().join("state");
    let token = state.join("gasho/senju-wayland.token");
    let bin = env!("CARGO_BIN_EXE_gasho-senju");
    let out = Command::new(bin)
        .args(["register", "--server", &hub.url, "--code", CODE, "--name", "wayland"])
        .env("GASHO_SENJU_CONFIG", &config)
        .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    give_consent(which, &token);
    let log = dir.path().join("senju.jsonl");
    let senju = senju(bin, display, &config, &log, &state);
    let mut conn = hub.next().await;
    status_within(&mut conn, "the session", ready).await;
    // From here, only the restore token brings the session back.
    take_back_consent(which);
    Started {
        conn,
        token,
        log,
        _senju: senju,
        _dir: dir,
        _hub: hub,
    }
}

/// The first screenshot `f` holds of, within 30 s. Commands are refused while the session is not there; a screenshot
/// that is answered is of the screen as it is now: of `size`.
async fn shot_within(conn: &mut Senju, what: &str, size: (i32, i32), f: impl Fn(&Frame) -> bool) -> Frame {
    let end = Instant::now() + Duration::from_secs(30);
    for n in 0.. {
        let r = conn
            .request(&format!("{what} {n}"), json!({ "type": "screenshot" }))
            .await;
        let last = match r.get("refused") {
            Some(refused) => refused.to_string(),
            None => {
                let p = picture(&r);
                assert_eq!((p.width as i32, p.height as i32), size, "{what}: the screen as it was");
                if f(&p) {
                    return p;
                }
                "a screenshot without it".to_string()
            }
        };
        assert!(Instant::now() < end, "timed out waiting for {what}: {last}");
        sleep(Duration::from_millis(100));
    }
    unreachable!()
}

fn red_square(f: &Frame) -> bool {
    f.pixel(210, 160) == RED && f.pixel(60, 60) == WHITE
}

/// Clicks, and waits until the test window has the click, there.
async fn click(conn: &mut Senju, window: &TestWindow, (x, y): (i32, i32)) -> Value {
    let r = conn
        .request(&format!("click {x},{y}"), json!({ "type": "click", "x": x, "y": y }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    // Within a pixel: a scaled screen's coordinates are rounded.
    window.until(&format!("the click at {x},{y}"), |s| {
        s.clicks
            .iter()
            .any(|(cx, cy, b)| (cx - x).abs() <= 1 && (cy - y).abs() <= 1 && *b == 0x110)
    });
    r
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_screens_change_the_screens_as_they_are_now_are_captured_and_clicked() {
    let Some((display, which)) = desktop() else { return };
    let window = TestWindow::open(&display);
    let mut up = started(&display, &which).await;
    shot_within(&mut up.conn, "the screen before", (1440, 900), red_square).await;

    let change = ScreenChange::make(&which);
    let (w, h) = change.size;
    window.until("the test window over the changed screen", |s| s.size == Some((w, h)));
    // The desktop tells gasho-senju and the test window at once, by ways of their own.
    sleep(Duration::from_millis(200));
    let f = shot_within(&mut up.conn, "the changed screen", (w, h), red_square).await;
    keep("4-changed", &f);
    let status = status_within(&mut up.conn, "the changed screens", |s| {
        ready(s) && s["screens"][0]["width"] == w && s["screens"][0]["height"] == h
    })
    .await;
    assert_eq!(status["stopped"], false, "{status}");

    // GNOME's headless desktop makes a session's pointer as its first input comes, and that input goes to none.
    let r = up
        .conn
        .request("wake-pointer", json!({ "type": "click", "x": 100, "y": 100 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    sleep(Duration::from_millis(500));
    let r = click(&mut up.conn, &window, (250, 200)).await;
    assert_eq!(picture(&r).pixel(210, 160), GREEN);
    // At the far corner, which the screen as it was has elsewhere or not at all.
    click(&mut up.conn, &window, (w - 50, h - 50)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_consent_does_not_come_back_after_a_change_the_person_is_waited_for() {
    let Some((display, which)) = desktop() else { return };
    let _window = TestWindow::open(&display);
    let mut up = started(&display, &which).await;

    // A restore token the desktop knows nothing of: it asks the person.
    std::fs::write(&up.token, "11111111-2222-4333-8444-555555555555").unwrap();
    let _change = ScreenChange::make(&which);
    let status = status_within(&mut up.conn, "the question", |s| s.get("needsHuman").is_some()).await;
    assert!(
        status["needsHuman"].as_str().unwrap().contains("問いに答えて"),
        "{status}"
    );
    assert_eq!(status["stopped"], false, "{status}");
    let r = up.conn.request("asking", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "needsHuman", "{r}");
}

#[tokio::test(flavor = "multi_thread")]
async fn when_gnome_locks_the_person_is_waited_for_and_commands_go_again_once_unlocked() {
    let Some((display, which)) = desktop() else { return };
    if which != "gnome" {
        eprintln!("skipped: only GNOME closes the session as it locks");
        return;
    }
    let window = TestWindow::open(&display);
    let mut up = started(&display, &which).await;
    shot_within(&mut up.conn, "the screen before", (1440, 900), red_square).await;

    // GNOME closes the sessions first, and says that it is locked a moment after.
    let closed = NoRemoteAccess::start();
    sleep(Duration::from_millis(300));
    let locked = SaysLocked::start();
    let status = status_within(&mut up.conn, "the lock", |s| s.get("needsHuman").is_some()).await;
    assert!(
        status["needsHuman"].as_str().unwrap().contains("ロックされています"),
        "{status}"
    );
    assert_eq!(status["stopped"], false, "{status}");
    let r = up.conn.request("locked", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "needsHuman", "{r}");

    // Unlocked, it lets the sessions in before it says so.
    drop(closed);
    drop(locked);
    let status = status_within(&mut up.conn, "the session after the lock", ready).await;
    assert_eq!(status["stopped"], false, "{status}");
    shot_within(&mut up.conn, "the screen after the lock", (1440, 900), red_square).await;
    let r = up
        .conn
        .request("wake-pointer", json!({ "type": "click", "x": 100, "y": 100 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    sleep(Duration::from_millis(500));
    click(&mut up.conn, &window, (250, 200)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_sharing_ends_without_a_lock_it_stops() {
    let Some((display, which)) = desktop() else { return };
    if which != "gnome" {
        eprintln!("skipped: the test ends the sharing by GNOME's shell");
        return;
    }
    let _window = TestWindow::open(&display);
    let mut up = started(&display, &which).await;

    let closed = NoRemoteAccess::start();
    let status = status_within(&mut up.conn, "the stop", |s| s["stopped"] == true).await;
    assert!(status.get("needsHuman").is_none(), "{status}");
    // It stays stopped when the desktop would let it in again.
    drop(closed);
    sleep(Duration::from_secs(2));
    let r = up.conn.request("stopped", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");
    assert!(
        r["refused"]["reason"]
            .as_str()
            .unwrap()
            .contains("画面の共有を止めました"),
        "{r}"
    );
}

/// Ends the program that has `name` on the session bus, as a crash does, and has the bus start it again, unless
/// gasho-senju's own calls do.
fn start_again(name: &str) {
    let bus = |method: &str, args: &[&str]| {
        call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            &format!("org.freedesktop.DBus.{method}"),
            args,
        )
    };
    let owner = || bus("GetNameOwner", &[name]);
    let before = owner().unwrap();
    // (uint32 <pid>,)
    let said = bus("GetConnectionUnixProcessID", &[name]).unwrap();
    let pid = said.rsplit(|c: char| !c.is_ascii_digit()).find(|s| !s.is_empty());
    let killed = Command::new("kill").args(["-KILL", pid.unwrap()]).status().unwrap();
    assert!(killed.success());
    let end = Instant::now() + Duration::from_secs(20);
    while !owner().is_ok_and(|now| now != before) {
        assert!(Instant::now() < end, "{name} is not started again");
        let _ = bus("StartServiceByName", &[name, "0"]);
        sleep(Duration::from_millis(100));
    }
}

/// How many times the desktop gave gasho-senju the stop key, by its record.
fn stop_keys_given(log: &Path) -> usize {
    let notes = notes(log);
    notes.iter().filter(|n| n.starts_with("the stop key is")).count()
}

/// With `name` on the session bus started again, gasho-senju sees and uses the screen again without the person, and
/// the stop key stops it.
async fn it_goes_on_when_started_again(display: &str, which: &str, name: &str) {
    let window = TestWindow::open(display);
    let mut up = started(display, which).await;
    shot_within(&mut up.conn, "the screen before", (1440, 900), red_square).await;
    assert_eq!(stop_keys_given(&up.log), 1);

    start_again(name);
    let end = Instant::now() + Duration::from_secs(30);
    while stop_keys_given(&up.log) < 2 {
        assert!(
            Instant::now() < end,
            "the stop key is not asked for again: {:?}",
            notes(&up.log)
        );
        sleep(Duration::from_millis(100));
    }

    // Commands are refused until the session is there again.
    shot_within(&mut up.conn, "the screen after", (1440, 900), red_square).await;
    // GNOME's headless desktop makes a session's pointer as its first input comes, and that input goes to none.
    let r = up
        .conn
        .request("wake-pointer", json!({ "type": "click", "x": 100, "y": 100 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    sleep(Duration::from_millis(500));
    let r = click(&mut up.conn, &window, (250, 200)).await;
    assert_eq!(picture(&r).pixel(210, 160), GREEN);
    assert_eq!(stop_keys_given(&up.log), 2, "asked for once more: {:?}", notes(&up.log));

    let presser = Presser::open(which).await;
    // The presser's first key makes its keyboard on GNOME's headless desktop: a Shift.
    presser.press(&STOP_KEYS[2..3]).await;
    sleep(Duration::from_millis(700));
    presser.press(&STOP_KEYS).await;
    status_within(&mut up.conn, "the stop key's stop", |s| s["stopped"] == true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_part_behind_the_portal_is_started_again_the_stop_key_still_stops_it() {
    let Some((display, which)) = desktop() else { return };
    let part = format!("org.freedesktop.impl.portal.desktop.{which}");
    it_goes_on_when_started_again(&display, &which, &part).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_portal_itself_is_started_again_input_goes_on_and_the_stop_key_still_stops_it() {
    let Some((display, which)) = desktop() else { return };
    it_goes_on_when_started_again(&display, &which, "org.freedesktop.portal.Desktop").await;
}
