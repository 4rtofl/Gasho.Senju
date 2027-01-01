// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The clipboard, for pasting what the keyboard cannot type (GNOME's RemoteDesktop portal cannot send a character as
//! itself, and neither GNOME 45 nor KDE 6.1 has the portal's Clipboard). A Wayland client may read and set the
//! clipboard (wl_data_device) only while it has the keyboard's focus, so gasho-senju shows a window of one transparent
//! pixel for a moment, as wl-copy does: it reads what was on the clipboard, puts the text there, and goes, and the
//! focus goes back to the window it came from, where Ctrl+V pastes. Then it comes again to put back what was there.
//!
//! What a person copied is not lost to it: when nothing of what is on the clipboard can be read, the text is not put
//! there, and when another client set the clipboard after the text, what was there before is not put back over it. Only
//! where that client has the same text there is it put back: wl-clip-persist sets what others copied again, itself.
//!
//! A Wayland clipboard is served by the client that set it: gasho-senju keeps what it put back for as long as it
//! runs, on a thread of its own (until another client sets the clipboard). The thread ends with its connection to the
//! display; the next text to paste begins another.
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::WlDataDeviceManager;
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::xdg_surface::{self, XdgSurface};
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use wayland_protocols::xdg::shell::client::xdg_wm_base::{self, XdgWmBase};

/// The types a text is offered as.
const TEXT_TYPES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "TEXT",
    "STRING",
];
/// What is kept of the clipboard to put it back: no more than this, all of its types together.
const KEEP_AT_MOST: usize = 32 * 1024 * 1024;
const FOCUS_WAIT: Duration = Duration::from_millis(1500);
/// How long one type of the clipboard may take to read, and all of them together.
const READ_WAIT: Duration = Duration::from_millis(500);
const KEEP_WAIT: Duration = Duration::from_secs(2);
/// How long the text stays for the window it is pasted in: until it was read, for no longer than this.
pub(crate) const PASTE_WAIT: Duration = Duration::from_secs(2);
/// And then a moment, for more of its types.
pub(crate) const PASTE_GRACE: Duration = Duration::from_millis(200);
/// What `put` and `put_back` say when the thread ended before it answered.
pub(crate) const ENDED: &str = "the clipboard's thread ended";

/// What connects to the display: once at first, and again when that connection ended.
pub(crate) type Connect = Box<dyn Fn() -> Result<Connection, String> + Send + Sync>;

/// What a data source serves: its types and their bytes.
type Content = Vec<(String, Vec<u8>)>;

enum Job {
    /// Puts `text` on the clipboard, keeping what was there.
    Put(String, mpsc::Sender<Result<(), String>>),
    /// Waits until the pasted text was read, then puts back what was there.
    PutBack(mpsc::Sender<Result<(), String>>),
}

pub struct Clipboard {
    connect: Connect,
    app_id: String,
    thread: Mutex<Thread>,
}

/// The thread that serves the clipboard, for as long as its connection to the display lasts.
struct Thread {
    jobs: mpsc::Sender<Job>,
    wake: OwnedFd,
}

impl Clipboard {
    /// Connects to the Wayland display (WAYLAND_DISPLAY), and serves the clipboard on a thread of its own.
    pub fn open(app_id: &str) -> Result<Clipboard, String> {
        Clipboard::on(
            || Connection::connect_to_env().map_err(|e| format!("cannot connect to the Wayland display: {e}")),
            app_id,
        )
    }

    /// The clipboard of the display that `connect` connects to.
    pub fn on(
        connect: impl Fn() -> Result<Connection, String> + Send + Sync + 'static,
        app_id: &str,
    ) -> Result<Clipboard, String> {
        let thread = Thread::start(connect()?, app_id)?;
        Ok(Clipboard {
            connect: Box::new(connect),
            app_id: app_id.to_string(),
            thread: Mutex::new(thread),
        })
    }

    /// Puts `text` on the clipboard (keeping what was there), and gives the focus back. When what was there cannot be
    /// kept, it stays, and this is an error.
    pub fn put(&self, text: &str) -> Result<(), String> {
        let mut thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        let put = |thread: &Thread| thread.ask(|tx| Job::Put(text.to_string(), tx));
        if let Some(answer) = put(&thread) {
            return answer;
        }
        // Its connection to the display ended (kwin crashed, and started again): this one is to the display of now.
        *thread = Thread::start((self.connect)()?, &self.app_id)?;
        put(&thread).unwrap_or_else(|| Err(ENDED.into()))
    }

