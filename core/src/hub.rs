// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The connection to the Gasho server, as gasho-daemon keeps its own (its hub_client.rs): a WebSocket to `/ws/senju`
//! opened with the device's token (hello), its state once welcomed (status, and again whenever it changes), the
//! commands done one at a time (screen.request -> screen.result), and connecting again with backoff when it drops or
//! falls silent.
//! When the URL opens no WebSocket, `/.well-known/gasho-hub` says where the Gasho server went: gasho-senju goes there by
//! itself on the same host only, and never from https to http; else it tells the person to register it again.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use futures_util::{Sink, SinkExt, StreamExt};
use gasho_protocol::{
    HubToSenju, ScreenCommand, ScreenRefusal, ScreenRefusalKind, ScreenResult, ScreenSession, SenjuToHub,
};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::credentials::{self, Credentials, Undiscovered};
use crate::message::{self, Incoming};
use crate::seen::View;
use crate::senju::Senju;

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

/// Why gasho-senju stopped connecting.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// The registration is not known (4001): register again.
    Rejected(String),
    /// Another gasho-senju with this registration connected (4002): connecting again would only push it out.
    Replaced(String),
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

fn text(m: &SenjuToHub) -> String {
    serde_json::to_string(m).expect("a message is JSON")
}

fn log(what: &str) {
    eprintln!("gasho-senju: {what}");
}

/// Sends `m`: whether it went by `by`. Nothing is read meanwhile, so what limits the reading limits this too.
async fn send(to: &mut (impl Sink<Message> + Unpin), m: String, by: Instant) -> bool {
    matches!(timeout_at(by, to.send(Message::text(m))).await, Ok(Ok(())))
}

