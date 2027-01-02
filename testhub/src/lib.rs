// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! A fake Gasho server for gasho-senju's tests, on one port as the real one: `POST /api/pair` takes the code it gives
//! (`kind: "senju"` only) and answers a device's id and token, `/.well-known/gasho-hub` answers what the test says, and
//! `/ws/senju` takes a gasho-senju's WebSocket. Each connection is answered in turn as the test says: welcomed (and
//! handed to the test, which sends commands and reads what comes back), or closed with a code.
//!
//! For the updates (4rtofl/Gasho.Epic#1979), it has a fake place of gasho-senju's releases too ([`Releases`]: the
//! `manifest.json` and the archives of each version, as gasho.4rtofl.org/senju answers them), the archives as
//! scripts/pack.ts makes them ([`tar_gz`], [`zip`]), and a stand-in of a newer gasho-senju (the program
//! gasho-senju-newer, of version [`NEWER`]).
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

pub const CODE: &str = "ABCD-1234";
pub const DEVICE_ID: &str = "senju-1";
pub const TOKEN: &str = "token-of-senju-1";
/// The version the stand-in of a newer gasho-senju (gasho-senju-newer) says it is.
pub const NEWER: &str = "9.9.9";

/// How a connection is answered: after its hello, but for one that is not opened.
#[derive(Clone, Debug)]
pub enum Answer {
    /// Its WebSocket is not opened: the connection is kept, and nothing is said on it.
    Unopened,
    /// Its hello is not answered: the connection is kept, and nothing is said on it.
    Unwelcomed,
    /// Welcomed when its hello has the device's id and token (closed with 4001 otherwise), and handed to the test.
    Welcome,
    /// Closed with this code and reason.
    Close(u16, &'static str),
}

#[derive(Default)]
struct Seen {
    pairs: Vec<Value>,
    hellos: Vec<Value>,
    paths: Vec<String>,
}

pub struct TestHub {
    /// http://127.0.0.1:<port>
    pub url: String,
    seen: Arc<Mutex<Seen>>,
    conns: mpsc::UnboundedReceiver<Senju>,
}

/// The environment of a gasho-senju that a test starts with the registration at `config`: whatever it writes, it writes
/// beside that. The places it uses when nothing says otherwise are there too (it rewrites an old record in them at each
/// start, and makes the machine's mark as it connects): a test never touches the files of the person whose machine it
/// runs on.
pub fn files_of(config: &std::path::Path) -> Vec<(&'static str, std::path::PathBuf)> {
    let state = config.with_file_name("state");
    std::fs::create_dir_all(&state).unwrap();
    let mut files = vec![
        ("GASHO_SENJU_CONFIG", config.to_path_buf()),
        ("GASHO_SENJU_LOG", config.with_file_name("senju.jsonl")),
        ("GASHO_SENJU_RUNLOG", config.with_file_name("runlog")),
        (
            if cfg!(windows) {
                "LOCALAPPDATA"
            } else {
                "XDG_STATE_HOME"
            },
            state,
        ),
    ];
    if !cfg!(windows) {
        files.push(("HOME", config.parent().unwrap().to_path_buf()));
    }
    files
}

/// The gasho-senju at `program`, with the files of [`files_of`]: every test starts it by this, or gives macOS' `open`
/// the same.
pub fn senju(program: impl AsRef<std::ffi::OsStr>, config: &std::path::Path) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    c.envs(files_of(config));
    c
}

/// The lines of a run's log in `dir`, the oldest first, those compressed already too. An empty line is none: a panic's
/// line starts with a line break, so that it is a line of its own after one that was cut.
pub fn runlog(dir: &std::path::Path) -> Vec<Value> {
    use std::io::Read;
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.sort();
    let mut text = String::new();
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with(".jsonl") {
            text += &std::fs::read_to_string(&f).unwrap();
        } else if name.ends_with(".jsonl.gz") {
            let gz = std::fs::File::open(&f).unwrap();
            flate2::read::MultiGzDecoder::new(gz).read_to_string(&mut text).unwrap();
        }
    }
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}

/// Checks the run's log in `dir` of a gasho-senju that connected: it starts with the version, each line has its time
/// and its level, and neither the registration's token nor any of `never` is in it.
pub fn assert_runlog(dir: &std::path::Path, version: &str, never: &[&str]) {
    let lines = runlog(dir);
    let first = lines
        .first()
        .unwrap_or_else(|| panic!("no run's log in {}", dir.display()));
    let said = first["text"].as_str().unwrap();
    assert!(said.contains(&format!("gasho-senju {version} started")), "{first}");
    for l in &lines {
        let at = l["at"].as_str().unwrap();
        assert!(at.len() == 24 && at.ends_with('Z'), "{l}");
        assert!(["error", "warn", "info"].contains(&l["level"].as_str().unwrap()), "{l}");
        for n in never.iter().chain(&[TOKEN]) {
            assert!(!l.to_string().contains(n), "{l}");
        }
    }
    let connected = |l: &Value| l["text"].as_str().unwrap().starts_with("connected to ws://");
    assert!(lines.iter().any(connected), "{lines:?}");
}