    /// Puts back what was on the clipboard, once the text was pasted (or after a while), unless another client set the
    /// clipboard to something else meanwhile.
    pub fn put_back(&self) -> Result<(), String> {
        let thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        thread.ask(Job::PutBack).unwrap_or_else(|| Err(ENDED.into()))
    }
}

impl Thread {
    fn start(conn: Connection, app_id: &str) -> Result<Thread, String> {
        let (wake_rx, wake) = rustix::pipe::pipe().map_err(|e| e.to_string())?;
        let (jobs, rx) = mpsc::channel();
        let mut client = Client::new(conn, app_id.to_string())?;
        std::thread::Builder::new()
            .name("wayland-clipboard".into())
            .spawn(move || client.serve(rx, wake_rx))
            .map_err(|e| e.to_string())?;
        Ok(Thread { jobs, wake })
    }

    /// The thread's answer (None: it ended before it answered).
    fn ask(&self, job: impl FnOnce(mpsc::Sender<Result<(), String>>) -> Job) -> Option<Result<(), String>> {
        let (tx, rx) = mpsc::channel();
        self.jobs.send(job(tx)).ok()?;
        let _ = rustix::io::write(&self.wake, &[1]);
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(answer) => Some(answer),
            Err(mpsc::RecvTimeoutError::Timeout) => Some(Err("the clipboard did not answer".into())),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
        }
    }
}

#[derive(Default)]
struct State {
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    wm: Option<XdgWmBase>,
    device: Option<WlDataDevice>,
    keyboard: Option<WlKeyboard>,
    /// The types of each offer.
    offers: HashMap<wayland_client::backend::ObjectId, Vec<String>>,
    /// The clipboard now, when another client has it.
    selection: Option<WlDataOffer>,
    /// The serial of the last time the keyboard's focus came to gasho-senju's window, and whether it has it.
    entered: Option<u32>,
    focused: bool,
    configured: Option<u32>,
    /// What gasho-senju's own data sources serve.
    sources: HashMap<wayland_client::backend::ObjectId, Content>,
    /// gasho-senju's data source that has the clipboard now, if one has it.
    owner: Option<wayland_client::backend::ObjectId>,
    /// How many times the text was read since it could be pasted.
    pasted: usize,
    pasting: Option<wayland_client::backend::ObjectId>,
}

struct Client {
    conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    st: State,
    manager: WlDataDeviceManager,
    app_id: String,
    /// What was on the clipboard before the text was put there (None: nothing).
    kept: Option<Content>,
    /// The text that was put there last.
    text: String,
}

