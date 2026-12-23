// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Clipboard for Hyprland using `ext_data_control_manager_v1` (preferred) or `zwlr_data_control_manager_v1`.
//! Unlike `wl_data_device`, data-control protocols do not require creating a window or stealing keyboard focus.
//!
//! Safety guarantees:
//! - Reading the previous selection requires reaching EOF within a bounded total deadline; partial reads, I/O errors,
//!   or selections exceeding `KEEP_AT_MOST` abort `put()` before replacing the clipboard.
//! - Before restoring, pending Wayland events are processed; if our temporary source already lost ownership
//!   (`Cancelled`), restore is skipped so the user's new copy is never overwritten.
//! - Primary selection offers are destroyed immediately, and `Finished` disables the device.
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};

// Advertise only UTF-8 text MIME types (never Latin-1 `STRING`).
const TEXT_TYPES: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
const KEEP_AT_MOST: usize = 32 * 1024 * 1024;
const SAVE_TIMEOUT: Duration = Duration::from_secs(2);
const READ_TIMEOUT: Duration = Duration::from_millis(500);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const PASTE_GRACE: Duration = Duration::from_millis(150);
const MAX_ACTIVE_WRITERS: usize = 8;

static ACTIVE_WRITERS: AtomicUsize = AtomicUsize::new(0);

type Content = Vec<(String, Vec<u8>)>;

enum Job {
    Put {
        text: String,
        expires: Instant,
        reply: mpsc::Sender<Result<(), String>>,
    },
    PutBack {
        reply: mpsc::Sender<Result<(), String>>,
    },
}

pub struct Clipboard {
    jobs: mpsc::Sender<Job>,
    wake: OwnedFd,
}

impl Clipboard {
    pub fn open() -> Result<Clipboard, String> {
        Clipboard::on(|| {
            Connection::connect_to_env().map_err(|e| format!("cannot connect to the Wayland display: {e}"))
        })
    }

    /// The clipboard of the display that `connect` connects to.
    pub fn on(connect: impl Fn() -> Result<Connection, String> + Send + Sync + 'static) -> Result<Clipboard, String> {
        let conn = connect()?;
        let (wake_rx, wake) = rustix::pipe::pipe().map_err(|e| e.to_string())?;
        let (jobs, rx) = mpsc::channel();
        let mut client = Client::new(conn)?;
        std::thread::Builder::new()
            .name("hyprland-clipboard".into())
            .spawn(move || client.serve(rx, wake_rx))
            .map_err(|e| e.to_string())?;
        Ok(Clipboard { jobs, wake })
    }

    fn ask(&self, job: impl FnOnce(mpsc::Sender<Result<(), String>>) -> Job) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.jobs
            .send(job(tx))
            .map_err(|_| "the clipboard's thread ended".to_string())?;
        let _ = rustix::io::write(&self.wake, &[1]);
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| "the clipboard did not answer".to_string())?
    }

    pub fn put(&self, text: &str) -> Result<(), String> {
        let expires = Instant::now() + Duration::from_secs(9);
        self.ask(|reply| Job::Put {
            text: text.to_string(),
            expires,
            reply,
        })
    }

    pub fn put_back(&self) -> Result<(), String> {
        self.ask(|reply| Job::PutBack { reply })
    }
}

enum Manager {
    Ext(ExtDataControlManagerV1),
    Wlr(ZwlrDataControlManagerV1),
}

enum Device {
    Ext(ExtDataControlDeviceV1),
    Wlr(ZwlrDataControlDeviceV1),
}

#[derive(Clone)]
enum Offer {
    Ext(ExtDataControlOfferV1),
    Wlr(ZwlrDataControlOfferV1),
}

impl Offer {
    fn id(&self) -> ObjectId {
        match self {
            Offer::Ext(o) => o.id(),
            Offer::Wlr(o) => o.id(),
        }
    }

    fn receive(&self, mime_type: String, fd: std::os::fd::BorrowedFd<'_>) {
        match self {
            Offer::Ext(o) => o.receive(mime_type, fd),
            Offer::Wlr(o) => o.receive(mime_type, fd),
        }
    }

