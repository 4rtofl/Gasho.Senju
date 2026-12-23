// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The stop key, taken from the desktop with the GlobalShortcuts portal (GNOME 48 and later, KDE Plasma 6, Hyprland):
//! asked for as gasho-senju starts, and again when the portals that had it were started again. A portal that went down
//! is started for it (`Portals`).
use std::time::{Duration, Instant};

use ashpd::desktop::global_shortcuts::{
    Activated, BindShortcutsOptions, GlobalShortcuts, ListShortcutsOptions, NewShortcut,
};
use ashpd::desktop::{ResponseError, Session};
use ashpd::zbus::Connection;
use futures_util::stream::{BoxStream, StreamExt};
use tokio::sync::watch;

use crate::STOP_DESCRIPTION;
use crate::bus::{Now, Portals, path_of};

/// The id of the stop key's shortcut.
pub const SHORTCUT: &str = "stop";
/// How long after an answer the bus may tell that a portal had gone down before it: it tells so on another connection.
const TOLD_WITHIN: Duration = Duration::from_millis(500);

/// Why the desktop gave no stop key.
enum NotGiven {
    /// The answer to the question: the person said no.
    Denied(String),
    /// The answer to the question: something else, which GNOME's portal says too when the person closes its dialog.
    Other(String),
    Failed(String),
    /// The portal was started again, and does not answer what it was asked before.
    PortalAgain,
}

/// A session of the GlobalShortcuts portal, for the stop key.
struct Shortcuts {
    portal: GlobalShortcuts,
    session: Session<GlobalShortcuts>,
}

/// The shortcuts pressed, as the portal tells them.
type Pressed = BoxStream<'static, Activated>;

