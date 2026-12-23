// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! A Wayland compositor with no screen, in the test's process: what gasho-senju's clipboards ask of a desktop
//! (wl_data_device for a window with the keyboard's focus, and ext-data-control). The other apps are the test itself:
//! it copies, slowly or without ever handing it over, and pastes.
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::sleep;
use std::time::{Duration, Instant};

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::{self, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_protocols::xdg::shell::server::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::XdgToplevel,
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_server::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::{self, WlCompositor},
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{self, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_keyboard::WlKeyboard,
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::{self, WlShmPool},
    wl_surface::{self, WlSurface},
};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource};

/// How long the test waits for what comes at once.
const WAIT: Duration = Duration::from_secs(5);

/// How an app hands over what was copied from it.
#[derive(Clone, Copy)]
pub enum Answer {
    Now(&'static [u8]),
    After(Duration, &'static [u8]),
    Never,
}

/// Who has the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Nobody,
    App,
    Senju,
}

type Ask = Box<dyn FnOnce(&mut Desktop) + Send>;

/// The compositor, as the test uses it. It ends when this is dropped.
pub struct FakeCompositor {
    asks: mpsc::Sender<Ask>,
}

impl FakeCompositor {
    /// A desktop with nothing on its clipboard, and gasho-senju's connection to it.
    pub fn start() -> (FakeCompositor, wayland_client::Connection) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (asks, rx) = mpsc::channel::<Ask>();
        std::thread::spawn(move || {
            let mut display = Display::<Desktop>::new().unwrap();
            let mut dh = display.handle();
            dh.create_global::<Desktop, WlCompositor, _>(4, ());
            dh.create_global::<Desktop, WlShm, _>(1, ());
            dh.create_global::<Desktop, WlSeat, _>(5, ());
            dh.create_global::<Desktop, XdgWmBase, _>(1, ());
            dh.create_global::<Desktop, WlDataDeviceManager, _>(3, ());
            dh.create_global::<Desktop, ExtDataControlManagerV1, _>(1, ());
            dh.insert_client(ours, Arc::new(())).unwrap();
            let mut desktop = Desktop {
                dh,
                serial: 0,
                clipboard: Clipboard::Nobody,
                changes: 0,
                asked: false,
                waiting: Vec::new(),
                device: None,
                control: None,
                keyboard: None,
                window: None,
            };
            loop {
                let _ = display.dispatch_clients(&mut desktop);
                loop {
                    match rx.try_recv() {
                        Ok(ask) => ask(&mut desktop),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                let _ = display.flush_clients();
                sleep(Duration::from_millis(2));
            }
        });
        let conn = wayland_client::Connection::from_socket(theirs).unwrap();
        (FakeCompositor { asks }, conn)
    }

    fn ask<T: Send + 'static>(&self, f: impl FnOnce(&mut Desktop) -> T + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        self.asks
            .send(Box::new(move |desktop: &mut Desktop| {
                let _ = tx.send(f(desktop));
            }))
            .unwrap();
        rx.recv_timeout(WAIT).expect("the compositor answers")
    }

    /// An app copies: its types, and how it hands each of them over.
    pub fn copy(&self, content: &[(&str, Answer)]) {
        let content = content.iter().map(|(t, a)| (t.to_string(), *a)).collect();
        self.ask(move |d| d.set_clipboard(Clipboard::App(content)));
    }

    /// An app pastes: what the clipboard has of the type (None: nothing).
    pub fn paste(&self, mime: &str) -> Option<Vec<u8>> {
        let mime = mime.to_string();
        let pipe = self.ask(move |d| {
            if !d.types()?.contains(&mime) {
                return None;
            }
            let (rx, tx) = rustix::pipe::pipe().unwrap();
            d.hand_over(&mime, tx);
            Some(rx)
        })?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = File::from(pipe).read_to_end(&mut out);
            let _ = tx.send(out);
        });
        Some(rx.recv_timeout(WAIT).expect("what is on the clipboard is handed over"))
    }

    pub fn holder(&self) -> Holder {
        self.ask(|d| match d.clipboard {
            Clipboard::Nobody => Holder::Nobody,
            Clipboard::App(_) => Holder::App,
            Clipboard::Senju(_) => Holder::Senju,
        })
    }

    /// Whether gasho-senju's window is there.
    pub fn has_window(&self) -> bool {
        self.ask(|d| d.window.is_some())
    }

    /// Waits until the app that copied last is asked for it.
    pub fn until_asked(&self) {
        let end = Instant::now() + WAIT;
        while !self.ask(|d| d.asked) {
            assert!(Instant::now() < end, "timed out waiting for the clipboard to be read");
            sleep(Duration::from_millis(5));
        }
    }
}

/// The types a source of gasho-senju offers.
type Types = Mutex<Vec<String>>;

enum Source {
    Data(WlDataSource),
    Control(ExtDataControlSourceV1),
}

impl Source {
    fn types(&self) -> Vec<String> {
        let types = match self {
            Source::Data(s) => s.data::<Types>(),
            Source::Control(s) => s.data::<Types>(),
        };
        types.unwrap().lock().unwrap().clone()
    }