    fn destroy(&self) {
        match self {
            Offer::Ext(o) => o.destroy(),
            Offer::Wlr(o) => o.destroy(),
        }
    }
}

enum Source {
    Ext(ExtDataControlSourceV1),
    Wlr(ZwlrDataControlSourceV1),
}

impl Source {
    fn id(&self) -> ObjectId {
        match self {
            Source::Ext(s) => s.id(),
            Source::Wlr(s) => s.id(),
        }
    }

    fn offer(&self, mime_type: String) {
        match self {
            Source::Ext(s) => s.offer(mime_type),
            Source::Wlr(s) => s.offer(mime_type),
        }
    }
}

impl Device {
    fn set_selection(&self, source: Option<&Source>) {
        match (self, source) {
            (Device::Ext(d), Some(Source::Ext(s))) => d.set_selection(Some(s)),
            (Device::Ext(d), None) => d.set_selection(None),
            (Device::Wlr(d), Some(Source::Wlr(s))) => d.set_selection(Some(s)),
            (Device::Wlr(d), None) => d.set_selection(None),
            _ => {}
        }
    }

    fn destroy(&self) {
        match self {
            Device::Ext(d) => d.destroy(),
            Device::Wlr(d) => d.destroy(),
        }
    }
}

#[derive(Default)]
struct State {
    offers: HashMap<ObjectId, Vec<String>>,
    selection: Option<Offer>,
    sources: HashMap<ObjectId, Content>,
    owner: Option<ObjectId>,
    pasting: Option<ObjectId>,
    finished: bool,
}

impl State {
    fn replace_selection(&mut self, next: Option<Offer>) {
        if let Some(old) = self.selection.take()
            && next.as_ref().map(Offer::id) != Some(old.id())
        {
            self.offers.remove(&old.id());
            old.destroy();
        }
        self.selection = next;
    }

    fn discard_primary(&mut self, offer: Option<Offer>) {
        if let Some(o) = offer {
            self.offers.remove(&o.id());
            o.destroy();
        }
    }

    fn send_data(&mut self, source_id: ObjectId, mime_type: String, fd: OwnedFd) {
        let Some(bytes) = self
            .sources
            .get(&source_id)
            .and_then(|c| c.iter().find(|(t, _)| *t == mime_type))
            .map(|(_, b)| b.clone())
        else {
            return;
        };
        if ACTIVE_WRITERS.load(Ordering::Relaxed) >= MAX_ACTIVE_WRITERS {
            return;
        }
        ACTIVE_WRITERS.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            write_with_timeout(fd, &bytes, WRITE_TIMEOUT);
            ACTIVE_WRITERS.fetch_sub(1, Ordering::Relaxed);
        });
    }

    fn cancel_source(&mut self, source_id: ObjectId) {
        if self.owner.as_ref() == Some(&source_id) {
            self.owner = None;
        }
        self.sources.remove(&source_id);
    }
}

fn write_with_timeout(fd: OwnedFd, bytes: &[u8], timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let mut file = std::fs::File::from(fd);
    let mut offset = 0usize;
    while offset < bytes.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let ts = Timespec {
            tv_sec: remaining.as_secs() as i64,
            tv_nsec: remaining.subsec_nanos() as i64,
        };
        let bfd = file.as_fd();
        let mut pfd = [PollFd::new(&bfd, PollFlags::OUT)];
        match poll(&mut pfd, Some(&ts)) {
            Ok(0) => return,
            Ok(_) => {
                if pfd[0].revents().intersects(PollFlags::ERR | PollFlags::HUP) {
                    return;
                }
                match file.write(&bytes[offset..]) {
                    Ok(0) => return,
                    Ok(n) => offset += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => return,
                }
            }
            Err(e) if e == rustix::io::Errno::INTR => {}
            Err(_) => return,
        }
    }
}

