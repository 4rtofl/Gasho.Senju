// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The portals (xdg-desktop-portal, by D-Bus): a RemoteDesktop session with a ScreenCast on it, persisted
//! (persist_mode 2) so that a restore token brings it back without asking the next time. The first time, the desktop
//! asks the person (its dialog): gasho-senju waits for the answer, and says so meanwhile (needsHuman).
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, ListShortcutsOptions, NewShortcut};
use ashpd::desktop::remote_desktop::{
    Axis, DeviceType, KeyState, NotifyKeyboardKeysymOptions, NotifyPointerAxisDiscreteOptions,
    NotifyPointerAxisOptions, NotifyPointerButtonOptions, NotifyPointerMotionAbsoluteOptions, RemoteDesktop,
    SelectDevicesOptions, StartOptions,
};
use ashpd::desktop::screencast::{CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, ResponseError, Session};

/// A stream of the ScreenCast: one screen.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamInfo {
    pub node: u32,
    /// Where it is and how large, in the desktop's logical coordinates (what the pointer is moved in).
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
}

/// The session, once the desktop started it.
pub struct Live {
    pub remote: RemoteDesktop,
    pub session: Arc<Session<RemoteDesktop>>,
    pub streams: Vec<StreamInfo>,
}

/// Why the session did not start.
#[derive(Debug)]
pub enum NotStarted {
    /// The person said no to the desktop's question.
    Denied,
    Failed(String),
}

fn failed(what: &str) -> impl Fn(ashpd::Error) -> NotStarted + '_ {
    move |e| NotStarted::Failed(format!("{what}: {e}"))
}

/// Says who gasho-senju is (its app ID, with its .desktop file) to xdg-desktop-portal 1.19 and later, before any
/// other call: the desktop's question names it, and its consent is kept for it. Older portals take the app ID from
/// the systemd unit gasho-senju runs in, if any.
pub async fn register(app_id: &str) {
    let Ok(id) = ashpd::AppID::try_from(app_id) else {
        return;
    };
    if let Err(e) = ashpd::register_host_app(id).await {
        eprintln!("gasho-senju: the portals do not take the app ID {app_id} ({e}); they may not name gasho-senju");
    }
}

/// Whether this desktop has the RemoteDesktop portal (wlroots' desktops do not).
pub async fn check() -> Result<(), String> {
    let remote = RemoteDesktop::new().await.map_err(|e| {
        format!(
            "this Wayland desktop has no RemoteDesktop portal ({e}): gasho-senju runs on GNOME 45 and KDE Plasma 6.1 or later, not on wlroots' desktops"
        )
    })?;
    let devices = remote.available_device_types().await.map_err(|e| e.to_string())?;
    if !devices.contains(DeviceType::KEYBOARD | DeviceType::POINTER) {
        return Err("the RemoteDesktop portal of this desktop has no keyboard and pointer to send input with".into());
    }
    Screencast::new()
        .await
        .map_err(|e| format!("this Wayland desktop has no ScreenCast portal ({e})"))?;
    Ok(())
}

/// Makes a session, which asks nothing yet (`start` does): its end can be listened for from here on.
pub async fn create() -> Result<(RemoteDesktop, Session<RemoteDesktop>), NotStarted> {
    let remote = RemoteDesktop::new().await.map_err(failed("RemoteDesktop"))?;
    let session = remote
        .create_session(Default::default())
        .await
        .map_err(failed("CreateSession"))?;
    Ok((remote, session))
}

/// Starts the session: asks the desktop (which asks the person, unless `token` restores the consent), and opens
/// PipeWire for its screens. The new restore token comes with it.
pub async fn start(
    remote: RemoteDesktop,
    session: Arc<Session<RemoteDesktop>>,
    token: Option<&str>,
) -> Result<(Live, Option<String>, OwnedFd), NotStarted> {
    let cast = Screencast::new().await.map_err(failed("ScreenCast"))?;
    remote
        .select_devices(
            &session,
            SelectDevicesOptions::default()
                .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(token),
        )
        .await
        .map_err(failed("SelectDevices"))?;
    // Without the pointer in the frames, as X11's captures are.
    let cursor = match cast.available_cursor_modes().await {
        Ok(modes) if modes.contains(CursorMode::HIDDEN) => Some(CursorMode::HIDDEN),
        _ => None,
    };
    cast.select_sources(
        &session,
        SelectSourcesOptions::default()
            .set_sources(SourceType::MONITOR)
            .set_multiple(true)
            .set_cursor_mode(cursor),
    )
    .await
    .map_err(failed("SelectSources"))?;
    let started = remote
        .start(&session, None, StartOptions::default())
        .await
        .map_err(failed("Start"))?;
    let selected = match started.response() {
        Ok(s) => s,
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => return Err(NotStarted::Denied),
        Err(e) => return Err(NotStarted::Failed(format!("Start: {e}"))),
    };
    if !selected.devices().contains(DeviceType::KEYBOARD | DeviceType::POINTER) {
        return Err(NotStarted::Failed(
            "the desktop did not give the keyboard and the pointer".into(),
        ));
    }
    let streams: Vec<StreamInfo> = selected
        .streams()
        .iter()
        .map(|s| StreamInfo {
            node: s.pipe_wire_node_id(),
            position: s.position(),
            size: s.size(),
        })
        .collect();
    if streams.is_empty() {
        return Err(NotStarted::Failed("the desktop shares no screen".into()));
    }
    let fd = cast
        .open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default())
        .await
        .map_err(failed("OpenPipeWireRemote"))?;
    let token = selected.restore_token().map(str::to_string);
    Ok((
        Live {
            remote,
            session,
            streams,
        },
        token,
        fd,
    ))
}

