// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The session bus, with the portals on it as they are started again (4rtofl/Gasho.Epic#1646): xdg-desktop-portal, and
//! the parts behind it that do the work (xdg-desktop-portal-gnome, -kde, -hyprland). An update or a crash of either
//! leaves the other running with sessions that no longer work, and none of them says so: only the bus tells that a name
//! on it has a new owner.
use std::collections::HashSet;
use std::future::{pending, ready};
use std::time::Duration;

use ashpd::desktop::{Session, SessionPortal};
use ashpd::zbus::message::{Message, Type};
use ashpd::zbus::wire::serialized::Context;
use ashpd::zbus::wire::{LE, OwnedObjectPath, to_bytes};
use ashpd::zbus::{self, Connection, MatchRule, MessageStream, connection};
use futures_util::stream::{self, BoxStream, StreamExt};
use tokio::sync::watch;

use crate::portal;

const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
/// What the names of the parts behind the portal begin with.
const PARTS: &str = "org.freedesktop.impl.portal.desktop";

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
        let mut started = started(&bus).await.map_err(no_bus)?;
        // What comes for the first time was not started again. Listed once the changes are told, so that none is missed.
        let mut known: HashSet<String> = names(&bus).await.into_iter().collect();
        let conn = to_call_on(address, app_id).await.map_err(no_bus)?;
        let (tell, now) = watch::channel(Now {
            conn,
            portal: 0,
            parts: 0,
        });
        let (address, app_id) = (address.map(str::to_string), app_id.to_string());
        tokio::spawn(async move {
            while let Some(name) = started.next().await {
                if known.insert(name.clone()) {
                    continue;
                }
                eprintln!("gasho-senju: {name} was started again");
                if name != PORTAL {
                    tell.send_modify(|now| now.parts += 1);
                    continue;
                }
                let conn = to_call_on(address.as_deref(), &app_id).await;
                tell.send_modify(|now| {
                    match conn {
                        Ok(conn) => now.conn = conn,
                        Err(e) => eprintln!("gasho-senju: {}", no_bus(e)),
                    }
                    now.portal += 1;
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

/// The names of the portal and of the parts behind it, each as it gets an owner. Only theirs: a stream that is not read
/// as fast as it is told holds up the whole connection.
async fn started(bus: &Connection) -> zbus::Result<BoxStream<'static, String>> {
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
    Ok(stream::select(portal, parts).filter_map(|m| ready(owned(m))).boxed())
}

/// The name that has a new owner.
fn owned(change: zbus::Result<Message>) -> Option<String> {
    let (name, _, owner): (String, String, String) = change.ok()?.body().deserialize().ok()?;
    (!owner.is_empty()).then_some(name)
}

/// Where a session is on the bus.
pub fn path_of<T: SessionPortal>(session: &Session<T>) -> String {
    let bytes = to_bytes(Context::new(LE, 0), session).expect("a session is written as its path");
    let (path, _): (OwnedObjectPath, usize) = bytes.deserialize().expect("a session's path");
    path.to_string()
}