struct Client {
    conn: Connection,
    queue: EventQueue<State>,
    manager: Manager,
    device: Option<Device>,
    state: State,
    saved: Option<Content>,
}

impl Client {
    fn new(conn: Connection) -> Result<Client, String> {
        let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let seat: WlSeat = globals
            .bind(&qh, 1..=9, ())
            .map_err(|e| format!("no wl_seat on this display ({e})"))?;
        let manager = if let Ok(ext) = globals.bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ()) {
            Manager::Ext(ext)
        } else if let Ok(wlr) = globals.bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=2, ()) {
            Manager::Wlr(wlr)
        } else {
            return Err("neither ext_data_control_manager_v1 nor zwlr_data_control_manager_v1 is available".into());
        };
        let device = match &manager {
            Manager::Ext(m) => Device::Ext(m.get_data_device(&seat, &qh, ())),
            Manager::Wlr(m) => Device::Wlr(m.get_data_device(&seat, &qh, ())),
        };
        let mut state = State::default();
        queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
        Ok(Client {
            conn,
            queue,
            manager,
            device: Some(device),
            state,
            saved: None,
        })
    }

    fn serve(&mut self, rx: mpsc::Receiver<Job>, wake: OwnedFd) {
        loop {
            let _ = self.queue.dispatch_pending(&mut self.state);
            let _ = self.conn.flush();
            let guard = self.queue.prepare_read();
            let wake_fd = wake.as_fd();
            let conn_fd = guard.as_ref().map(|g| g.connection_fd());
            let mut pfds = vec![PollFd::new(&wake_fd, PollFlags::IN)];
            if let Some(ref fd) = conn_fd {
                pfds.push(PollFd::new(fd, PollFlags::IN));
            }
            if poll(&mut pfds, None).is_err() {
                continue;
            }
            let wake_revents = pfds[0].revents();
            let conn_ready = pfds
                .get(1)
                .is_some_and(|p| p.revents().intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR));
            drop(pfds);
            if wake_revents.intersects(PollFlags::HUP | PollFlags::ERR) {
                return;
            }
            if wake_revents.contains(PollFlags::IN) {
                let mut buf = [0u8; 64];
                let _ = rustix::io::read(&wake, &mut buf);
                drop(guard);
                loop {
                    match rx.try_recv() {
                        Ok(Job::Put { text, expires, reply }) => {
                            let res = self.put(&text, expires);
                            let _ = reply.send(res);
                        }
                        Ok(Job::PutBack { reply }) => {
                            let _ = reply.send(self.put_back());
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => return,
                    }
                }
            } else if conn_ready
                && let Some(g) = guard
                && let Err(e) = g.read()
                // Nothing to read just then: the connection goes on (as in wayland/src/clipboard.rs).
                && !matches!(&e, WaylandError::Io(io) if io.kind() == ErrorKind::WouldBlock)
            {
                return;
            }
        }
    }

    fn device(&self) -> Result<&Device, String> {
        if self.state.finished {
            return Err("the compositor invalidated the data-control device".into());
        }
        self.device
            .as_ref()
            .ok_or_else(|| "the data-control device is no longer available".into())
    }

    fn read_offer(&mut self, offer: &Offer, mime: &str, left: usize, deadline: Instant) -> Result<Vec<u8>, String> {
        let (rx, tx) = rustix::pipe::pipe().map_err(|e| format!("pipe failed: {e}"))?;
        offer.receive(mime.to_string(), tx.as_fd());
        drop(tx);
        self.conn.flush().map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let per_mime = Instant::now() + READ_TIMEOUT;
        let stop_at = deadline.min(per_mime);
        let mut file = std::fs::File::from(rx);
        let mut buf = [0u8; 8192];
        loop {
            let remaining = stop_at.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!("timed out reading clipboard MIME {mime}"));
            }
            let ts = Timespec {
                tv_sec: remaining.as_secs() as i64,
                tv_nsec: remaining.subsec_nanos() as i64,
            };
            let bfd = file.as_fd();
            let mut pfd = [PollFd::new(&bfd, PollFlags::IN)];
            match poll(&mut pfd, Some(&ts)) {
                Ok(0) => return Err(format!("timed out reading clipboard MIME {mime}")),
                Ok(_) => match file.read(&mut buf) {
                    Ok(0) => return Ok(out),
                    Ok(n) => {
                        if out.len() + n > left {
                            return Err(format!("clipboard exceeds {KEEP_AT_MOST} bytes"));
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(format!("failed to read clipboard MIME {mime}: {e}")),
                },
                Err(e) if e == rustix::io::Errno::INTR => {}
                Err(e) => return Err(format!("poll failed reading clipboard MIME {mime}: {e}")),
            }
        }
    }

    fn save_current(&mut self, deadline: Instant) -> Result<(Option<ObjectId>, Content), String> {
        if let Some(id) = self.state.owner.clone()
            && let Some(content) = self.state.sources.get(&id)
        {
            let sel_id = self.state.selection.as_ref().map(Offer::id);
            return Ok((sel_id, content.clone()));
        }
        // The offer stays the selection until the compositor replaces it: after a failure here, the next `put()` must
        // find the clipboard's contents again, not take it for empty.
        let Some(offer) = self.state.selection.clone() else {
            return Ok((None, Vec::new()));
        };
        let offer_id = offer.id();
        let mimes = self.state.offers.get(&offer_id).cloned().unwrap_or_default();
        let mut saved = Vec::new();
        let mut total = 0usize;
        for mime in mimes {
            if mime == "TARGETS" || mime == "MULTIPLE" || mime == "TIMESTAMP" || mime == "SAVE_TARGETS" {
                continue;
            }
            let bytes = self.read_offer(&offer, &mime, KEEP_AT_MOST.saturating_sub(total), deadline)?;
            total += bytes.len();
            saved.push((mime, bytes));
        }
        Ok((Some(offer_id), saved))
    }

    fn set_source(&mut self, content: Content) -> Result<ObjectId, String> {
        if self.state.finished {
            return Err("the compositor invalidated the data-control device".into());
        }
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| "the data-control device is no longer available".to_string())?;
        let qh = self.queue.handle();
        let source = match &self.manager {
            Manager::Ext(m) => Source::Ext(m.create_data_source(&qh, ())),
            Manager::Wlr(m) => Source::Wlr(m.create_data_source(&qh, ())),
        };
        for (mime, _) in &content {
            source.offer(mime.clone());
        }
        let id = source.id();
        device.set_selection(Some(&source));
        self.state.sources.insert(id.clone(), content);
        self.state.owner = Some(id.clone());
        self.conn.flush().map_err(|e| e.to_string())?;
        self.queue.roundtrip(&mut self.state).map_err(|e| e.to_string())?;
        Ok(id)
    }

    fn put(&mut self, text: &str, expires: Instant) -> Result<(), String> {
        self.device()?;
        self.queue.roundtrip(&mut self.state).map_err(|e| e.to_string())?;
        let deadline = expires.min(Instant::now() + SAVE_TIMEOUT);
        let (orig_offer_id, saved) = self.save_current(deadline)?;
        if Instant::now() >= expires {
            return Err("clipboard paste request expired before replacing selection".into());
        }
        // Check if another client replaced the selection while we were saving it (reading its pipes reads no events).
        self.queue.roundtrip(&mut self.state).map_err(|e| e.to_string())?;
        if self.state.selection.as_ref().map(Offer::id) != orig_offer_id {
            return Err("clipboard changed while saving previous contents".into());
        }
        self.saved = Some(saved);
        let content: Content = TEXT_TYPES
            .iter()
            .map(|t| ((*t).to_string(), text.as_bytes().to_vec()))
            .collect();
        let id = self.set_source(content)?;
        self.state.pasting = Some(id);
        Ok(())
    }

    fn put_back(&mut self) -> Result<(), String> {
        // Keep the temporary text available long enough for the target app to process Ctrl+V even if a clipboard
        // history daemon also reads it first.
        let deadline = Instant::now() + PASTE_GRACE;
        while Instant::now() < deadline {
            let _ = self.queue.dispatch_pending(&mut self.state);
            let _ = self.conn.flush();
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let ts = Timespec {
                tv_sec: remaining.as_secs() as i64,
                tv_nsec: remaining.subsec_nanos() as i64,
            };
            let conn_fd = guard.connection_fd();
            let mut pfd = [PollFd::new(&conn_fd, PollFlags::IN)];
            if let Ok(n) = poll(&mut pfd, Some(&ts))
                && n > 0
            {
                let _ = guard.read();
            }
        }
        self.queue.roundtrip(&mut self.state).map_err(|e| e.to_string())?;
        let pasting = self.state.pasting.take();
        let saved = self.saved.take().unwrap_or_default();
        // If our temporary source already lost ownership (e.g. the user copied something else), do not overwrite it.
        if pasting.is_some() && self.state.owner != pasting {
            return Ok(());
        }
        if self.state.finished {
            return Err("the compositor invalidated the data-control device".into());
        }
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| "the data-control device is no longer available".to_string())?;
        if saved.is_empty() {
            device.set_selection(None);
            self.state.owner = None;
            self.conn.flush().map_err(|e| e.to_string())?;
            self.queue.roundtrip(&mut self.state).map_err(|e| e.to_string())?;
        } else {
            self.set_source(saved)?;
        }
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(d) = self.device.take()
            && !self.state.finished
        {
            d.destroy();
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

impl Dispatch<WlSeat, ()> for State {
    fn event(
        _: &mut State,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
    }
}

macro_rules! ignore_manager {
    ($t:ty) => {
        impl Dispatch<$t, ()> for State {
            fn event(_: &mut State, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {}
        }
    };
}
ignore_manager!(ExtDataControlManagerV1);
ignore_manager!(ZwlrDataControlManagerV1);

impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn event(
        st: &mut State,
        _: &ExtDataControlDeviceV1,
        e: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match e {
            ext_data_control_device_v1::Event::DataOffer { id } => {
                st.offers.insert(id.id(), Vec::new());
            }
            ext_data_control_device_v1::Event::Selection { id } => {
                st.replace_selection(id.map(Offer::Ext));
            }
            ext_data_control_device_v1::Event::PrimarySelection { id } => {
                st.discard_primary(id.map(Offer::Ext));
            }
            ext_data_control_device_v1::Event::Finished => {
                st.finished = true;
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for State {
    fn event(
        st: &mut State,
        offer: &ExtDataControlOfferV1,
        e: ext_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = e {
            st.offers.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for State {
    fn event(
        st: &mut State,
        source: &ExtDataControlSourceV1,
        e: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match e {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                st.send_data(source.id(), mime_type, fd);
            }
            ext_data_control_source_v1::Event::Cancelled => {
                st.cancel_source(source.id());
                source.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for State {
    fn event(
        st: &mut State,
        _: &ZwlrDataControlDeviceV1,
        e: zwlr_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match e {
            zwlr_data_control_device_v1::Event::DataOffer { id } => {
                st.offers.insert(id.id(), Vec::new());
            }
            zwlr_data_control_device_v1::Event::Selection { id } => {
                st.replace_selection(id.map(Offer::Wlr));
            }
            zwlr_data_control_device_v1::Event::PrimarySelection { id } => {
                st.discard_primary(id.map(Offer::Wlr));
            }
            zwlr_data_control_device_v1::Event::Finished => {
                st.finished = true;
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for State {
    fn event(
        st: &mut State,
        offer: &ZwlrDataControlOfferV1,
        e: zwlr_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = e {
            st.offers.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for State {
    fn event(
        st: &mut State,
        source: &ZwlrDataControlSourceV1,
        e: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        match e {
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                st.send_data(source.id(), mime_type, fd);
            }
            zwlr_data_control_source_v1::Event::Cancelled => {
                st.cancel_source(source.id());
                source.destroy();
            }
            _ => {}
        }
    }
}