impl Live {
    fn state(down: bool) -> KeyState {
        if down { KeyState::Pressed } else { KeyState::Released }
    }

    pub async fn motion(&self, stream: u32, x: f64, y: f64) -> ashpd::Result<()> {
        self.remote
            .notify_pointer_motion_absolute(
                &self.session,
                stream,
                x,
                y,
                NotifyPointerMotionAbsoluteOptions::default(),
            )
            .await
    }

    /// `button`: Linux's code (BTN_LEFT is 0x110).
    pub async fn button(&self, button: i32, down: bool) -> ashpd::Result<()> {
        self.remote
            .notify_pointer_button(
                &self.session,
                button,
                Self::state(down),
                NotifyPointerButtonOptions::default(),
            )
            .await
    }

    pub async fn wheel_steps(&self, axis: Axis, steps: i32) -> ashpd::Result<()> {
        self.remote
            .notify_pointer_axis_discrete(&self.session, axis, steps, NotifyPointerAxisDiscreteOptions::default())
            .await
    }

    pub async fn wheel_by(&self, dx: f64, dy: f64) -> ashpd::Result<()> {
        self.remote
            .notify_pointer_axis(
                &self.session,
                dx,
                dy,
                NotifyPointerAxisOptions::default().set_finish(true),
            )
            .await
    }

    pub async fn keysym(&self, keysym: u32, down: bool) -> ashpd::Result<()> {
        self.remote
            .notify_keyboard_keysym(
                &self.session,
                keysym as i32,
                Self::state(down),
                NotifyKeyboardKeysymOptions::default(),
            )
            .await
    }
}

/// Where the restore token is kept: $XDG_STATE_HOME/gasho/senju-wayland.token.
pub fn default_token_path() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."));
    state.join("gasho/senju-wayland.token")
}

pub fn load_token(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Keeps the token for the next start, readable by the person only (it brings back their consent).
pub fn save_token(path: &Path, token: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("token.new");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(token.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// Whether the screen is locked (org.freedesktop.ScreenSaver, which KDE has, or GNOME's org.gnome.ScreenSaver).
pub async fn locked(conn: &ashpd::zbus::Connection) -> bool {
    for (name, path) in [
        ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
        ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver"),
    ] {
        let reply = conn.call_method(Some(name), path, Some(name), "GetActive", &()).await;
        if let Ok(m) = reply
            && let Ok(active) = m.body().deserialize::<bool>()
        {
            return active;
        }
    }
    false
}

/// The stop key, taken from the desktop with the GlobalShortcuts portal (GNOME 48 and later, KDE Plasma 6).
pub struct StopKey {
    pub portal: GlobalShortcuts,
    pub session: Session<GlobalShortcuts>,
    /// What the desktop says the keys are: those asked for, or those the person chose.
    pub trigger: String,
}

/// The id of the stop key's shortcut.
pub const STOP_SHORTCUT: &str = "stop";

/// Asks the desktop for the stop key: `trigger` as the shortcuts specification writes it ("CTRL+ALT+SHIFT+s"). The
/// desktop may ask the person (GNOME's dialog), who may choose other keys. A shortcut the desktop keeps from before
/// (KDE keeps it) is taken as it is, without binding it again: KDE shows its shortcut settings at every binding.
pub async fn stop_key(trigger: &str, description: &str) -> Result<StopKey, String> {
    let portal = GlobalShortcuts::new()
        .await
        .map_err(|e| format!("this desktop has no GlobalShortcuts portal ({e})"))?;
    let session = portal
        .create_session(Default::default())
        .await
        .map_err(|e| format!("GlobalShortcuts' CreateSession: {e}"))?;
    if let Some(trigger) = bound(&portal, &session).await {
        return Ok(StopKey {
            portal,
            session,
            trigger,
        });
    }
    let shortcut = NewShortcut::new(STOP_SHORTCUT, description).preferred_trigger(trigger);
    let answer = portal
        .bind_shortcuts(&session, &[shortcut], None, BindShortcutsOptions::default())
        .await
        .and_then(|r| r.response());
    let trigger = match answer {
        Ok(b) => b
            .shortcuts()
            .iter()
            .find(|s| s.id() == STOP_SHORTCUT)
            .map(|s| s.trigger_description().to_string()),
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => {
            return Err("the person did not let gasho-senju take the keys".into());
        }
        // GNOME's portal 48.0 answers a binding that went well as if it had not (its 27511907 mends that): what the
        // session has bound tells.
        Err(e @ ashpd::Error::Response(ResponseError::Other)) => Some(
            bound(&portal, &session)
                .await
                .ok_or(format!("GlobalShortcuts' BindShortcuts: {e}"))?,
        ),
        Err(e) => return Err(format!("GlobalShortcuts' BindShortcuts: {e}")),
    }
    .ok_or("the desktop bound no stop key")?;
    Ok(StopKey {
        portal,
        session,
        trigger,
    })
}

/// The stop key the session has bound, as the desktop says it is: one it kept from before (KDE keeps it), or one just
/// bound.
async fn bound(portal: &GlobalShortcuts, session: &Session<GlobalShortcuts>) -> Option<String> {
    portal
        .list_shortcuts(session, ListShortcutsOptions::default())
        .await
        .and_then(|r| r.response())
        .ok()?
        .shortcuts()
        .iter()
        .find(|s| s.id() == STOP_SHORTCUT)
        .map(|s| s.trigger_description().to_string())
        .filter(|t| !t.is_empty())
}
