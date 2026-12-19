// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Clipboard for Hyprland using `ext_data_control_manager_v1` (preferred) or `zwlr_data_control_manager_v1`.
//! Unlike `wl_data_device`, data-control protocols do not require creating a window or stealing keyboard focus.
//!
//! When pasting text that cannot be typed directly (such as Japanese), the previous clipboard contents are saved
//! across all advertised MIME types (up to `KEEP_AT_MOST`), replaced with the UTF-8 text, and restored after the
//! target application reads the selection (or after `READ_WAIT`).
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::backend::ObjectId;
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

const TEXT_TYPES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "TEXT",
    "STRING",
];
const KEEP_AT_MOST: usize = 32 * 1024 * 1024;
const READ_WAIT: Duration = Duration::from_millis(500);

type Content = Vec<(String, Vec<u8>)>;

enum Job {
    Put(String, mpsc::Sender<Result<(), String>>),
    PutBack(mpsc::Sender<Result<(), String>>),
}

pub struct Clipboard {
    jobs: mpsc::Sender<Job>,
    wake: OwnedFd,
}

impl Clipboard {
    pub fn open() -> Result<Clipboard, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("cannot connect to the Wayland display: {e}"))?;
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
        self.ask(|tx| Job::Put(text.to_string(), tx))
    }

    pub fn put_back(&self) -> Result<(), String> {
        self.ask(Job::PutBack)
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

    fn destroy(&self) {
        match self {
            Source::Ext(s) => s.destroy(),
            Source::Wlr(s) => s.destroy(),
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
}

#[derive(Default)]
struct State {
    offers: HashMap<ObjectId, Vec<String>>,
    selection: Option<Offer>,
    sources: HashMap<ObjectId, Content>,
    owner: Option<ObjectId>,
    pasting: Option<ObjectId>,
    pasted: u64,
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

    fn send_data(&mut self, source_id: ObjectId, mime_type: String, fd: OwnedFd) {
        if self.pasting.as_ref() == Some(&source_id) {
            self.pasted += 1;
        }
        let bytes = self
            .sources
            .get(&source_id)
            .and_then(|c| c.iter().find(|(t, _)| *t == mime_type))
            .map(|(_, b)| b.clone())
            .unwrap_or_default();
        std::thread::spawn(move || {
            let mut f = std::fs::File::from(fd);
            let _ = f.write_all(&bytes);
        });
    }

    fn cancel_source(&mut self, source_id: ObjectId) {
        if self.owner.as_ref() == Some(&source_id) {
            self.owner = None;
        }
        self.sources.remove(&source_id);
    }
}

struct Client {
    conn: Connection,
    queue: EventQueue<State>,
    manager: Manager,
    device: Device,
    state: State,
    saved: Option<Content>,
    pasted_before: u64,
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
            device,
            state,
            saved: None,
            pasted_before: 0,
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
            let wake_ready = pfds[0].revents().contains(PollFlags::IN);
            let conn_ready = pfds
                .get(1)
                .is_some_and(|p| p.revents().intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR));
            drop(pfds);
            if wake_ready {
                let mut buf = [0u8; 64];
                let _ = rustix::io::read(&wake, &mut buf);
                drop(guard);
                loop {
                    match rx.try_recv() {
                        Ok(Job::Put(text, reply)) => {
                            let _ = reply.send(self.put(&text));
                        }
                        Ok(Job::PutBack(reply)) => {
                            let _ = reply.send(self.put_back());
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => return,
                    }
                }
            } else if conn_ready
                && let Some(g) = guard
                && g.read().is_err()
            {
                return;
            }
        }
    }

    fn read_offer(&mut self, offer: &Offer, mime: &str, left: usize) -> Option<Vec<u8>> {
        let (rx, tx) = rustix::pipe::pipe().ok()?;
        offer.receive(mime.to_string(), tx.as_fd());
        drop(tx);
        let _ = self.conn.flush();
        let mut out = Vec::new();
        let deadline = Instant::now() + READ_WAIT;
        let mut file = std::fs::File::from(rx);
        let mut buf = [0u8; 8192];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let ts = Timespec {
                tv_sec: remaining.as_secs() as i64,
                tv_nsec: remaining.subsec_nanos() as i64,
            };
            let fd = file.as_fd();
            let mut pfd = [PollFd::new(&fd, PollFlags::IN)];
            match poll(&mut pfd, Some(&ts)) {
                Ok(0) => break,
                Ok(_) => match file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out.len() + n > left {
                            return None;
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => return None,
                },
                Err(e) if e == rustix::io::Errno::INTR => {}
                Err(_) => return None,
            }
        }
        Some(out)
    }

    fn save_current(&mut self) -> Content {
        if let Some(id) = self.state.owner.clone()
            && let Some(content) = self.state.sources.get(&id)
        {
            return content.clone();
        }
        let Some(offer) = self.state.selection.take() else {
            return Vec::new();
        };
        let mimes = self.state.offers.remove(&offer.id()).unwrap_or_default();
        let mut saved = Vec::new();
        let mut total = 0usize;
        for mime in mimes {
            if mime == "TARGETS" || mime == "MULTIPLE" || mime == "TIMESTAMP" || mime == "SAVE_TARGETS" {
                continue;
            }
            if let Some(bytes) = self.read_offer(&offer, &mime, KEEP_AT_MOST.saturating_sub(total)) {
                total += bytes.len();
                saved.push((mime, bytes));
            }
        }
        offer.destroy();
        saved
    }

    fn set_source(&mut self, content: Content) -> ObjectId {
        let qh = self.queue.handle();
        let source = match &self.manager {
            Manager::Ext(m) => Source::Ext(m.create_data_source(&qh, ())),
            Manager::Wlr(m) => Source::Wlr(m.create_data_source(&qh, ())),
        };
        for (mime, _) in &content {
            source.offer(mime.clone());
        }
        let id = source.id();
        self.state.sources.insert(id.clone(), content);
        self.state.owner = Some(id.clone());
        self.device.set_selection(Some(&source));
        let _ = self.conn.flush();
        let _ = self.queue.roundtrip(&mut self.state);
        id
    }

    fn put(&mut self, text: &str) -> Result<(), String> {
        let _ = self.queue.roundtrip(&mut self.state);
        self.saved = Some(self.save_current());
        let content: Content = TEXT_TYPES
            .iter()
            .map(|t| ((*t).to_string(), text.as_bytes().to_vec()))
            .collect();
        self.pasted_before = self.state.pasted;
        let id = self.set_source(content);
        self.state.pasting = Some(id);
        Ok(())
    }

    fn put_back(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + READ_WAIT;
        while self.state.pasted == self.pasted_before && Instant::now() < deadline {
            let _ = self.queue.dispatch_pending(&mut self.state);
            let _ = self.conn.flush();
            if self.state.pasted != self.pasted_before {
                break;
            }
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
        self.state.pasting = None;
        let saved = self.saved.take().unwrap_or_default();
        if saved.is_empty() {
            self.device.set_selection(None);
            self.state.owner = None;
            let _ = self.conn.flush();
            let _ = self.queue.roundtrip(&mut self.state);
        } else {
            let _ = self.set_source(saved);
        }
        Ok(())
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