/// A gasho-senju the fake Gasho server welcomed.
pub struct Senju {
    pub hello: Value,
    ws: WebSocketStream<TcpStream>,
    /// What it sent and the test has not read yet.
    pending: Vec<Value>,
}

const WAIT: Duration = Duration::from_secs(30);

async fn head(s: &mut TcpStream) -> Option<(String, String)> {
    let mut buf = [0u8; 2048];
    for _ in 0..200 {
        let n = s.peek(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        let text = String::from_utf8_lossy(&buf[..n]);
        if let Some(line) = text.split("\r\n").next().filter(|_| text.contains("\r\n")) {
            let mut parts = line.split(' ');
            return Some((parts.next()?.to_string(), parts.next()?.to_string()));
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    None
}

async fn respond(s: TcpStream, status: &str, body: &str) {
    respond_with(s, status, "application/json", body.as_bytes()).await;
}

async fn respond_with(mut s: TcpStream, status: &str, kind: &str, body: &[u8]) {
    // The request, to its end (headers and a body as long as it says).
    let mut req = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&req[..end]).to_ascii_lowercase();
            let len = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if req.len() >= end + 4 + len {
                break;
            }
        }
        match s.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => req.extend_from_slice(&buf[..n]),
        }
    }
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    if s.write_all(head.as_bytes()).await.is_ok() {
        let _ = s.write_all(body).await;
    }
    let _ = s.shutdown().await;
}

async fn read_body(s: &mut TcpStream) -> Vec<u8> {
    let mut req = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&req[..end]).to_ascii_lowercase();
            let len = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if req.len() >= end + 4 + len {
                return req[end + 4..end + 4 + len].to_vec();
            }
        }
        match s.read(&mut buf).await {
            Ok(0) | Err(_) => return Vec::new(),
            Ok(n) => req.extend_from_slice(&buf[..n]),
        }
    }
}

fn close_frame(code: u16, reason: &str) -> Message {
    Message::Close(Some(CloseFrame {
        code: CloseCode::from(code),
        reason: reason.to_string().into(),
    }))
}

