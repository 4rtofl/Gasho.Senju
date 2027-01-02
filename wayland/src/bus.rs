// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The session bus, with the portals on it as they are started again (4rtofl/Gasho.Epic#1646): xdg-desktop-portal, and
//! the parts behind it that do the work (xdg-desktop-portal-gnome, -kde, -hyprland). An update or a crash of either
//! leaves the other running with sessions that no longer work, and none of them says so: only the bus tells that a name
//! on it has a new owner, or none. After a crash, the portal is started only when it is called: that is done here
//! (4rtofl/Gasho.Epic#1658).
use std::collections::HashSet;
use std::future::{pending, ready};
use std::time::Duration;

use ashpd::desktop::{Session, SessionPortal};
use ashpd::zbus::message::{Message, Type};
use ashpd::zbus::wire::serialized::Context;
use ashpd::zbus::wire::{LE, OwnedObjectPath, to_bytes};
use ashpd::zbus::{self, Connection, MatchRule, MessageStream, connection};
use futures_util::future::{BoxFuture, FutureExt};
use futures_util::stream::{self, BoxStream, StreamExt};
use tokio::sync::watch;

use crate::portal;

const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
/// What the names of the parts behind the portal begin with.
const PARTS: &str = "org.freedesktop.impl.portal.desktop";
/// How long a portal that went down has to come back by itself, as in an update.
const COMES_BACK: Duration = Duration::from_secs(1);
/// How long it then has to start. The bus itself waits for 2 minutes.
const STARTS_WITHIN: Duration = Duration::from_secs(10);

/// The portals as they are now.
#[derive(Clone)]
pub struct Now {
    /// What the portal is called on. A portal that was started again gets a new one: it takes the app ID only as the
    /// first call on a connection, and a call under way on the one from before may come first.
    pub conn: Connection,
    /// How many times the portal has been started again. Its sessions from before are gone.
    pub portal: u64,
    /// How many times a part behind it has been. The sessions that part had are gone, and the portal still has them.
    pub parts: u64,
    /// How many times either went down. A watch is not told of it: what is to be done is done once it is there again.
    pub falls: u64,
    /// Why the portal, which went down, could not be started. None once it is there again.
    pub down: Option<String>,
}

impl Now {
    /// Whether the portal and the parts behind it have all been there, the same, since `before`.
    pub fn undisturbed_since(&self, before: &Now) -> bool {
        (self.portal, self.parts, self.falls) == (before.portal, before.parts, before.falls)
    }
}

/// The portals on the session bus.
#[derive(Clone)]
pub struct Portals {
    bus: Connection,
    now: watch::Receiver<Now>,
}

impl Portals {
    /// `address`: the bus, when it is not the session's (the tests' own).
    pub async fn open(address: Option<&str>, app_id: &str) -> Result<Portals, String> {
        let no_bus = |e: zbus::Error| format!("cannot use the session D-Bus: {e}");
        let bus = connect(address).await.map_err(no_bus)?;
        let mut changes = changes(&bus).await.map_err(no_bus)?;
        // What comes for the first time was not started again. Listed once the changes are told, so that none is missed.
        let mut known: HashSet<String> = names(&bus).await.into_iter().collect();
        let conn = to_call_on(address, app_id).await.map_err(no_bus)?;
        let (tell, now) = watch::channel(Now {
            conn,
            portal: 0,
            parts: 0,
            falls: 0,
            down: None,
        });
        let (address, app_id) = (address.map(str::to_string), app_id.to_string());
        let starter = bus.clone();
        tokio::spawn(async move {
            // The start of a portal that went down, for as long as it is not there: why it failed.
            let mut not_started: BoxFuture<'static, String> = pending().boxed();
            loop {
                let change = tokio::select! {
                    change = changes.next() => change,
                    why = &mut not_started => {
                        not_started = pending().boxed();
                        tell.send_modify(|now| now.down = Some(why));
                        continue;
                    }
                };
                let Some(Change { name, lost, there }) = change else {
                    return;
                };
                if lost {
                    tell.send_if_modified(|now| {
                        now.falls += 1;
                        false
                    });
                }
                if name == PORTAL {
                    not_started = if there {
                        pending().boxed()
                    } else {
                        start_portal(starter.clone()).boxed()
                    };
                }
                if !there || known.insert(name.clone()) {
                    continue;
                }
                gasho_senju_core::log_info!("{name} was started again");
                if name != PORTAL {
                    tell.send_modify(|now| now.parts += 1);
                    continue;
                }
                let conn = to_call_on(address.as_deref(), &app_id).await;
                tell.send_modify(|now| {
                    match conn {
                        Ok(conn) => now.conn = conn,
                        Err(e) => gasho_senju_core::log_warn!("{}", no_bus(e)),
                    }
                    now.portal += 1;
                    now.down = None;
                });
            }
        });
        Ok(Portals { bus, now })
    }

