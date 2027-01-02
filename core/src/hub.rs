// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The connection to the Gasho server, as gasho-daemon keeps its own (its hub_client.rs): a WebSocket to `/ws/senju`
//! opened with the device's token (hello), its state once welcomed (status, and again whenever it changes), the
//! commands done one at a time (screen.request -> screen.result), and connecting again with backoff when it drops or
//! falls silent. A `log.get` is answered with a page of the log of its runs (log.page; logs.rs). An `update` has it put
//! a newer version of itself in its place (update.rs): it answers whether it took it (update.result), tells its steps in
//! `status`, answers the commands it still has, and ends for whoever runs it to start the new one.
//! When the URL opens no WebSocket, `/.well-known/gasho-hub` says where the Gasho server went: gasho-senju goes there by
//! itself on the same host only, and never from https to http; else it tells the person to register it again.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use futures_util::{Sink, SinkExt, StreamExt};
use gasho_protocol::{
    HubToSenju, LogRefusal, MachineHost, ScreenCommand, ScreenRefusal, ScreenRefusalKind, ScreenResult, ScreenSession,
    SenjuToHub,
};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use crate::credentials::{self, Credentials, Undiscovered};
use crate::logs::{self, Logs, Wanted};
use crate::message::{self, Incoming};
use crate::seen::View;
use crate::senju::Senju;
use crate::update::{Ready, Updater};
use crate::{log_info, log_warn};

/// The Gasho server does not know the registration, or revoked it: register again.
pub const CLOSE_INVALID_CREDENTIALS: u16 = 4001;
/// Another connection of the same device took this one's place (two gasho-senju with the same token).
pub const CLOSE_REPLACED: u16 = 4002;
/// The Beta feature senju is off on the Gasho server: tried again, seldom.
pub const CLOSE_DISABLED: u16 = 4003;

/// How long a connection may take to open and be welcomed: what takes the TCP connection may never answer.
const WELCOME_WITHIN: Duration = Duration::from_secs(30);
/// How long a connection may bring nothing before it is taken to be gone. The Gasho server pings every 30 seconds and
/// cuts a connection whose pong does not come within 30 more, so one that it keeps is never silent this long.
const SILENT_FOR: Duration = Duration::from_secs(90);
/// How often the desktop is asked whether it still waits for the person.
const ASK_AGAIN: Duration = Duration::from_secs(2);
/// How long an update that is ready waits for the commands under way to be answered, before gasho-senju starts again.
const RESTART_WITHIN: Duration = Duration::from_secs(30);

/// Why gasho-senju stopped connecting.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// The registration is not known (4001): register again.
    Rejected(String),
    /// Another gasho-senju with this registration connected (4002): connecting again would only push it out.
    Replaced(String),
    /// An update put this version in gasho-senju's place: whoever runs it starts it again (`Updater::restart`).
    Updated(String),
}

/// How long to wait before connecting again.
#[derive(Clone, Debug)]
pub struct Backoff {
    pub first: Duration,
    pub max: Duration,
    /// While the Beta feature senju is off (4003).
    pub disabled_first: Duration,
    pub disabled_max: Duration,
}

impl Default for Backoff {
    fn default() -> Backoff {
        Backoff {
            first: Duration::from_secs(1),
            max: Duration::from_secs(30),
            disabled_first: Duration::from_secs(60),
            disabled_max: Duration::from_secs(300),
        }
    }
}

pub struct Connect {
    pub credentials: Credentials,
    /// Where the registration is kept: told the Gasho server's new URL when it moved.
    pub file: Option<PathBuf>,
    pub backoff: Backoff,
    /// The updates from Gasho, where gasho-senju takes them: `status` tells of them (`update`). Without it, an
    /// `update` is refused.
    pub update: Option<Arc<Updater>>,
    /// The machine gasho-senju runs on, for `hello` (machine::host), so that Gasho shows it as one with the
    /// gasho-daemon there. A Gasho server that does not know it passes it by.
    pub host: Option<MachineHost>,
    /// The log that the Gasho server may ask for.
    pub logs: Logs,
}

