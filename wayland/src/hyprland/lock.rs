// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Screen-lock detection for Hyprland without bypassing any OS lock screen or authentication prompt.
//! Checks systemd-logind's `LockedHint` first, then falls back to `ScreenSaver.GetActive`.
use ashpd::zbus;

/// Returns `true` when the current desktop session appears to be locked.
pub async fn is_locked(session_bus: Option<&zbus::Connection>, system_bus: Option<&zbus::Connection>) -> bool {
    if let Some(conn) = system_bus
        && logind_locked(conn).await
    {
        return true;
    }
    if let Some(conn) = session_bus {
        return crate::portal::locked(conn).await;
    }
    false
}

async fn logind_locked(conn: &zbus::Connection) -> bool {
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
        Ok(reply) => match reply.body().deserialize::<zbus::zvariant::OwnedObjectPath>() {
            Ok(p) => p.to_string(),
            Err(_) => "/org/freedesktop/login1/session/auto".to_string(),
        },
        Err(_) => "/org/freedesktop/login1/session/auto".to_string(),
    };
    let reply = conn
        .call_method(
            Some("org.freedesktop.login1"),
            session_path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.Session", "LockedHint"),
        )
        .await;
    let Ok(msg) = reply else {
        return false;
    };
    msg.body()
        .deserialize::<zbus::zvariant::OwnedValue>()
        .ok()
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}