    /// A connection to the bus for what is not the portals'.
    pub fn bus(&self) -> &Connection {
        &self.bus
    }

    pub fn now(&self) -> Now {
        self.now.borrow().clone()
    }

    /// Told when either is started again.
    pub fn watch(&self) -> watch::Receiver<Now> {
        self.now.clone()
    }

    /// Until the portal has been started again after `since`. Never, when no bus is left to tell it.
    pub async fn started_again(&self, since: &Now) {
        let mut now = self.now.clone();
        let no_bus = now.wait_for(|now| now.portal != since.portal).await.is_err();
        if no_bus {
            pending::<()>().await;
        }
    }

    /// Until the portal is not there any more as it was at `since`: None once it has been started again, or why it could
    /// not be. Never, when no bus is left to tell it.
    pub async fn gone(&self, since: &Now) -> Option<String> {
        let mut now = self.now.clone();
        let gone = now
            .wait_for(|now| now.portal != since.portal || now.down.is_some())
            .await
            .map(|now| now.down.clone());
        match gone {
            Ok(why) => why,
            Err(_) => pending().await,
        }
    }

    /// Closes a session (`path_of`) from before the portal was started again. The portal closes it at the part behind
    /// it otherwise, and does not know it any more, while the part goes on with it: GNOME's keeps its keys, which the
    /// next session then does not get, and its use of the screen.
    pub async fn close(&self, session: &str) {
        let names = names(&self.bus).await;
        for name in names.iter().filter(|n| n.starts_with(PARTS)) {
            let closed = self.bus.call_method(
                Some(name.as_str()),
                session,
                Some("org.freedesktop.impl.portal.Session"),
                "Close",
                &(),
            );
            // Only the part that has the session knows it: the others' errors say so.
            let _ = tokio::time::timeout(Duration::from_secs(2), closed).await;
        }
    }
}

async fn connect(address: Option<&str>) -> zbus::Result<Connection> {
    match address {
        Some(address) => connection::Builder::address(address).build().await,
        None => Connection::session().await,
    }
}

/// A new connection to call the portal on, which knows gasho-senju by its app ID there.
async fn to_call_on(address: Option<&str>, app_id: &str) -> zbus::Result<Connection> {
    let conn = connect(address).await?;
    portal::register(&conn, app_id).await;
    Ok(conn)
}

/// The names on the bus.
async fn names(bus: &Connection) -> Vec<String> {
    match bus.call_method(Some(BUS), BUS_PATH, Some(BUS), "ListNames", &()).await {
        Ok(m) => m.body().deserialize().unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// Has the bus start the portal, which went down, unless it comes back by itself. Nothing else may: on Hyprland,
/// gasho-senju does not call it while it has the stop key. Returns only when it was not started: why.
async fn start_portal(bus: Connection) -> String {
    tokio::time::sleep(COMES_BACK).await;
    gasho_senju_core::log_info!("{PORTAL} went down: starting it");
    let started = tokio::time::timeout(
        STARTS_WITHIN,
        bus.call_method(Some(BUS), BUS_PATH, Some(BUS), "StartServiceByName", &(PORTAL, 0u32)),
    )
    .await;
    match started {
        Ok(Ok(_)) => pending().await,
        Ok(Err(e)) => format!("{PORTAL} went down and cannot be started: {e}"),
        Err(_) => format!(
            "{PORTAL} went down and did not start within {} s",
            STARTS_WITHIN.as_secs()
        ),
    }
}

/// A name on the bus that has another owner, or none any more.
struct Change {
    name: String,
    /// The owner it had is gone.
    lost: bool,
    /// It has an owner now.
    there: bool,
}

/// The changes of the names of the portal and of the parts behind it. Only theirs: a stream that is not read as fast as
/// it is told holds up the whole connection.
async fn changes(bus: &Connection) -> zbus::Result<BoxStream<'static, Change>> {
    let changes = || {
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(BUS)
            .path(BUS_PATH)
            .interface(BUS)
            .member("NameOwnerChanged")
    };
    let portal = MessageStream::for_match_rule(changes().add_arg(PORTAL).build()?, bus, None).await?;
    let parts = MessageStream::for_match_rule(changes().arg0ns(PARTS).build()?, bus, None).await?;
    Ok(stream::select(portal, parts).filter_map(|m| ready(changed(m))).boxed())
}

fn changed(change: zbus::Result<Message>) -> Option<Change> {
    let (name, before, now): (String, String, String) = change.ok()?.body().deserialize().ok()?;
    Some(Change {
        name,
        lost: !before.is_empty(),
        there: !now.is_empty(),
    })
}

/// Where a session is on the bus.
pub fn path_of<T: SessionPortal>(session: &Session<T>) -> String {
    let bytes = to_bytes(Context::new(LE, 0), session).expect("a session is written as its path");
    let (path, _): (OwnedObjectPath, usize) = bytes.deserialize().expect("a session's path");
    path.to_string()
}