/// Connects to the Gasho server and keeps connecting, until it says not to.
pub async fn run(senju: Arc<Senju>, c: Connect) -> End {
    let (requests, mut queued) = mpsc::unbounded_channel::<Request>();
    let (answers, mut answered) = mpsc::unbounded_channel::<Reply>();
    // The connection now: a command that came on one before is not done (the Gasho server gave up on it).
    let current = Arc::new(AtomicU64::new(0));
    // The commands are done one at a time, in the order they came: the screen is one.
    let worker = senju.clone();
    let now = current.clone();
    let doing = tokio::spawn(async move {
        loop {
            let request = tokio::select! {
                request = queued.recv() => request,
                // While the Gasho server is told that the desktop waits for the person, it refuses the commands itself:
                // none comes to have the desktop asked again.
                () = tokio::time::sleep(ASK_AGAIN), if worker.found_waiting() => {
                    let s = worker.clone();
                    if let Err(e) = tokio::task::spawn_blocking(move || s.ask_again()).await {
                        log(&format!("the desktop could not be asked again: {e}"));
                    }
                    continue;
                }
            };
            let Some(request) = request else {
                return;
            };
            let (conn, id, ..) = &request;
            if now.load(Ordering::SeqCst) != *conn {
                worker.record().event("dropped", Some(id));
                continue;
            }
            let s = worker.clone();
            match tokio::task::spawn_blocking(move || do_request(&s, request)).await {
                Ok(reply) => {
                    let _ = answers.send(reply);
                }
                Err(e) => log(&format!("a command failed: {e}")),
            }
        }
    });

    let Connect {
        credentials: creds,
        file,
        backoff: wait,
    } = c;
    let mut server = creds.server.clone();
    let mut url = match credentials::senju_url(&server) {
        Ok(u) => u,
        Err(e) => {
            doing.abort();
            return End::Rejected(e);
        }
    };
    if let Some(warning) = credentials::http_warning(&server) {
        log(&warning);
        senju.record().event("plain http", Some(&warning));
    }
    let hello = text(&SenjuToHub::Hello {
        device_id: creds.device_id.clone(),
        token: creds.token.clone(),
        senju_version: crate::VERSION.to_string(),
        platform: senju.platform().platform(),
    });
    let mut backoff = wait.first;
    let mut disabled = wait.disabled_first;
    let mut conn = 0u64;
    // The Gasho server that `/.well-known/gasho-hub` named, being tried: its URL and its WebSocket's.
    let mut trying: Option<(String, String)> = None;
    // What the person was told of a URL that is not followed: once, not at every try.
    let mut told: Option<String> = None;
    loop {
        conn += 1;
        current.store(conn, Ordering::SeqCst);
        let target = trying.as_ref().map_or_else(|| url.clone(), |(_, ws)| ws.clone());
        let mut opened = false;
        let mut ready = false;
        // When the connection is given up on: not welcomed by then, or, once welcomed, nothing more having come.
        let mut gone_at = Instant::now() + WELCOME_WITHIN;
        let close = match timeout_at(gone_at, tokio_tungstenite::connect_async(target.as_str())).await {
            Ok(Ok((ws, _))) => {
                opened = true;
                let (mut write, mut read) = ws.split();
                let mut changes = senju.watch();
                let mut close: Option<(u16, String)> = None;
                if send(&mut write, hello.clone(), gone_at).await {
                    loop {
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
                                            log(&format!("connected to {target}"));
                                            senju.record().event("connected", Some(&target));
                                            if let Some((found, ws)) = trying.take() {
                                                log(&format!("the Gasho server moved from {server} to {found}"));
                                                if let Some(f) = &file
                                                    && let Err(e) = credentials::move_server(f, &creds.device_id, &found)
                                                {
                                                    log(&e);
                                                }
                                                server = found;
                                                url = ws;
                                            }
                                            senju.set_connected(true);
                                            changes.mark_unchanged();
                                            // Answers of a connection before belong to requests the Gasho server gave up.
                                            while answered.try_recv().is_ok() {}
                                            if !send(&mut write, text(&senju.status()), gone_at).await {
                                                break;
                                            }
                                        }
                                        Incoming::Message(HubToSenju::ScreenRequest { request_id, session, command }) => {
                                            if ready {
                                                let _ = requests.send((conn, request_id, session, command, Came::now()));
                                            }
                                        }
                                        Incoming::Message(HubToSenju::Unrecognized) => {}
                                        Incoming::Unreadable { request_id, why } => {
                                            log(&format!("could not read command {request_id}: {why}"));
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
                                            if !send(&mut write, text(&m), gone_at).await {
                                                break;
                                            }
                                        }
                                        Incoming::Dropped(why) => log(&format!("dropped a message: {why}")),
                                    },
                                    Some(Ok(Message::Close(frame))) => {
                                        close = frame.map(|f| (u16::from(f.code), f.reason.to_string()));
                                        break;
                                    }
                                    Some(Ok(_)) => {}
                                    Some(Err(_)) | None => break,
                                }
                            }
                            Some((from, m, view)) = answered.recv(), if ready => {
                                if from == conn {
                                    if !send(&mut write, text(&m), gone_at).await {
                                        break;
                                    }
                                    senju.saw(view);
                                }
                            }
                            Ok(()) = changes.changed(), if ready => {
                                changes.mark_unchanged();
                                if !send(&mut write, text(&senju.status()), gone_at).await {
                                    break;
                                }
                            }
                        }
                    }
                }
                close
            }
            Ok(Err(_)) | Err(_) => None,
        };
        // Nothing it was sent is done any more.
        current.store(0, Ordering::SeqCst);
        senju.set_connected(false);
        let (code, reason) = close.unwrap_or_else(|| {
            let silent = ready && Instant::now() >= gone_at;
            let why = silent.then(|| format!("nothing came for {} s", SILENT_FOR.as_secs()));
            (u16::from(CloseCode::Abnormal), why.unwrap_or_default())
        });
        if ready {
            log(&format!("disconnected ({code} {reason})"));
            senju.record().event("disconnected", Some(&format!("{code} {reason}")));
        }
        // The Gasho server that was named did not take gasho-senju: back to the registration's, left as it is.
        let named_failed = !ready && trying.is_some();
        if let Some((found, _)) = trying.take().filter(|_| named_failed) {
            log(&format!(
                "{found} did not take gasho-senju ({code} {reason}); trying {url} again"
            ));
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
                        log(&format!("{server} says the Gasho server is at {found}"));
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
                        log(&what);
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
                    log(&format!(
                        "the Gasho server does not take Senjus now ({reason}); trying again in {} s",
                        disabled.as_secs()
                    ));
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
