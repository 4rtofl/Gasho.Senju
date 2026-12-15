// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

use std::sync::Mutex;
use std::time::Duration;

use gasho_protocol::SenjuPlatform;
use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, TOKEN, TestHub};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;
use crate::credentials::{load_credentials, register, save_credentials};
use crate::image::Frame;
use crate::keys::Key;
use crate::platform::{Button, Display, Events, Failure, Platform};
use crate::record::Record;
use crate::senju::{Options, Senju};

/// A desktop of one small screen that does whatever it is told.
struct Small {
    _events: Mutex<Option<Events>>,
}

type R<T> = crate::platform::Result<T>;

impl Platform for Small {
    fn platform(&self) -> SenjuPlatform {
        SenjuPlatform::X11
    }
    fn displays(&self) -> R<Vec<Display>> {
        Ok(vec![Display {
            id: "0".into(),
            name: None,
            primary: true,
            x: 0,
            y: 0,
            width: 64,
            height: 48,
            scale: None,
        }])
    }
    fn capture(&self, _: &Display) -> R<Frame> {
        Ok(Frame::filled(64, 48, [1, 2, 3]))
    }
    fn move_to(&self, _: i32, _: i32) -> R<()> {
        Ok(())
    }
    fn button(&self, _: Button, _: bool) -> R<()> {
        Ok(())
    }
    fn wheel(&self, _: i32, _: i32) -> R<()> {
        Ok(())
    }
    fn key(&self, _: &Key, _: bool) -> R<()> {
        Ok(())
    }
    fn type_text(&self, _: &str, _: &dyn Fn() -> bool) -> R<()> {
        Err(Failure::Failed("not here".into()))
    }
    fn typing_time(&self, _: &str) -> Duration {
        Duration::ZERO
    }
}

fn senju() -> Arc<Senju> {
    Senju::start(
        |events| {
            Ok(Small {
                _events: Mutex::new(Some(events)),
            })
        },
        Options {
            settle_first: Duration::from_millis(1),
            settle_step: Duration::from_millis(1),
            settle_max: Duration::from_millis(20),
            ..Options::default()
        },
        Record::none(),
    )
    .unwrap()
}

fn fast() -> Backoff {
    Backoff {
        first: Duration::from_millis(50),
        max: Duration::from_millis(200),
        disabled_first: Duration::from_millis(400),
        disabled_max: Duration::from_millis(800),
    }
}

fn creds(server: &str) -> Credentials {
    Credentials {
        server: server.to_string(),
        device_id: DEVICE_ID.into(),
        token: TOKEN.into(),
        name: "desk".into(),
    }
}