impl Client {
    fn new(conn: Connection, app_id: String) -> Result<Client, String> {
        let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| format!("Wayland: {e}"))?;
        let qh = queue.handle();
        let mut st = State::default();
        let need = |what: &str| format!("the Wayland display has no {what}");
        st.compositor = Some(globals.bind(&qh, 4..=6, ()).map_err(|_| need("wl_compositor"))?);
        st.shm = Some(globals.bind(&qh, 1..=1, ()).map_err(|_| need("wl_shm"))?);
        st.wm = Some(globals.bind(&qh, 1..=6, ()).map_err(|_| need("xdg_wm_base"))?);
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).map_err(|_| need("wl_seat"))?;
        let manager: WlDataDeviceManager = globals
            .bind(&qh, 1..=3, ())
            .map_err(|_| need("wl_data_device_manager"))?;
        st.device = Some(manager.get_data_device(&seat, &qh, ()));
        // The seat's capabilities bring its keyboard.
        queue.roundtrip(&mut st).map_err(|e| format!("Wayland: {e}"))?;
        queue.roundtrip(&mut st).map_err(|e| format!("Wayland: {e}"))?;
        Ok(Client {
            conn,
            queue,
            qh,
            st,
            manager,
            app_id,
            kept: None,
            text: String::new(),
        })
    }

    /// Reads and dispatches the display's events for up to `wait`, or until `done`.
    fn pump(&mut self, wait: Duration, done: impl Fn(&State) -> bool) -> Result<bool, String> {
        pump(&mut self.queue, &mut self.st, wait, done)
    }

    fn serve(&mut self, jobs: mpsc::Receiver<Job>, wake: OwnedFd) {
        loop {
            if let Err(e) = self
                .queue
                .dispatch_pending(&mut self.st)
                .and_then(|_| match self.queue.flush() {
                    Err(e) if would_block(&e) => Ok(()),
                    r => r.map_err(wayland_client::DispatchError::Backend),
                })
            {
                gasho_senju_core::log_warn!("the Wayland display's connection ended: {e}");
                return;
            }
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let (display, woken) = {
                let fd = guard.connection_fd();
                let mut fds = [PollFd::new(&fd, PollFlags::IN), PollFd::new(&wake, PollFlags::IN)];
                if poll(&mut fds, None).is_err() {
                    (false, false)
                } else {
                    (!fds[0].revents().is_empty(), !fds[1].revents().is_empty())
                }
            };
            if display {
                if let Err(e) = guard.read()
                    && !would_block(&e)
                {
                    gasho_senju_core::log_warn!("the Wayland display's connection ended: {e}");
                    return;
                }
            } else {
                drop(guard);
            }
            if woken {
                let mut b = [0u8; 64];
                let _ = rustix::io::read(&wake, &mut b);
            }
            while let Ok(job) = jobs.try_recv() {
                match job {
                    Job::Put(text, done) => {
                        let _ = done.send(self.put(&text));
                    }
                    Job::PutBack(done) => {
                        let _ = done.send(self.put_back());
                    }
                }
            }
        }
    }

    /// Shows the window of one transparent pixel, and waits for the keyboard's focus: its serial.
    fn come(&mut self) -> Result<(WlSurface, XdgSurface, XdgToplevel, WlBuffer), String> {
        let st = &mut self.st;
        st.entered = None;
        st.focused = false;
        st.configured = None;
        let surface = st.compositor.as_ref().unwrap().create_surface(&self.qh, ());
        let xdg = st.wm.as_ref().unwrap().get_xdg_surface(&surface, &self.qh, ());
        let top = xdg.get_toplevel(&self.qh, ());
        top.set_title("Gasho Senju".into());
        top.set_app_id(self.app_id.clone());
        surface.commit();
        let fd = rustix::fs::memfd_create("gasho-senju", rustix::fs::MemfdFlags::CLOEXEC).map_err(|e| e.to_string())?;
        let mut file = std::fs::File::from(fd);
        file.write_all(&[0, 0, 0, 0]).map_err(|e| e.to_string())?;
        let pool: WlShmPool = st.shm.as_ref().unwrap().create_pool(file.as_fd(), 4, &self.qh, ());
        let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, &self.qh, ());
        pool.destroy();
        if !self.pump(FOCUS_WAIT, |s| s.configured.is_some())? {
            Self::go_away(&surface, &xdg, &top, &buffer);
            return Err("the desktop did not show gasho-senju's window for the clipboard".into());
        }
        xdg.ack_configure(self.st.configured.unwrap());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, 1, 1);
        surface.commit();
        if !self.pump(FOCUS_WAIT, |s| s.entered.is_some())? {
            Self::go_away(&surface, &xdg, &top, &buffer);
            let _ = self.conn.flush();
            return Err(
                "the desktop did not give the keyboard's focus to gasho-senju's window for the clipboard".into(),
            );
        }
        Ok((surface, xdg, top, buffer))
    }

    fn go_away(surface: &WlSurface, xdg: &XdgSurface, top: &XdgToplevel, buffer: &WlBuffer) {
        top.destroy();
        xdg.destroy();
        surface.destroy();
        buffer.destroy();
    }

    /// Goes, and gives the focus back to the window it came from.
    fn leave(&mut self, parts: (WlSurface, XdgSurface, XdgToplevel, WlBuffer)) -> Result<(), String> {
        Self::go_away(&parts.0, &parts.1, &parts.2, &parts.3);
        self.conn.flush().map_err(|e| e.to_string())?;
        // Until the focus has gone (the desktop may not say so for a window that is gone), or a moment.
        self.pump(Duration::from_millis(300), |s| !s.focused)?;
        self.pump(Duration::from_millis(100), |_| false)?;
        Ok(())
    }

    /// Has every event the display sent until now.
    fn catch_up(&mut self) -> Result<(), String> {
        self.queue
            .roundtrip(&mut self.st)
            .map(|_| ())
            .map_err(|e| format!("Wayland: {e}"))
    }

    /// What another client has on the clipboard now, read in each of its types (None: nothing). An error when there is
    /// something that must not be replaced: none of it could be read, or it was copied while the clipboard was read.
    fn read_selection(&mut self) -> Result<Option<Content>, String> {
        // mutter and kwin say what is on the clipboard just after they give the focus.
        self.catch_up()?;
        let Some(offer) = self.st.selection.clone() else {
            return Ok(None);
        };
        let types = self.st.offers.get(&offer.id()).cloned().unwrap_or_default();
        let end = Instant::now() + KEEP_WAIT;
        let mut out = Vec::new();
        let mut total = 0;
        for t in &types {
            let wait = READ_WAIT.min(end.saturating_duration_since(Instant::now()));
            if wait.is_zero() {
                break;
            }
            let Some(bytes) = self.receive(&offer, t, wait, KEEP_AT_MOST - total) else {
                continue;
            };
            total += bytes.len();
            out.push((t.clone(), bytes));
            if total >= KEEP_AT_MOST {
                break;
            }
        }
        if out.is_empty() && !types.is_empty() {
            return Err("what is on the clipboard could not be read, and would be lost".into());
        }
        self.catch_up()?;
        if self.st.selection.as_ref() != Some(&offer) {
            return Err("the clipboard changed while it was read".into());
        }
        Ok(Some(out))
    }

    /// What the offer has of the type: None when it takes longer than `wait` or is longer than `limit`.
    fn receive(&self, offer: &WlDataOffer, mime: &str, wait: Duration, limit: usize) -> Option<Vec<u8>> {
        let (rx, tx) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).ok()?;
        offer.receive(mime.to_string(), tx.as_fd());
        let _ = self.conn.flush();
        drop(tx);
        read_all(rx, wait, limit)
    }

    /// Whether another client has the text on the clipboard now, the same as it was put there. When what it has cannot
    /// be read, or changes meanwhile, it is taken for something else.
    fn text_is_still_there(&mut self) -> bool {
        if self.catch_up().is_err() {
            return false;
        }
        let Some(offer) = self.st.selection.clone() else {
            return false;
        };
        let types = self.st.offers.get(&offer.id()).cloned().unwrap_or_default();
        let Some(mime) = TEXT_TYPES.into_iter().find(|t| types.iter().any(|o| o == t)) else {
            return false;
        };
        let there = self.receive(&offer, mime, READ_WAIT, self.text.len());
        there.as_deref() == Some(self.text.as_bytes())
            && self.catch_up().is_ok()
            && self.st.selection.as_ref() == Some(&offer)
    }

    fn source(&mut self, content: Content) -> WlDataSource {
        let source = self.manager.create_data_source(&self.qh, ());
        for (t, _) in &content {
            source.offer(t.clone());
        }
        self.st.sources.insert(source.id(), content);
        source
    }

    fn put(&mut self, text: &str) -> Result<(), String> {
        let parts = self.come()?;
        let serial = self.st.entered.unwrap_or_default();
        // What gasho-senju put back itself is what it serves (reading it would wait for itself); another client's is
        // read now.
        if self.st.owner.is_none() {
            match self.read_selection() {
                Ok(kept) => self.kept = kept,
                Err(e) => {
                    let _ = self.leave(parts);
                    return Err(e);
                }
            }
        }
        let content: Content = TEXT_TYPES
            .iter()
            .map(|t| (t.to_string(), text.as_bytes().to_vec()))
            .collect();
        let source = self.source(content);
        self.text = text.to_string();
        self.st.pasting = Some(source.id());
        self.st.owner = Some(source.id());
        self.st.device.as_ref().unwrap().set_selection(Some(&source), serial);
        self.leave(parts)?;
        // mutter and Klipper read what is new on the clipboard at once, to keep a copy of it, and have done so by now:
        // who reads it from here on is the window it is pasted in.
        self.st.pasted = 0;
        Ok(())
    }

    fn put_back(&mut self) -> Result<(), String> {
        // Where another client has set the text again, the window it is pasted in reads it from there, and nothing says
        // so here: it has the whole of the time.
        self.pump(PASTE_WAIT, |s| s.pasted > 0)?;
        self.pump(PASTE_GRACE, |_| false)?;
        let pasting = self.st.pasting.take();
        let parts = self.come()?;
        // Another client set the clipboard after the text: what the person copied stays.
        if self.st.owner != pasting && !self.text_is_still_there() {
            self.kept = None;
            return self.leave(parts);
        }
        let serial = self.st.entered.unwrap_or_default();
        let device = self.st.device.clone().unwrap();
        match self.kept.clone() {
            Some(content) if !content.is_empty() => {
                let source = self.source(content);
                self.st.owner = Some(source.id());
                device.set_selection(Some(&source), serial);
            }
            _ => {
                device.set_selection(None, serial);
                self.st.owner = None;
                self.kept = None;
            }
        }
        self.leave(parts)
    }
}

