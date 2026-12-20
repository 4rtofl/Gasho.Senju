// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Screen-lock detection for Hyprland without bypassing any OS lock screen or authentication prompt.
//! Checks systemd-logind's `LockedHint` and `ScreenSaver.GetActive` with bounded timeouts.
//! If neither source can be read reliably, returns `Status::Unknown` so commands fail closed (`needsHuman`).
use std::time::Duration;

use ashpd::zbus;

const QUERY_TIMEOUT: Duration = Duration::from_secs(2);

/// Current session lock state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Unlocked,
    Locked,
    Unknown(String),
}

/// Queries the current desktop session lock state with a bounded timeout.
pub async fn status(session_bus: Option<&zbus::Connection>, system_bus: Option<&zbus::Connection>) -> Status {
    let check = async {
        let mut saw_unlocked = false;
        let mut errors = Vec::new();
        if let Some(conn) = system_bus {
            match logind_locked(conn).await {
                Ok(true) => return Status::Locked,
                Ok(false) => saw_unlocked = true,
                Err(e) => errors.push(e),
            }
        } else {
            errors.push("system D-Bus unavailable".into());
        }
        if let Some(conn) = session_bus {
            match screensaver_locked(conn).await {
                Ok(true) => return Status::Locked,
                Ok(false) => saw_unlocked = true,
                Err(e) => errors.push(e),
            }
        } else {
            errors.push("session D-Bus unavailable".into());
        }
        if saw_unlocked {
            Status::Unlocked
        } else {
            Status::Unknown(errors.join("; "))
        }
    };
    tokio::time::timeout(QUERY_TIMEOUT, check)
        .await
        .unwrap_or_else(|_| Status::Unknown("lock-state check timed out".into()))
}

async fn logind_locked(conn: &zbus::Connection) -> Result<bool, String> {
    let session_path = match conn
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "GetSessionByPID",
            &(std::process::id(),),
        )
        .await
    {
        Ok(reply) => match reply.body().deserialize::<zbus::OwnedObjectPath>() {
            Ok(p) => p.to_string(),
            Err(_) => "/org/freedesktop/login1/session/auto".to_string(),
        },
        Err(_) => "/org/freedesktop/login1/session/auto".to_string(),
    };
    let proxy = zbus::Proxy::new(
        conn,
        "org.freedesktop.login1",
        session_path.as_str(),
        "org.freedesktop.login1.Session",
    )
    .await
    .map_err(|e| format!("logind proxy failed ({e})"))?;
    proxy
        .get_property::<bool>("LockedHint")
        .await
        .map_err(|e| format!("logind LockedHint unavailable ({e})"))
}

async fn screensaver_locked(conn: &zbus::Connection) -> Result<bool, String> {
    let mut last_err = "no ScreenSaver D-Bus service".to_string();
    for (name, path) in [
        ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
        ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver"),
    ] {
        match conn.call_method(Some(name), path, Some(name), "GetActive", &()).await {
            Ok(m) => {
                if let Ok(active) = m.body().deserialize::<bool>() {
                    return Ok(active);
                }
            }
            Err(e) => {
                last_err = format!("{name}: {e}");
            }
        }
    }
    Err(last_err)
}