/// When a command came, by two clocks: on Linux and macOS, `Instant` stands still while the machine sleeps.
struct Came {
    at: std::time::Instant,
    date: SystemTime,
}

impl Came {
    fn now() -> Came {
        Came {
            at: std::time::Instant::now(),
            date: SystemTime::now(),
        }
    }

    /// How long ago, by the clock that tells the longer time (the date may have been set back).
    fn waited(&self) -> Duration {
        self.at.elapsed().max(self.date.elapsed().unwrap_or_default())
    }
}

/// A command, with the connection it came on and when it came.
type Request = (u64, String, ScreenSession, ScreenCommand, Came);
/// Its answer, for that connection, and what the answer shows the session.
type Reply = (u64, SenjuToHub, Option<View>);

fn do_request(senju: &Senju, (conn, request_id, session, command, came): Request) -> Reply {
    let answer = senju.run_waited(&request_id, &session, &command, came.waited());
    let m = SenjuToHub::ScreenResult {
        request_id,
        result: answer.result,
    };
    (conn, m, answer.view)
}

/// The answer to a command that came, or was still waiting, while an update starts gasho-senju again.
fn restarting(request_id: String) -> SenjuToHub {
    SenjuToHub::ScreenResult {
        request_id,
        result: ScreenResult {
            image: None,
            text: None,
            refused: Some(ScreenRefusal {
                kind: ScreenRefusalKind::Failed,
                reason: "gasho-senju を新しいバージョンに更新して、動かし直しています。この命令は行っていません。少し待って、画面を撮り直してから、もう一度送ってください。".into(),
            }),
        },
    }
}

fn text(m: &SenjuToHub) -> String {
    serde_json::to_string(m).expect("a message is JSON")
}

/// After the first time, how many tries that fail for the same reason go by before it is said again: whoever reads the
/// log sees that it still goes on, and the log does not fill with it.
const SAID_AGAIN: u32 = 10;

/// Why the Gasho server could not be connected to, said when it changes and now and then while it stays the same.
#[derive(Default)]
struct Unconnected {
    why: String,
    times: u32,
}

impl Unconnected {
    /// Another try failed, for `why`: whether to say so, and how many times in a row it was.
    fn again(&mut self, why: &str) -> Option<u32> {
        if self.why != why {
            self.why = why.to_string();
            self.times = 0;
        }
        self.times += 1;
        (self.times == 1 || self.times.is_multiple_of(SAID_AGAIN)).then_some(self.times)
    }
}

/// Sends `m`, or tells why it did not go by `by`, without what it said (a WebSocket's error has none of it). Nothing is
/// read meanwhile, so what limits the reading limits this too.
async fn send(to: &mut (impl Sink<Message, Error = WsError> + Unpin), m: String, by: Instant) -> Result<(), String> {
    match timeout_at(by, to.send(Message::text(m))).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(format!("could not send: {e}")),
        Err(_) => Err("could not send in time".into()),
    }
}

/// Whether the connection is lost, by what [`send`] says: `broken` keeps why.
fn lost(broken: &mut Option<String>, sent: Result<(), String>) -> bool {
    let Err(why) = sent else { return false };
    *broken = Some(why);
    true
}