fn connect(s: &Arc<Senju>, server: &str, file: Option<PathBuf>) -> tokio::task::JoinHandle<End> {
    tokio::spawn(run(
        s.clone(),
        Connect {
            credentials: creds(server),
            file,
            backoff: fast(),
        },
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn registering_exchanges_the_code_for_the_devices_token() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let url = hub.url.clone();
    let c = tokio::task::spawn_blocking(move || register(&format!("{url}/some/page"), CODE, "desk"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(c, creds(&hub.url));
    assert_eq!(
        hub.pairs(),
        vec![json!({ "code": CODE, "kind": "senju", "name": "desk" })]
    );
    let url = hub.url.clone();
    let wrong = tokio::task::spawn_blocking(move || register(&url, "WXYZ-0000", "desk"))
        .await
        .unwrap();
    assert_eq!(wrong.unwrap_err(), "registration failed (400): invalid or expired code");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_says_hello_tells_its_state_and_answers_commands() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let s = senju();
    let _run = connect(&s, &hub.url, None);
    let mut conn = hub.next().await;
    assert_eq!(
        conn.hello,
        json!({ "type": "hello", "deviceId": DEVICE_ID, "token": TOKEN, "senjuVersion": crate::VERSION, "platform": "x11" })
    );
    let status = conn.status().await;
    assert_eq!(
        status,
        json!({ "type": "status", "stopped": false, "screens": [{ "id": "0", "primary": true, "width": 64, "height": 48 }] })
    );

    let r = conn.request("r1", json!({ "type": "screenshot" })).await;
    assert_eq!(r["image"]["width"], 64);
    assert_eq!(r["image"]["mime"], "image/png");
    assert!(r.get("refused").is_none());

    // A command with a field it does not know is answered by its requestId, not done.
    conn.send(json!({
        "type": "screen.request",
        "requestId": "r2",
        "session": { "machine": "m1", "sessionId": "s1" },
        "command": { "type": "click", "x": 1, "y": 1, "pressure": 1 },
    }))
    .await;
    let r = conn.result("r2").await;
    assert_eq!(r["refused"]["kind"], "unsupported");
    // As is one it cannot do.
    let r = conn.request("r3", json!({ "type": "type_text", "text": "a" })).await;
    assert_eq!(r["refused"]["kind"], "failed");

    // A message of a type it does not know, or that is no JSON, changes nothing.
    conn.send_text(r#"{"type":"something.new"}"#).await;
    conn.send_text("{oops").await;

    // The stop switch: the Gasho server is told, and every command is refused.
    s.stop("試験");
    let status = conn.status_until(|s| s["stopped"] == true).await;
    assert_eq!(status["screens"][0]["id"], "0");
    let r = conn.request("r4", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "stopped");
    s.resume();
    conn.status_until(|s| s["stopped"] == false).await;
    let r = conn.request("r5", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn it_connects_again_when_the_connection_drops() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let s = senju();
    let _run = connect(&s, &hub.url, None);
    let mut first = hub.next().await;
    first.status().await;
    first.close(1001, "going away").await;
    let mut second = hub.next().await;
    second.status().await;
    let r = second.request("r1", json!({ "type": "screenshot" })).await;
    assert_eq!(r["image"]["height"], 48);
    assert_eq!(hub.hellos().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_registration_not_known_or_taken_by_another_stops_connecting() {
    let hub = TestHub::start(vec![Answer::Close(4001, "invalid credentials")], None).await;
    let s = senju();
    let end = tokio::time::timeout(Duration::from_secs(10), connect(&s, &hub.url, None))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(end, End::Rejected("invalid credentials".into()));
    assert_eq!(hub.hellos().len(), 1);

    let hub = TestHub::start(vec![Answer::Close(4002, "replaced")], None).await;
    let end = tokio::time::timeout(Duration::from_secs(10), connect(&s, &hub.url, None))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(end, End::Replaced("replaced".into()));
    assert_eq!(hub.hellos().len(), 1);

    // A token the Gasho server does not know.
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let mut wrong = creds(&hub.url);
    wrong.token = "stolen".into();
    let end = tokio::time::timeout(
        Duration::from_secs(10),
        run(
            s.clone(),
            Connect {
                credentials: wrong,
                file: None,
                backoff: fast(),
            },
        ),
    )
    .await
    .unwrap();
    assert!(matches!(end, End::Rejected(_)));
}

#[tokio::test(flavor = "multi_thread")]
async fn while_the_beta_feature_is_off_it_tries_again_seldom() {
    let mut hub = TestHub::start(
        vec![
            Answer::Close(4003, "the Beta feature senju is disabled"),
            Answer::Close(4003, "the Beta feature senju is disabled"),
            Answer::Welcome,
        ],
        None,
    )
    .await;
    let s = senju();
    let started = tokio::time::Instant::now();
    let _run = connect(&s, &hub.url, None);
    let mut conn = hub.next().await;
    // 400 ms, then 800 ms: not the 50 ms of a connection that dropped.
    assert!(
        started.elapsed() >= Duration::from_millis(1100),
        "{:?}",
        started.elapsed()
    );
    conn.status().await;
    assert_eq!(hub.hellos().len(), 3);
}

/// A gasho-web that took over the Gasho server's port: only `/.well-known/gasho-hub` answers, with where it went.
async fn fake_web(hub: String) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let mut req = Vec::new();
            let mut buf = [0u8; 1024];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => req.extend_from_slice(&buf[..n]),
                }
            }
            let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
            let (status, body) = if line.starts_with("GET /.well-known/gasho-hub ") {
                ("200 OK", format!(r#"{{"hub":"{hub}"}}"#))
            } else {
                ("404 Not Found", r#"{"error":"this is gasho-web"}"#.to_string())
            };
            let res = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(res.as_bytes()).await;
        }
    });
    base
}

#[tokio::test(flavor = "multi_thread")]
async fn where_gasho_web_answers_it_follows_the_gasho_server_and_keeps_its_url() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let web = fake_web(hub.url.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("senju.json");
    save_credentials(&file, &creds(&web)).unwrap();
    let s = senju();
    let _run = connect(&s, &web, Some(file.clone()));
    let mut conn = hub.next().await;
    conn.status().await;
    assert_eq!(load_credentials(&file).unwrap().server, hub.url);
    assert_eq!(load_credentials(&file).unwrap().token, TOKEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_of_a_connection_that_dropped_is_not_done_on_the_next() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let s = senju();
    let _run = connect(&s, &hub.url, None);
    let mut first = hub.next().await;
    first.status().await;
    // Several commands queued, and the connection gone before they are done.
    for i in 0..20 {
        first
            .send(json!({
                "type": "screen.request",
                "requestId": format!("old{i}"),
                "session": { "machine": "m1", "sessionId": "s1" },
                "command": { "type": "move", "x": 1, "y": 1 },
            }))
            .await;
    }
    first.close(1001, "going away").await;
    let mut second = hub.next().await;
    second.status().await;
    let r = second.request("new", json!({ "type": "screenshot" })).await;
    assert!(r.get("image").is_some());
    // Nothing of the connection before came on this one.
    assert!(!second.closed_within(Duration::from_millis(300)).await);
    let old: Vec<_> = second
        .received()
        .iter()
        .filter(|m| m["requestId"].as_str().is_some_and(|id| id.starts_with("old")))
        .cloned()
        .collect();
    assert_eq!(old, Vec::<serde_json::Value>::new());
}
