// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Whether the desktop's outputs changed: where they are, how large and how scaled, as the compositor tells every
//! client (wl_output, xdg_output). The portals tell none of it. GNOME ends the stream of a screen that changed, but
//! kwin's goes on as it was when only the scale or the place of its output changes, and KDE's portal keeps moving the
//! pointer in the coordinates the session started with.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, Transform, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::{self, ZxdgOutputManagerV1};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};

/// An output as the compositor told it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Output {
    position: Option<(i32, i32)>,
    transform: Option<WEnum<Transform>>,
    pixels: Option<(i32, i32)>,
    scale: Option<i32>,
    logical_position: Option<(i32, i32)>,
    logical_size: Option<(i32, i32)>,
}

struct Bound {
    wl: WlOutput,
    xdg: Option<ZxdgOutputV1>,
}

impl Drop for Bound {
    fn drop(&mut self) {
        if let Some(xdg) = &self.xdg {
            xdg.destroy();
        }
        if self.wl.version() >= 3 {
            self.wl.release();
        }
    }
}

struct Watch {
    registry: WlRegistry,
    manager: Option<ZxdgOutputManagerV1>,
    bound: BTreeMap<u32, Bound>,
    outputs: BTreeMap<u32, Output>,
}

impl Watch {
    fn bind(&mut self, name: u32, version: u32, qh: &QueueHandle<Watch>) {
        let wl: WlOutput = self.registry.bind(name, version.min(4), qh, name);
        let xdg = self.manager.as_ref().map(|m| m.get_xdg_output(&wl, qh, name));
        self.bound.insert(name, Bound { wl, xdg });
        self.outputs.insert(name, Output::default());
    }
}

/// How long the compositor is waited for as a watch begins.
const ANSWER: Duration = Duration::from_secs(5);

type Connect = dyn Fn() -> Result<Connection, String> + Send + Sync;

/// The changes of the desktop's outputs, watched for on a connection to the compositor of its own. The connection goes
/// with the compositor (kwin started again, 4rtofl/Gasho.Epic#1646), and `watch` makes another.
pub struct Outputs {
    connect: Arc<Connect>,
    /// The changes of the watch under way. It is closed when that watch is over.
    changes: Option<UnboundedReceiver<()>>,
    /// The outputs as they were when that watch began have not come yet.
    beginning: Option<oneshot::Receiver<Result<(), String>>>,
}

impl Outputs {
    /// `connect`: makes a connection to the compositor.
    pub fn new(connect: impl Fn() -> Result<Connection, String> + Send + Sync + 'static) -> Outputs {
        Outputs {
            connect: Arc::new(connect),
            changes: None,
            beginning: None,
        }
    }

    /// Watches the outputs from as they are now on: the changes until now are let go of, and a watch that is over
    /// begins anew.
    pub async fn watch(&mut self) -> Result<(), String> {
        let over = |changes: &mut UnboundedReceiver<()>| loop {
            match changes.try_recv() {
                Ok(()) => {}
                Err(e) => return e == TryRecvError::Disconnected,
            }
        };
        if self.changes.as_mut().is_none_or(over) {
            let (told, changes) = unbounded_channel();
            let (began, beginning) = oneshot::channel();
            let connect = self.connect.clone();
            // In a thread from the connection on: a compositor that is just coming back takes it, and answers later.
            std::thread::Builder::new()
                .name("wayland-outputs".into())
                .spawn(move || tell_changes(connect.as_ref(), began, &told))
                .map_err(|e| e.to_string())?;
            self.changes = Some(changes);
            self.beginning = Some(beginning);
        }
        let Some(beginning) = &mut self.beginning else {
            return Ok(());
        };
        let Ok(began) = tokio::time::timeout(ANSWER, beginning).await else {
            return Err("the compositor does not answer".into());
        };
        self.beginning = None;
        let began = began.unwrap_or_else(|_| Err("the watch ended".into()));
        if began.is_err() {
            self.changes = None;
        }
        began
    }

    /// Until the outputs change, or the compositor goes and they go with it. Never, while nothing is watched. One
    /// change may be told more than once, as the compositor tells it in pieces.
    pub async fn changed(&mut self) {
        let Some(changes) = &mut self.changes else {
            return std::future::pending().await;
        };
        if changes.recv().await.is_none() {
            self.changes = None;
        }
    }
}

/// Tells `changed` whenever the outputs change, until the compositor goes. `began`: told once the outputs are there as
/// they are now, or why they are not.
fn tell_changes(connect: &Connect, began: oneshot::Sender<Result<(), String>>, changed: &UnboundedSender<()>) {
    let (mut queue, mut w) = match begin(connect) {
        Ok(watch) => watch,
        Err(e) => {
            let _ = began.send(Err(e));
            return;
        }
    };
    let mut told = w.outputs.clone();
    let _ = began.send(Ok(()));
    while queue.blocking_dispatch(&mut w).is_ok() {
        if w.outputs != told {
            told = w.outputs.clone();
            if changed.send(()).is_err() {
                return;
            }
        }
    }
}

/// Connects to the compositor and has the outputs as they are now.
fn begin(connect: &Connect) -> Result<(EventQueue<Watch>, Watch), String> {
    let conn = connect()?;
    let (globals, mut queue) = registry_queue_init::<Watch>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let mut w = Watch {
        registry: globals.registry().clone(),
        manager: globals.bind(&qh, 1..=3, ()).ok(),
        bound: BTreeMap::new(),
        outputs: BTreeMap::new(),
    };
    let there: Vec<(u32, u32)> = globals.contents().with_list(|list| {
        list.iter()
            .filter(|g| g.interface == WlOutput::interface().name)
            .map(|g| (g.name, g.version))
            .collect()
    });
    for (name, version) in there {
        w.bind(name, version, &qh);
    }
    for _ in 0..2 {
        queue.roundtrip(&mut w).map_err(|e| e.to_string())?;
    }
    Ok((queue, w))
}

impl Dispatch<WlRegistry, GlobalListContents> for Watch {
    fn event(
        w: &mut Watch,
        _: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Watch>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => w.bind(name, version, qh),
            wl_registry::Event::GlobalRemove { name } => {
                w.bound.remove(&name);
                w.outputs.remove(&name);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for Watch {
    fn event(
        _: &mut Watch,
        _: &ZxdgOutputManagerV1,
        _: zxdg_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Watch>,
    ) {
    }
}

impl Dispatch<WlOutput, u32> for Watch {
    fn event(w: &mut Watch, _: &WlOutput, event: wl_output::Event, name: &u32, _: &Connection, _: &QueueHandle<Watch>) {
        let Some(o) = w.outputs.get_mut(name) else { return };
        match event {
            wl_output::Event::Geometry { x, y, transform, .. } => {
                o.position = Some((x, y));
                o.transform = Some(transform);
            }
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => o.pixels = Some((width, height)),
            wl_output::Event::Scale { factor } => o.scale = Some(factor),
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for Watch {
    fn event(
        w: &mut Watch,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Watch>,
    ) {
        let Some(o) = w.outputs.get_mut(name) else { return };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => o.logical_position = Some((x, y)),
            zxdg_output_v1::Event::LogicalSize { width, height } => o.logical_size = Some((width, height)),
            _ => {}
        }
    }
}