/// Asks the desktop for the stop key and hears it, for as long as gasho-senju runs. `trigger`: the keys, as the
/// shortcuts specification writes them ("CTRL+ALT+SHIFT+s"). `given`: told each answer, what the desktop says the keys
/// are or why there are none. `pressed`: called each time they are pressed.
///
/// The desktop is asked once, and again only when a portal was started again and the stop key is gone with it. A person
/// who said no is not asked again. What answers no while a portal goes down is not the person.
pub async fn keep(portals: &Portals, trigger: &str, mut given: impl FnMut(Result<String, String>), pressed: impl Fn()) {
    let mut now = portals.watch();
    let (mut short, mut had) = (0, false);
    loop {
        let began = Instant::now();
        let at = now.borrow_and_update().clone();
        let mut held = None;
        // A portal that goes down while it is asked never answers.
        let got = tokio::select! {
            got = ask(&at.conn, trigger, &mut held) => got,
            gone = portals.gone(&at) => Err(gone.map_or(NotGiven::PortalAgain, NotGiven::Failed)),
        };
        // Why there is no stop key until a portal is started again. None: it is asked for again now.
        let why = match got {
            Ok(keys) => {
                had = true;
                given(Ok(keys));
                match &mut held {
                    Some((shortcuts, activated)) => shortcuts.hear(activated, portals, &mut now, &at, &pressed).await,
                    None => None,
                }
            }
            Err(NotGiven::PortalAgain) => None,
            Err(NotGiven::Failed(e)) => Some(e),
            // The person had said yes.
            Err(NotGiven::Other(e)) if had => Some(e),
            Err(NotGiven::Denied(e) | NotGiven::Other(e)) => {
                tokio::time::sleep(TOLD_WITHIN).await;
                let undisturbed = now.borrow().undisturbed_since(&at);
                if undisturbed {
                    given(Err(format!("the person did not let gasho-senju take the keys: {e}")));
                    return;
                }
                Some(format!("a portal went down as it was asked: {e}"))
            }
        };
        if let Some(why) = why {
            given(Err(why));
            loop {
                if now.changed().await.is_err() {
                    return;
                }
                let there = now.borrow().down.is_none();
                if there {
                    break;
                }
            }
        }
        // The session from before, if any of the portals still has it, would hold the keys.
        if let Some((shortcuts, _)) = held {
            let same_portal = now.borrow().portal == at.portal;
            if same_portal {
                let _ = shortcuts.session.close().await;
            } else {
                portals.close(&path_of(&shortcuts.session)).await;
            }
        }
        // A portal that goes down each time it is asked is not asked one time after another.
        short = if began.elapsed() < Duration::from_secs(10) {
            short + 1
        } else {
            0
        };
        if short > 3 {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
}

/// Asks for the stop key: what the desktop says its keys are, those asked for or those the person chose. The session is
/// in `held` from when it is there.
async fn ask(conn: &Connection, trigger: &str, held: &mut Option<(Shortcuts, Pressed)>) -> Result<String, NotGiven> {
    let opened = Shortcuts::open(conn).await.map_err(NotGiven::Failed)?;
    held.insert(opened).0.ask(trigger).await
}

impl Shortcuts {
    async fn open(conn: &Connection) -> Result<(Shortcuts, Pressed), String> {
        let portal = GlobalShortcuts::with_connection(conn.clone())
            .await
            .map_err(|e| format!("this desktop has no GlobalShortcuts portal ({e})"))?;
        let activated = portal
            .receive_activated()
            .await
            .map_err(|e| format!("GlobalShortcuts' Activated: {e}"))?
            .boxed();
        let session = portal
            .create_session(Default::default())
            .await
            .map_err(|e| format!("GlobalShortcuts' CreateSession: {e}"))?;
        Ok((Shortcuts { portal, session }, activated))
    }

    /// The desktop may ask the person (GNOME's dialog), who may choose other keys. A shortcut the desktop keeps from
    /// before (KDE keeps it) is taken as it is, without binding it again: KDE shows its shortcut settings at every
    /// binding.
    async fn ask(&self, trigger: &str) -> Result<String, NotGiven> {
        if let Some(keys) = self.bound().await.filter(|k| !k.is_empty()) {
            return Ok(keys);
        }
        let shortcut = NewShortcut::new(SHORTCUT, STOP_DESCRIPTION).preferred_trigger(trigger);
        let answer = self
            .portal
            .bind_shortcuts(&self.session, &[shortcut], None, BindShortcutsOptions::default())
            .await
            .and_then(|r| r.response());
        let keys = match answer {
            Ok(b) => b
                .shortcuts()
                .iter()
                .find(|s| s.id() == SHORTCUT)
                .map(|s| s.trigger_description().to_string()),
            Err(e) => {
                let said = format!("GlobalShortcuts' BindShortcuts: {e}");
                match e {
                    ashpd::Error::Response(ResponseError::Cancelled) => return Err(NotGiven::Denied(said)),
                    // GNOME's portal 48.0 answers a binding that went well as if it had not (its 27511907 mends that):
                    // what the session has bound tells.
                    ashpd::Error::Response(ResponseError::Other) => {
                        let bound = self.bound().await.filter(|k| !k.is_empty());
                        Some(bound.ok_or(NotGiven::Other(said))?)
                    }
                    _ => return Err(NotGiven::Failed(said)),
                }
            }
        };
        keys.ok_or_else(|| NotGiven::Failed("the desktop bound no stop key".into()))
    }

    /// The stop key the session has bound, as the desktop says it is (Hyprland says nothing of its keys): one it kept
    /// from before (KDE keeps it), or one bound in this session. None too when the desktop does not know the session.
    async fn bound(&self) -> Option<String> {
        self.portal
            .list_shortcuts(&self.session, ListShortcutsOptions::default())
            .await
            .and_then(|r| r.response())
            .ok()?
            .shortcuts()
            .iter()
            .find(|s| s.id() == SHORTCUT)
            .map(|s| s.trigger_description().to_string())
    }

    /// Hears the stop key, until a portal was started again and the desktop no longer has it for this session (None), or
    /// the portal went down and could not be started (why).
    async fn hear(
        &self,
        activated: &mut Pressed,
        portals: &Portals,
        now: &mut watch::Receiver<Now>,
        at: &Now,
        pressed: &impl Fn(),
    ) -> Option<String> {
        loop {
            tokio::select! {
                Some(a) = activated.next() => {
                    // gasho-senju has one session of the portal: its shortcut is the stop key.
                    if a.shortcut_id() == SHORTCUT {
                        pressed();
                    }
                }
                told = now.changed() => {
                    if told.is_err() {
                        return None;
                    }
                    tokio::select! {
                        biased;
                        gone = portals.gone(at) => return gone,
                        // None: the desktop does not have it any more.
                        bound = self.bound() => bound?,
                    };
                }
            }
        }
    }
}