    fn send(&self, mime: &str, fd: OwnedFd) {
        match self {
            Source::Data(s) => s.send(mime.to_string(), fd.as_fd()),
            Source::Control(s) => s.send(mime.to_string(), fd.as_fd()),
        }
    }

    fn cancelled(&self) {
        match self {
            Source::Data(s) => s.cancelled(),
            Source::Control(s) => s.cancelled(),
        }
    }
}

enum Clipboard {
    Nobody,
    App(Vec<(String, Answer)>),
    Senju(Source),
}

/// gasho-senju's window, which it shows to have the keyboard's focus.
struct Window {
    surface: WlSurface,
    xdg: XdgSurface,
    configured: bool,
    has_buffer: bool,
    focused: bool,
}

struct Desktop {
    dh: DisplayHandle,
    serial: u32,
    clipboard: Clipboard,
    /// How many times the clipboard was set: an offer made before the last one hands nothing over.
    changes: u32,
    /// Whether the app that copied last was asked for it.
    asked: bool,
    /// The pipes an app was given and never writes to.
    waiting: Vec<OwnedFd>,
    device: Option<WlDataDevice>,
    control: Option<ExtDataControlDeviceV1>,
    keyboard: Option<WlKeyboard>,
    window: Option<Window>,
}

impl Desktop {
    fn next_serial(&mut self) -> u32 {
        self.serial += 1;
        self.serial
    }

    fn set_clipboard(&mut self, to: Clipboard) {
        if let Clipboard::Senju(source) = std::mem::replace(&mut self.clipboard, to) {
            source.cancelled();
        }
        self.changes += 1;
        self.asked = false;
        // wl_data_device tells the client that has the keyboard's focus; data-control, always.
        if self.window.as_ref().is_some_and(|w| w.focused) {
            self.tell_device();
        }
        self.tell_control();
    }

    /// The types on the clipboard (None: nothing is there).
    fn types(&self) -> Option<Vec<String>> {
        match &self.clipboard {
            Clipboard::Nobody => None,
            Clipboard::App(content) => Some(content.iter().map(|(t, _)| t.clone()).collect()),
            Clipboard::Senju(source) => Some(source.types()),
        }
    }

    /// Whoever has the clipboard writes what it has of the type to `fd`.
    fn hand_over(&mut self, mime: &str, fd: OwnedFd) {
        match &self.clipboard {
            Clipboard::Nobody => {}
            Clipboard::Senju(source) => source.send(mime, fd),
            Clipboard::App(content) => {
                self.asked = true;
                let Some((_, answer)) = content.iter().find(|(t, _)| t == mime) else {
                    return;
                };
                let (wait, bytes) = match *answer {
                    Answer::Now(bytes) => (Duration::ZERO, bytes),
                    Answer::After(wait, bytes) => (wait, bytes),
                    Answer::Never => {
                        self.waiting.push(fd);
                        return;
                    }
                };
                std::thread::spawn(move || {
                    sleep(wait);
                    let _ = File::from(fd).write_all(bytes);
                });
            }
        }
    }

    fn tell_device(&self) {
        let Some(device) = &self.device else { return };
        let Some(types) = self.types() else {
            device.selection(None);
            return;
        };
        let Some(client) = device.client() else { return };
        let offer = client
            .create_resource::<WlDataOffer, u32, Desktop>(&self.dh, device.version(), self.changes)
            .unwrap();
        device.data_offer(&offer);
        for t in types {
            offer.offer(t);
        }
        device.selection(Some(&offer));
    }

    fn tell_control(&self) {
        let Some(device) = &self.control else { return };
        let Some(types) = self.types() else {
            device.selection(None);
            return;
        };
        let Some(client) = device.client() else { return };
        let offer = client
            .create_resource::<ExtDataControlOfferV1, u32, Desktop>(&self.dh, device.version(), self.changes)
            .unwrap();
        device.data_offer(&offer);
        for t in types {
            offer.offer(t);
        }
        device.selection(Some(&offer));
    }

    /// The window's surface was committed: it is configured first, and has the focus once it has something to show.
    fn committed(&mut self) {
        let serial = self.next_serial();
        let Some(w) = &mut self.window else { return };
        if !w.configured {
            w.configured = true;
            w.xdg.configure(serial);
        } else if w.has_buffer && !w.focused {
            w.focused = true;
            let surface = w.surface.clone();
            // The focus, then the clipboard: in this order from mutter and kwin.
            if let Some(keyboard) = &self.keyboard {
                keyboard.enter(serial, &surface, Vec::new());
            }
            self.tell_device();
        }
    }
}

macro_rules! globals {
    ($($t:ty),*) => {$(
        impl GlobalDispatch<$t, ()> for Desktop {
            fn bind(
                _: &mut Desktop,
                _: &DisplayHandle,
                _: &Client,
                new: New<$t>,
                _: &(),
                init: &mut DataInit<'_, Desktop>,
            ) {
                init.init(new, ());
            }
        }
    )*};
}
globals!(
    WlCompositor,
    WlShm,
    XdgWmBase,
    WlDataDeviceManager,
    ExtDataControlManagerV1
);