impl TestHub {
    /// Answers the connections by `answers`, one each in turn (the last one again and again). `well_known`: what
    /// `/.well-known/gasho-hub` answers (404 when None).
    pub async fn start(answers: Vec<Answer>, well_known: Option<String>) -> TestHub {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let seen: Arc<Mutex<Seen>> = Arc::default();
        let (tx, conns) = mpsc::unbounded_channel();
        let record = seen.clone();
        tokio::spawn(async move {
            let mut n = 0usize;
            while let Ok((mut s, _)) = l.accept().await {
                let Some((method, path)) = head(&mut s).await else {
                    continue;
                };
                record.lock().unwrap().paths.push(path.clone());
                match (method.as_str(), path.as_str()) {
                    ("POST", "/api/pair") => {
                        let body = read_body(&mut s).await;
                        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        record.lock().unwrap().pairs.push(v.clone());
                        let (status, answer) = if v["code"] == CODE && v["kind"] == "senju" {
                            (
                                "200 OK",
                                json!({ "deviceId": DEVICE_ID, "name": v["name"], "token": TOKEN }),
                            )
                        } else {
                            ("400 Bad Request", json!({ "error": "invalid or expired code" }))
                        };
                        let res = format!(
                            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                            answer.to_string().len()
                        );
                        let _ = s.write_all(res.as_bytes()).await;
                    }
                    ("GET", "/.well-known/gasho-hub") => match &well_known {
                        Some(b) => respond(s, "200 OK", b).await,
                        None => respond(s, "404 Not Found", r#"{"error":"not found"}"#).await,
                    },
                    ("GET", "/ws/senju") => {
                        let answer = answers[n.min(answers.len() - 1)].clone();
                        n += 1;
                        let tx = tx.clone();
                        let record = record.clone();
                        tokio::spawn(async move {
                            if matches!(answer, Answer::Unopened) {
                                let _kept = s;
                                return std::future::pending::<()>().await;
                            }
                            let Ok(mut ws) = tokio_tungstenite::accept_async(s).await else {
                                return;
                            };
                            let Ok(Some(Ok(Message::Text(t)))) = tokio::time::timeout(WAIT, ws.next()).await else {
                                return;
                            };
                            let hello: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                            record.lock().unwrap().hellos.push(hello.clone());
                            match answer {
                                Answer::Unopened => unreachable!("its WebSocket was opened"),
                                Answer::Unwelcomed => while let Some(Ok(_)) = ws.next().await {},
                                Answer::Close(code, reason) => {
                                    let _ = ws.send(close_frame(code, reason)).await;
                                    while let Some(Ok(_)) = ws.next().await {}
                                }
                                Answer::Welcome => {
                                    if hello["type"] != "hello"
                                        || hello["deviceId"] != DEVICE_ID
                                        || hello["token"] != TOKEN
                                    {
                                        let _ = ws.send(close_frame(4001, "invalid credentials")).await;
                                        return;
                                    }
                                    let _ = ws.send(Message::text(r#"{"type":"welcome"}"#)).await;
                                    let _ = tx.send(Senju {
                                        hello,
                                        ws,
                                        pending: Vec::new(),
                                    });
                                }
                            }
                        });
                    }
                    _ => respond(s, "404 Not Found", r#"{"error":"not found"}"#).await,
                }
            }
        });
        TestHub { url, seen, conns }
    }

    /// The next gasho-senju it welcomed.
    pub async fn next(&mut self) -> Senju {
        tokio::time::timeout(WAIT, self.conns.recv())
            .await
            .expect("a gasho-senju connects")
            .expect("the fake Gasho server runs")
    }

    pub fn pairs(&self) -> Vec<Value> {
        self.seen.lock().unwrap().pairs.clone()
    }

    pub fn hellos(&self) -> Vec<Value> {
        self.seen.lock().unwrap().hellos.clone()
    }

    pub fn paths(&self) -> Vec<String> {
        self.seen.lock().unwrap().paths.clone()
    }

    /// Waits until `f` holds of it.
    pub async fn until(&self, what: &str, f: impl Fn(&TestHub) -> bool) {
        for _ in 0..600 {
            if f(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("timed out waiting for {what}");
    }
}

impl Senju {
    /// The next message it sent.
    pub async fn recv(&mut self) -> Value {
        if !self.pending.is_empty() {
            return self.pending.remove(0);
        }
        self.recv_frame().await
    }

    /// The next message of `kind` it sent; the others before it are kept for `recv`.
    pub async fn recv_kind(&mut self, kind: &str) -> Value {
        if let Some(i) = self.pending.iter().position(|m| m["type"] == kind) {
            return self.pending.remove(i);
        }
        let mut skipped = Vec::new();
        loop {
            let m = self.recv_frame().await;
            if m["type"] == kind {
                self.pending.extend(skipped);
                return m;
            }
            skipped.push(m);
        }
    }

    async fn recv_frame(&mut self) -> Value {
        loop {
            let frame = tokio::time::timeout(WAIT, self.ws.next())
                .await
                .expect("gasho-senju sends something")
                .expect("the connection is open")
                .expect("a frame");
            if let Message::Text(t) = frame {
                return serde_json::from_str(&t).expect("JSON");
            }
        }
    }

    /// What it sent and the test has not read yet.
    pub fn received(&self) -> &[Value] {
        &self.pending
    }

    /// The next status it sent.
    pub async fn status(&mut self) -> Value {
        self.recv_kind("status").await
    }

    /// The statuses it sent until one that `f` holds of; that one.
    pub async fn status_until(&mut self, f: impl Fn(&Value) -> bool) -> Value {
        loop {
            let s = self.status().await;
            if f(&s) {
                return s;
            }
        }
    }

    pub async fn send(&mut self, v: Value) {
        self.ws.send(Message::text(v.to_string())).await.expect("sent");
    }

    pub async fn send_text(&mut self, t: &str) {
        self.ws.send(Message::text(t.to_string())).await.expect("sent");
    }

    /// Pings it, as the Gasho server does every 30 seconds, and waits for its pong.
    pub async fn ping(&mut self) {
        self.ws.send(Message::Ping(Default::default())).await.expect("sent");
        loop {
            let frame = tokio::time::timeout(WAIT, self.ws.next())
                .await
                .expect("gasho-senju answers the ping")
                .expect("the connection is open")
                .expect("a frame");
            match frame {
                Message::Pong(_) => return,
                Message::Text(t) => self.pending.push(serde_json::from_str(&t).expect("JSON")),
                _ => {}
            }
        }
    }

    /// Sends an update to `version` (as the Gasho server does when the app asks), and waits for its answer: the
    /// `update.result`.
    pub async fn update(&mut self, id: &str, version: &str) -> Value {
        self.send(json!({ "type": "update", "requestId": id, "version": version }))
            .await;
        loop {
            let m = self.recv_kind("update.result").await;
            if m["requestId"] == id {
                return m;
            }
        }
    }

    /// Sends a command (as a session's) without waiting for its answer (`result` reads it).
    pub async fn ask(&mut self, id: &str, command: Value) {
        self.send(json!({
            "type": "screen.request",
            "requestId": id,
            "session": { "machine": "m1", "sessionId": "s1", "name": "a session" },
            "command": command,
        }))
        .await;
    }

    /// Sends a command (as a session's) and waits for its answer: the `result`.
    pub async fn request(&mut self, id: &str, command: Value) -> Value {
        self.send(json!({
            "type": "screen.request",
            "requestId": id,
            "session": { "machine": "m1", "sessionId": "s1", "name": "a session" },
            "command": command,
        }))
        .await;
        self.result(id).await
    }

    /// The answer to request `id`: its `result`.
    pub async fn result(&mut self, id: &str) -> Value {
        if let Some(i) = self
            .pending
            .iter()
            .position(|m| m["type"] == "screen.result" && m["requestId"] == id)
        {
            return self.pending.remove(i)["result"].clone();
        }
        loop {
            let m = self.recv_frame().await;
            if m["type"] == "screen.result" && m["requestId"] == id {
                return m["result"].clone();
            }
            self.pending.push(m);
        }
    }

    pub async fn close(&mut self, code: u16, reason: &str) {
        let _ = self.ws.send(close_frame(code, reason)).await;
    }

    /// Whether it closed the connection (or it dropped) within `within`.
    pub async fn closed_within(&mut self, within: Duration) -> bool {
        let end = tokio::time::Instant::now() + within;
        loop {
            match tokio::time::timeout_at(end, self.ws.next()).await {
                Err(_) => return false,
                Ok(None) | Ok(Some(Err(_))) | Ok(Some(Ok(Message::Close(_)))) => return true,
                Ok(Some(Ok(Message::Text(t)))) => {
                    if let Ok(v) = serde_json::from_str(&t) {
                        self.pending.push(v);
                    }
                }
                Ok(Some(Ok(_))) => {}
            }
        }
    }
}

/// The SHA-256 of `bytes`, in hex, as `manifest.json` says it.
pub fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The `manifest.json` of a release of `version` with one archive, `file`, for `platform` (scripts/pack.ts).
pub fn manifest(version: &str, platform: &str, file: &str, archive: &[u8]) -> String {
    json!({
        "version": version,
        "platforms": { platform: { "file": file, "sha256": sha256(archive), "size": archive.len() } },
    })
    .to_string()
}

/// A .tar.gz with one file at its top, as the release's of Linux has gasho-senju.
pub fn tar_gz(name: &str, data: &[u8], mode: u32) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(mode);
    header.set_entry_type(tar::EntryType::Regular);
    tar.append_data(&mut header, name, data).expect("a file is added");
    tar.into_inner().expect("the tar ends").finish().expect("the gzip ends")
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A .zip with one file at its top (stored, not deflated), as the release's of Windows has gasho-senju.exe.
pub fn zip(name: &str, data: &[u8]) -> Vec<u8> {
    let (crc, size, name_len) = (crc32(data), data.len() as u32, name.len() as u16);
    // What the local header and the central directory's entry share: the version needed … the name's length.
    let mut shared = Vec::new();
    shared.extend_from_slice(&10u16.to_le_bytes()); // version needed: 1.0 (stored)
    shared.extend_from_slice(&0x0800u16.to_le_bytes()); // the name is UTF-8
    shared.extend_from_slice(&0u16.to_le_bytes()); // stored
    shared.extend_from_slice(&0u16.to_le_bytes()); // time
    shared.extend_from_slice(&0x0021u16.to_le_bytes()); // date: 1980-01-01
    shared.extend_from_slice(&crc.to_le_bytes());
    shared.extend_from_slice(&size.to_le_bytes());
    shared.extend_from_slice(&size.to_le_bytes());
    shared.extend_from_slice(&name_len.to_le_bytes());
    shared.extend_from_slice(&0u16.to_le_bytes()); // extra

    let mut out = Vec::new();
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&shared);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(data);
    let directory = out.len() as u32;
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    out.extend_from_slice(&((3u16 << 8) | 10).to_le_bytes()); // made by Unix: the external attributes carry the mode
    out.extend_from_slice(&shared);
    out.extend_from_slice(&0u16.to_le_bytes()); // comment
    out.extend_from_slice(&0u16.to_le_bytes()); // disk
    out.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
    out.extend_from_slice(&((0o100755u32) << 16).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // where the local header is
    out.extend_from_slice(name.as_bytes());
    let directory_len = out.len() as u32 - directory;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&directory_len.to_le_bytes());
    out.extend_from_slice(&directory.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// A fake place of gasho-senju's releases, as gasho.4rtofl.org/senju: it answers the files it was given by their path
/// (`/<version>/manifest.json`, `/<version>/<archive>`), and 404 for anything else.
pub struct Releases {
    /// http://127.0.0.1:<port>: what GASHO_SENJU_RELEASES is given.
    pub url: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Releases {
    /// Answers `files`: each a path (`/1.2.3/manifest.json`) and what is there.
    pub async fn start(files: Vec<(String, Vec<u8>)>) -> Releases {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let record = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let Some((method, path)) = head(&mut s).await else {
                    continue;
                };
                record.lock().unwrap().push(path.clone());
                match files.iter().find(|(p, _)| method == "GET" && *p == path) {
                    Some((_, body)) => respond_with(s, "200 OK", "application/octet-stream", body).await,
                    None => respond(s, "404 Not Found", r#"{"error":"not found"}"#).await,
                }
            }
        });
        Releases { url, asked }
    }

    /// A place with one release: `version`, whose archive for `platform` is `file`.
    pub async fn with(version: &str, platform: &str, file: &str, archive: Vec<u8>) -> Releases {
        Releases::start(release(version, platform, file, archive)).await
    }

    /// The paths it was asked for, in order.
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// The files of a release for [`Releases::start`]: the manifest of `version`, and its archive `file` for `platform`.
pub fn release(version: &str, platform: &str, file: &str, archive: Vec<u8>) -> Vec<(String, Vec<u8>)> {
    vec![
        (
            format!("/{version}/manifest.json"),
            manifest(version, platform, file, &archive).into_bytes(),
        ),
        (format!("/{version}/{file}"), archive),
    ]
}

/// `data`, compressed by gzip.
pub fn gz(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(data).unwrap();
    gz.finish().unwrap()
}

/// Puts what is not of a run's log into its folder `dir`, each with `secret` in it: the record of the commands, files
/// that are named almost as the log's own, and links to the record that are named as they are. The lines are such as the
/// log has, so that a reader that takes the wrong file gives them: only its name tells that it is not the log's.
pub fn strangers_in(dir: &std::path::Path, secret: &str) {
    let line = json!({ "at": "2026-01-02T12:30:00.000Z", "level": "error", "from": "hub", "text": secret });
    let lines = format!("{line}\n{line}\n");
    for name in [
        "senju.jsonl",
        "senju.jsonl.1",
        "senju.jsonl.lock",
        "20260102-007",
        "20260102-007.json",
        "20260102-007.jsonl.1",
        "20260102-007.jsonl.bak",
        "20260102-07.jsonl",
        "senju-20260102-007.jsonl",
    ] {
        std::fs::write(dir.join(name), &lines).unwrap();
    }
    for name in ["senju.jsonl.gz", "20260102-007.jsonl.gz.1"] {
        std::fs::write(dir.join(name), gz(lines.as_bytes())).unwrap();
    }
    // A record as gasho-senju writes it, under a name of the log's own: the person says where the record is kept.
    let record = json!({ "at": 1, "kind": "command", "level": "info", "from": "hub", "text": secret,
        "command": { "type": "key", "key": secret } });
    std::fs::write(dir.join("20260102-007.jsonl"), format!("{record}\n{record}\n")).unwrap();
    for (to, name) in [
        ("senju.jsonl", "20260102-008.jsonl"),
        ("senju.jsonl.gz", "20260102-009.jsonl.gz"),
    ] {
        link(&dir.join(to), &dir.join(name));
    }
}

#[cfg(unix)]
fn link(to: &std::path::Path, at: &std::path::Path) {
    std::os::unix::fs::symlink(to, at).unwrap();
}

/// Windows lets only some make one: who may not has the test without.
#[cfg(windows)]
fn link(to: &std::path::Path, at: &std::path::Path) {
    const PRIVILEGE_NOT_HELD: i32 = 1314;
    match std::os::windows::fs::symlink_file(to, at) {
        Err(e) if e.raw_os_error() == Some(PRIVILEGE_NOT_HELD) => eprintln!("no link is made here: {e}"),
        made => made.unwrap(),
    }
}