/// Reads and dispatches the display's events for up to `wait`, or until `done`.
pub(crate) fn pump<S>(
    queue: &mut EventQueue<S>,
    st: &mut S,
    wait: Duration,
    done: impl Fn(&S) -> bool,
) -> Result<bool, String> {
    let end = Instant::now() + wait;
    loop {
        queue.dispatch_pending(st).map_err(|e| format!("Wayland: {e}"))?;
        if done(st) {
            return Ok(true);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        match queue.flush() {
            Err(e) if would_block(&e) => {}
            r => r.map_err(|e| format!("Wayland: {e}"))?,
        }
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let ready = {
            let fd = guard.connection_fd();
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            let t = Timespec::try_from(left.min(Duration::from_millis(50))).unwrap_or_default();
            poll(&mut fds, Some(&t)).map_err(|e| e.to_string())? > 0
        };
        if ready {
            match guard.read() {
                Err(e) if would_block(&e) => {}
                r => {
                    r.map_err(|e| format!("Wayland: {e}"))?;
                }
            }
        }
    }
}

/// The display had nothing to read (or write) just then. `read` and `flush` say so as an error that is not final: the
/// connection goes on, and the caller asks again.
pub(crate) fn would_block(e: &WaylandError) -> bool {
    matches!(e, WaylandError::Io(io) if io.kind() == ErrorKind::WouldBlock)
}

/// Reads a pipe until its end, for up to `wait`: None when it takes longer or is longer than `limit`.
fn read_all(fd: OwnedFd, wait: Duration, limit: usize) -> Option<Vec<u8>> {
    let end = Instant::now() + wait;
    let mut file = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        let ready = {
            let mut fds = [PollFd::new(&file, PollFlags::IN)];
            let t = Timespec::try_from(left).unwrap_or_default();
            poll(&mut fds, Some(&t)).ok()? > 0
        };
        if !ready {
            return None;
        }
        match file.read(&mut buf) {
            Ok(0) => return Some(out),
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                if out.len() > limit {
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut State,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
    }
}

macro_rules! no_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for State {
            fn event(_: &mut State, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {}
        }
    )*};
}
no_events!(
    WlCompositor,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlSurface,
    WlDataDeviceManager,
    XdgToplevel
);