impl GlobalDispatch<WlSeat, ()> for Desktop {
    fn bind(
        _: &mut Desktop,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlSeat>,
        _: &(),
        init: &mut DataInit<'_, Desktop>,
    ) {
        init.init(new, ()).capabilities(wl_seat::Capability::Keyboard);
    }
}

/// What the desktop does with the requests of an interface: with itself, the request, the object's data, and what
/// makes new objects.
macro_rules! requests {
    ($t:ty, $data:ty, |$desktop:ident, $request:ident, $udata:ident, $init:ident| $body:block) => {
        impl Dispatch<$t, $data> for Desktop {
            fn request(
                $desktop: &mut Desktop,
                _: &Client,
                _: &$t,
                $request: <$t as Resource>::Request,
                $udata: &$data,
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Desktop>,
            ) $body
        }
    };
}

requests!(WlCompositor, (), |_d, request, _data, init| {
    if let wl_compositor::Request::CreateSurface { id } = request {
        init.init(id, ());
    }
});

requests!(WlShm, (), |_d, request, _data, init| {
    if let wl_shm::Request::CreatePool { id, .. } = request {
        init.init(id, ());
    }
});

requests!(WlShmPool, (), |_d, request, _data, init| {
    if let wl_shm_pool::Request::CreateBuffer { id, .. } = request {
        init.init(id, ());
    }
});

requests!(WlBuffer, (), |_d, _request, _data, _init| {});

requests!(WlSeat, (), |d, request, _data, init| {
    if let wl_seat::Request::GetKeyboard { id } = request {
        d.keyboard = Some(init.init(id, ()));
    }
});

requests!(WlKeyboard, (), |_d, _request, _data, _init| {});

requests!(XdgWmBase, (), |d, request, _data, init| {
    if let xdg_wm_base::Request::GetXdgSurface { id, surface } = request {
        d.window = Some(Window {
            surface,
            xdg: init.init(id, ()),
            configured: false,
            has_buffer: false,
            focused: false,
        });
    }
});

requests!(XdgSurface, (), |_d, request, _data, init| {
    if let xdg_surface::Request::GetToplevel { id } = request {
        init.init(id, ());
    }
});

requests!(XdgToplevel, (), |_d, _request, _data, _init| {});

requests!(WlSurface, (), |d, request, _data, _init| {
    match request {
        wl_surface::Request::Attach { buffer, .. } => {
            if let Some(w) = &mut d.window {
                w.has_buffer = buffer.is_some();
            }
        }
        wl_surface::Request::Commit => d.committed(),
        wl_surface::Request::Destroy => d.window = None,
        _ => {}
    }
});

requests!(WlDataDeviceManager, (), |d, request, _data, init| {
    match request {
        wl_data_device_manager::Request::CreateDataSource { id } => {
            init.init(id, Types::default());
        }
        wl_data_device_manager::Request::GetDataDevice { id, .. } => d.device = Some(init.init(id, ())),
        _ => {}
    }
});

requests!(WlDataDevice, (), |d, request, _data, _init| {
    if let wl_data_device::Request::SetSelection { source, .. } = request {
        d.set_clipboard(source.map_or(Clipboard::Nobody, |s| Clipboard::Senju(Source::Data(s))));
    }
});

requests!(WlDataSource, Types, |_d, request, types, _init| {
    if let wl_data_source::Request::Offer { mime_type } = request {
        types.lock().unwrap().push(mime_type);
    }
});

requests!(WlDataOffer, u32, |d, request, change, _init| {
    if let wl_data_offer::Request::Receive { mime_type, fd } = request
        && *change == d.changes
    {
        d.hand_over(&mime_type, fd);
    }
});

requests!(ExtDataControlManagerV1, (), |d, request, _data, init| {
    match request {
        ext_data_control_manager_v1::Request::CreateDataSource { id } => {
            init.init(id, Types::default());
        }
        ext_data_control_manager_v1::Request::GetDataDevice { id, .. } => {
            d.control = Some(init.init(id, ()));
            d.tell_control();
        }
        _ => {}
    }
});

requests!(ExtDataControlDeviceV1, (), |d, request, _data, _init| {
    if let ext_data_control_device_v1::Request::SetSelection { source } = request {
        d.set_clipboard(source.map_or(Clipboard::Nobody, |s| Clipboard::Senju(Source::Control(s))));
    }
});

requests!(ExtDataControlSourceV1, Types, |_d, request, types, _init| {
    if let ext_data_control_source_v1::Request::Offer { mime_type } = request {
        types.lock().unwrap().push(mime_type);
    }
});

requests!(ExtDataControlOfferV1, u32, |d, request, change, _init| {
    if let ext_data_control_offer_v1::Request::Receive { mime_type, fd } = request
        && *change == d.changes
    {
        d.hand_over(&mime_type, fd);
    }
});