/// Connects to the Gasho server and keeps connecting, until it says not to.
pub async fn run(senju: Arc<Senju>, c: Connect) -> End {
    let (requests, mut queued) = mpsc::unbounded_channel::<Request>();
    let (answers, mut answered) = mpsc::unbounded_channel::<Reply>();
    // What an update downloaded and checked (None: it failed, and `status` tells why).
    let (installs, mut installed) = mpsc::unbounded_channel::<Option<Ready>>();
    // An update starts gasho-senju again: the commands still waiting are answered, not done.
    let turned_away = Arc::new(AtomicBool::new(false));
    // The connection now: a command that came on one before is not done (the Gasho server gave up on it).
    let current = Arc::new(AtomicU64::new(0));
    // The commands are done one at a time, in the order they came: the screen is one.
    let worker = senju.clone();
    let now = current.clone();
    let turning_away = turned_away.clone();
    let doing = tokio::spawn(async move {
        loop {
            let request = tokio::select! {
                request = queued.recv() => request,
                // While the Gasho server is told that the desktop waits for the person, it refuses the commands itself:
                // none comes to have the desktop asked again.
                () = tokio::time::sleep(ASK_AGAIN), if worker.found_waiting() => {
                    let s = worker.clone();
                    if let Err(e) = tokio::task::spawn_blocking(move || s.ask_again()).await {
                        log_warn!("the desktop could not be asked again: {e}");
                    }
                    continue;
                }
            };
            let Some(request) = request else {
                return;
            };
            let (conn, id, ..) = &request;
            // A command of a connection that dropped is neither done nor answered on the next one.
            if now.load(Ordering::SeqCst) != *conn {
                worker.record().event("dropped", Some(id));
                continue;
            }
            if turning_away.load(Ordering::SeqCst) {
                let (conn, request_id, ..) = request;
                worker.record().event("not done for the update", Some(&request_id));
                let _ = answers.send((conn, restarting(request_id), None));
                continue;
            }
            let s = worker.clone();
            match tokio::task::spawn_blocking(move || do_request(&s, request)).await {
                Ok(reply) => {
                    let _ = answers.send(reply);
                }
                Err(e) => log_warn!("a command failed: {e}"),
            }
        }
    });

    let Connect {
        credentials: creds,
        file,
        backoff: wait,
        update,
        host,
        logs,
    } = c;
    // The pages of the log that were asked for, each for the connection that asked.
    let (pages, mut paged) = mpsc::unbounded_channel::<(u64, SenjuToHub)>();
    let log = logs.open();
    let status = || text(&senju.status_with(update.as_ref().map(|u| u.info())));
    // The update that is ready, and by when gasho-senju starts again with it.
    let mut pending: Option<(Ready, Instant)> = None;
    let mut server = creds.server.clone();
    let mut url = match credentials::senju_url(&server) {
        Ok(u) => u,
        Err(e) => {
            doing.abort();
            return End::Rejected(e);
        }
    };
    if let Some(warning) = credentials::http_warning(&server) {
        log_warn!("{warning}");
        senju.record().event("plain http", Some(&warning));
    }
    let hello = text(&SenjuToHub::Hello {
        device_id: creds.device_id.clone(),
        token: creds.token.clone(),
        senju_version: crate::VERSION.to_string(),
        platform: senju.platform().platform(),
        host,
    });
    let mut backoff = wait.first;
    let mut disabled = wait.disabled_first;
    let mut conn = 0u64;
    // The Gasho server that `/.well-known/gasho-hub` named, being tried: its URL and its WebSocket's.
    let mut trying: Option<(String, String)> = None;
    // What the person was told of a URL that is not followed: once, not at every try.
    let mut told: Option<String> = None;
    // What the log was told of a Gasho server that cannot be connected to.
    let mut unconnected = Unconnected::default();
    loop {
        conn += 1;
        current.store(conn, Ordering::SeqCst);
        let target = trying.as_ref().map_or_else(|| url.clone(), |(_, ws)| ws.clone());
        let mut opened = false;
        let mut ready = false;
        // When the connection is given up on: not welcomed by then, or, once welcomed, nothing more having come.
        let mut gone_at = Instant::now() + WELCOME_WITHIN;
        // Why the connection did not open, or broke, in the words of what it is made of.
        let mut broken: Option<String> = None;
        let close = match timeout_at(gone_at, tokio_tungstenite::connect_async(target.as_str())).await {
            Ok(Ok((ws, _))) => {
                opened = true;
                let (mut write, mut read) = ws.split();
                let mut changes = senju.watch();
                let mut close: Option<(u16, String)> = None;
                // The commands of this connection that are not answered yet.
                let mut outstanding = 0usize;
                if !lost(&mut broken, send(&mut write, hello.clone(), gone_at).await) {
                    loop {
                        let restart_by = pending.as_ref().map(|(_, by)| *by);
                        if restart_by.is_some() && outstanding == 0 {
                            break;
                        }
                        tokio::select! {
                            frame = timeout_at(gone_at, read.next()) => {
                                let Ok(frame) = frame else { break };
                                if ready {
                                    gone_at = Instant::now() + SILENT_FOR;
                                }
                                match frame {
                                    Some(Ok(Message::Text(t))) => match message::read(&t) {
                                        Incoming::Message(HubToSenju::Welcome) => {
                                            if ready {
                                                continue;
                                            }
                                            ready = true;
                                            gone_at = Instant::now() + SILENT_FOR;
                                            backoff = wait.first;
                                            disabled = wait.disabled_first;
                                            told = None;
                                            log_info!("connected to {target}");
                                            unconnected = Unconnected::default();
                                            senju.record().event("connected", Some(&target));
                                            if let Some((found, ws)) = trying.take() {
                                                log_info!("the Gasho server moved from {server} to {found}");
                                                if let Some(f) = &file
                                                    && let Err(e) = credentials::move_server(f, &creds.device_id, &found)
                                                {
                                                    log_warn!("{e}");
                                                }
                                                server = found;
                                                url = ws;
                                            }
                                            senju.set_connected(true);
                                            changes.mark_unchanged();
                                            // Answers of a connection before belong to requests the Gasho server gave up.
                                            while answered.try_recv().is_ok() {}
                                            if lost(&mut broken, send(&mut write, status(), gone_at).await) {
                                                break;
                                            }
                                        }
                                        Incoming::Message(HubToSenju::ScreenRequest { request_id, session, command }) => {
                                            if !ready {
                                                continue;
                                            }
                                            if pending.is_some() {
                                                senju.record().event("not done for the update", Some(&request_id));
                                                if lost(&mut broken, send(&mut write, text(&restarting(request_id)), gone_at).await) {
                                                    break;
                                                }
                                            } else {
                                                outstanding += 1;
                                                let _ = requests.send((conn, request_id, session, command, Came::now()));
                                            }
                                        }
                                        Incoming::Message(HubToSenju::Update { request_id, version }) => {
                                            if !ready {
                                                continue;
                                            }
                                            let begun = match &update {
                                                Some(u) => u.begin(&version),
                                                None => Err("この gasho-senju は、Gasho からは更新できません。".to_string()),
                                            };
                                            let error = begun.err();
                                            match &error {
                                                None => log_info!("updating to {version}"),
                                                Some(why) => log_warn!("the update to {version} was refused: {why}"),
                                            }
                                            senju.record().event(
                                                if error.is_none() { "update" } else { "update refused" },
                                                Some(&version),
                                            );
                                            // As it is taken: the step it starts with, whatever comes of it meanwhile.
                                            let taken = status();
                                            // Under way from here, whether or not the Gasho server hears of it.
                                            if error.is_none()
                                                && let Some(u) = update.clone()
                                            {
                                                let done = installs.clone();
                                                tokio::task::spawn_blocking(move || {
                                                    let _ = done.send(u.install(&version));
                                                });
                                            }
                                            let m = SenjuToHub::UpdateResult {
                                                request_id,
                                                ok: error.is_none(),
                                                error,
                                            };
                                            if lost(&mut broken, send(&mut write, text(&m), gone_at).await)
                                                || lost(&mut broken, send(&mut write, taken, gone_at).await)
                                            {
                                                break;
                                            }
                                        }
                                        // That it was asked is said nowhere: whoever reads the log would fill it.
                                        Incoming::Message(HubToSenju::LogGet {
                                            request_id,
                                            cursor,
                                            since,
                                            until,
                                            level,
                                            text: contains,
                                            limit,
                                        }) => {
                                            if !ready {
                                                continue;
                                            }
                                            let wanted = Wanted {
                                                cursor,
                                                since,
                                                until,
                                                level,
                                                text: contains,
                                                limit,
                                            };
                                            let to = pages.clone();
                                            let then = move |page| {
                                                let _ = to.send((conn, page));
                                            };
                                            if let Some(refused) = log.ask(request_id, wanted, then)
                                                && lost(&mut broken, send(&mut write, text(&refused), gone_at).await)
                                            {
                                                break;
                                            }
                                        }
                                        Incoming::UnreadableLogGet { request_id } => {
                                            let Some(id) = request_id.filter(|_| ready) else {
                                                continue;
                                            };
                                            let m = logs::refused(id, LogRefusal::Unsupported);
                                            if lost(&mut broken, send(&mut write, text(&m), gone_at).await) {
                                                break;
                                            }
                                        }
                                        Incoming::Message(HubToSenju::Unrecognized) => {}
                                        Incoming::Unreadable { request_id, why } => {
                                            log_warn!("could not read command {request_id}: {why}");
                                            senju.record().unreadable(&request_id, &why);
                                            let m = SenjuToHub::ScreenResult {
                                                request_id,
                                                result: ScreenResult {
                                                    image: None,
                                                    text: None,
                                                    refused: Some(ScreenRefusal {
                                                        kind: ScreenRefusalKind::Unsupported,
                                                        reason: "この命令は、この版の gasho-senju には読めませんでした（知らない欄があります）。".into(),
                                                    }),
                                                },
                                            };
                                            if lost(&mut broken, send(&mut write, text(&m), gone_at).await) {
                                                break;
                                            }
                                        }
                                        Incoming::UnreadableUpdate { request_id, why } => {
                                            log_warn!("could not read update {request_id}: {why}");
                                            let m = SenjuToHub::UpdateResult {
                                                request_id,
                                                ok: false,
                                                error: Some("この更新の命令は、このバージョンの gasho-senju には読めませんでした（知らない欄があります）。".into()),
                                            };
                                            if lost(&mut broken, send(&mut write, text(&m), gone_at).await) {
                                                break;
                                            }
                                        }
                                        Incoming::Dropped(why) => log_warn!("dropped a message: {why}"),
                                    },
                                    Some(Ok(Message::Close(frame))) => {
                                        close = frame.map(|f| (u16::from(f.code), f.reason.to_string()));
                                        break;
                                    }
                                    Some(Ok(_)) => {}
                                    Some(Err(e)) => {
                                        broken = Some(e.to_string());
                                        break;
                                    }
                                    None => break,
                                }
                            }
                            Some((from, m, view)) = answered.recv(), if ready => {
                                if from == conn {
                                    outstanding = outstanding.saturating_sub(1);
                                    if lost(&mut broken, send(&mut write, text(&m), gone_at).await) {
                                        break;
                                    }
                                    senju.saw(view);
                                }
                            }
                            Some((from, m)) = paged.recv(), if ready => {
                                if from == conn && lost(&mut broken, send(&mut write, text(&m), gone_at).await) {
                                    break;
                                }
                            }
                            Ok(()) = changes.changed(), if ready => {
                                changes.mark_unchanged();
                                if lost(&mut broken, send(&mut write, status(), gone_at).await) {
                                    break;
                                }
                            }
                            Some(got) = installed.recv(), if ready && pending.is_none() => {
                                if let Some(release) = got {
                                    if let Some(u) = &update {
                                        u.restarting(&release.version);
                                    }
                                    turned_away.store(true, Ordering::SeqCst);
                                    pending = Some((release, Instant::now() + RESTART_WITHIN));
                                }
                                if lost(&mut broken, send(&mut write, status(), gone_at).await) {
                                    break;
                                }
                            }
                            // A command that never answers does not keep the update waiting.
                            () = tokio::time::sleep_until(restart_by.unwrap_or(gone_at)), if restart_by.is_some() => break,
                        }
                    }
                }
                close
            }
            Ok(Err(e)) => {
                broken = Some(e.to_string());
                None
            }
            Err(_) => {
                broken = Some(format!("no answer in {} s", WELCOME_WITHIN.as_secs()));
                None
            }
        };
        // Nothing it was sent is done any more.
        current.store(0, Ordering::SeqCst);
        senju.set_connected(false);
        // The update that is ready takes this one's place, now that nothing waits for an answer here.
        if let (Some((release, _)), Some(u)) = (pending.take(), update.clone()) {
            let version = release.version.clone();
            let putting = u.clone();
            let put = tokio::task::spawn_blocking(move || putting.put(&release))
                .await
                .unwrap_or_else(|e| {
                    let why = e.to_string();
                    u.fail(&version, &why);
                    Err(why)
                });
            match put {
                Ok(()) => {
                    log_info!("gasho-senju {version} is in its place: starting again");
                    senju.record().event("updated", Some(&version));
                    doing.abort();
                    return End::Updated(version);
                }
                Err(why) => {
                    senju.record().event("update failed", Some(&why));
                    turned_away.store(false, Ordering::SeqCst);
                    continue;
                }
            }
        }
        let (code, reason) = close.unwrap_or_else(|| {
            let silent = ready && Instant::now() >= gone_at;
            let why = silent.then(|| format!("nothing came for {} s", SILENT_FOR.as_secs()));
            (u16::from(CloseCode::Abnormal), broken.or(why).unwrap_or_default())
        });
        if !ready {
            let why = if !reason.is_empty() {
                reason.clone()
            } else if Instant::now() >= gone_at {
                format!("not welcomed in {} s", WELCOME_WITHIN.as_secs())
            } else {
                "the connection was closed".into()
            };
            let why = if opened { format!("{code} {why}") } else { why };
            if let Some(times) = unconnected.again(&format!("{target}: {why}")) {
                log_warn!("cannot connect to {target}: {why} (try {times})");
            }
        }
        if ready {
            log_info!("disconnected ({code} {reason})");
            senju.record().event("disconnected", Some(&format!("{code} {reason}")));
        }
        // The Gasho server that was named did not take gasho-senju: back to the registration's, left as it is.
        let named_failed = !ready && trying.is_some();
        if let Some((found, _)) = trying.take().filter(|_| named_failed) {
            log_warn!("{found} did not take gasho-senju ({code} {reason}); trying {url} again");
        } else if !opened {
            let from = server.clone();
            let found = tokio::task::spawn_blocking(move || credentials::discover_hub(&from))
                .await
                .unwrap_or_else(|e| Err(Undiscovered::Unsaid(e.to_string())));
            match found {
                Ok(found) => {
                    if let Ok(ws) = credentials::senju_url(&found)
                        && ws != url
                    {
                        log_info!("{server} says the Gasho server is at {found}");
                        trying = Some((found, ws));
                        continue;
                    }
                }
                Err(Undiscovered::NotFollowed(to)) => {
                    let what = format!(
                        "{server} points to {to} for the Gasho server, where gasho-senju does not go by itself. If the \
                         Gasho server moved, register gasho-senju again with its new URL: gasho-senju register --server \
                         <url> --code <code>"
                    );
                    if told.as_ref() != Some(&what) {
                        log_warn!("{what}");
                        senju.record().event("not followed", Some(&what));
                        told = Some(what);
                    }
                }
                Err(Undiscovered::Unsaid(_)) => {}
            }
        }
        if !named_failed {
            match code {
                CLOSE_INVALID_CREDENTIALS => {
                    doing.abort();
                    return End::Rejected(if reason.is_empty() {
                        "invalid credentials".into()
                    } else {
                        reason
                    });
                }
                CLOSE_REPLACED => {
                    doing.abort();
                    return End::Replaced(if reason.is_empty() {
                        "replaced by another connection".into()
                    } else {
                        reason
                    });
                }
                CLOSE_DISABLED => {
                    log_warn!(
                        "the Gasho server does not take Senjus now ({reason}); trying again in {} s",
                        disabled.as_secs()
                    );
                    tokio::time::sleep(disabled).await;
                    disabled = (disabled * 2).min(wait.disabled_max);
                    continue;
                }
                _ => {}
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(wait.max);
    }
}

#[cfg(test)]
mod tests;
