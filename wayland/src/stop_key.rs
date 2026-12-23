// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The stop key, taken from the desktop with the GlobalShortcuts portal (GNOME 48 and later, KDE Plasma 6, Hyprland):
//! asked for as gasho-senju starts, and again when the portals that had it were started again.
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

/// Why the desktop gave no stop key.
enum NotGiven {
    /// The person said no to the desktop's question.
    Denied,
    Failed(String),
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
/// who said no is not asked again.
pub async fn keep(portals: &Portals, trigger: &str, mut given: impl FnMut(Result<String, String>), pressed: impl Fn()) {
    let mut now = portals.watch();
    let mut short = 0;
    loop {
        let began = Instant::now();
        let at = now.borrow_and_update().clone();
        let mut held = None;
        // A portal that is started again while it is asked never answers.
        let got = tokio::select! {
            got = ask(&at.conn, trigger, &mut held) => Some(got),
            () = portals.started_again(&at) => None,
        };
        match got {
            Some(Ok(keys)) => {
                given(Ok(keys));
                if let Some((shortcuts, activated)) = &mut held {
                    shortcuts.hear(activated, portals, &mut now, &at, &pressed).await;
                }
            }
            Some(Err(NotGiven::Denied)) => {
                given(Err("the person did not let gasho-senju take the keys".into()));
                return;
            }
            Some(Err(NotGiven::Failed(e))) => {
                given(Err(e));
                if now.changed().await.is_err() {
                    return;
                }
            }
            None => {}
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
            Err(ashpd::Error::Response(ResponseError::Cancelled)) => return Err(NotGiven::Denied),
            Err(e) => {
                // GNOME's portal 48.0 answers a binding that went well as if it had not (its 27511907 mends that): what
                // the session has bound tells.
                let bound = match e {
                    ashpd::Error::Response(ResponseError::Other) => self.bound().await.filter(|k| !k.is_empty()),
                    _ => None,
                };
                if bound.is_none() {
                    return Err(NotGiven::Failed(format!("GlobalShortcuts' BindShortcuts: {e}")));
                }
                bound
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

    /// Hears the stop key, until a portal was started again and the desktop no longer has it for this session.
    async fn hear(
        &self,
        activated: &mut Pressed,
        portals: &Portals,
        now: &mut watch::Receiver<Now>,
        at: &Now,
        pressed: &impl Fn(),
    ) {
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
                        return;
                    }
                    let kept = tokio::select! {
                        biased;
                        () = portals.started_again(at) => false,
                        bound = self.bound() => bound.is_some(),
                    };
                    if !kept {
                        return;
                    }
                }
            }
        }
    }
}