impl Dispatch<WlSeat, ()> for State {
    fn event(st: &mut State, seat: &WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<State>) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = e
        {
            // On GNOME's headless desktop, the keyboard comes and goes with a RemoteDesktop session's.
            match (c.contains(wl_seat::Capability::Keyboard), st.keyboard.is_some()) {
                (true, false) => st.keyboard = Some(seat.get_keyboard(qh, ())),
                (false, true) => {
                    st.keyboard.take().unwrap().release();
                    st.focused = false;
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(st: &mut State, _: &WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match e {
            wl_keyboard::Event::Enter { serial, .. } => {
                st.entered = Some(serial);
                st.focused = true;
            }
            wl_keyboard::Event::Leave { .. } => st.focused = false,
            _ => {}
        }
    }
}

impl Dispatch<XdgWmBase, ()> for State {
    fn event(_: &mut State, wm: &XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            wm.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for State {
    fn event(st: &mut State, _: &XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let xdg_surface::Event::Configure { serial } = e {
            st.configured = Some(serial);
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        st: &mut State,
        _: &WlDataDevice,
        e: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match e {
            wl_data_device::Event::DataOffer { id } => {
                st.offers.insert(id.id(), Vec::new());
            }
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = st.selection.take()
                    && Some(&old) != id.as_ref()
                {
                    st.offers.remove(&old.id());
                    old.destroy();
                }
                st.selection = id;
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(
        st: &mut State,
        offer: &WlDataOffer,
        e: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = e {
            st.offers.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<WlDataSource, ()> for State {
    fn event(
        st: &mut State,
        source: &WlDataSource,
        e: wl_data_source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match e {
            wl_data_source::Event::Send { mime_type, fd } => {
                if st.pasting.as_ref() == Some(&source.id()) {
                    st.pasted += 1;
                }
                let bytes = st
                    .sources
                    .get(&source.id())
                    .and_then(|c| c.iter().find(|(t, _)| *t == mime_type))
                    .map(|(_, b)| b.clone())
                    .unwrap_or_default();
                // On a thread of its own: the reader may be slow, and the display's events go on meanwhile.
                std::thread::spawn(move || {
                    let mut f = std::fs::File::from(fd);
                    let _ = f.write_all(&bytes);
                });
            }
            wl_data_source::Event::Cancelled => {
                if st.owner.as_ref() == Some(&source.id()) {
                    st.owner = None;
                }
                st.sources.remove(&source.id());
                source.destroy();
            }
            _ => {}
        }
    }
}
