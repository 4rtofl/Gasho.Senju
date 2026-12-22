// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! A fake Gasho server for gasho-senju's tests, on one port as the real one: `POST /api/pair` takes the code it gives
//! (`kind: "senju"` only) and answers a device's id and token, `/.well-known/gasho-hub` answers what the test says, and
//! `/ws/senju` takes a gasho-senju's WebSocket. Each connection is answered in turn as the test says: welcomed (and
//! handed to the test, which sends commands and reads what comes back), or closed with a code.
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

async fn respond(mut s: TcpStream, status: &str, body: &str) {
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
    let res = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(res.as_bytes()).await;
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
