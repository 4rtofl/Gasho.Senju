// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use base64::Engine;
use gasho_protocol::SenjuPlatform;
use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, TOKEN, TestHub};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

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
    waits: Arc<Waits>,
    screen: Arc<Mutex<Frame>>,
}

/// What the desktop waits for the person for, and how many times it was asked.
#[derive(Default)]
struct Waits {
    what: Mutex<Option<String>>,
    asked: AtomicUsize,
}

impl Waits {
    fn set(&self, what: Option<&str>) {
        *self.what.lock().unwrap() = what.map(str::to_string);
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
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
        Ok(self.screen.lock().unwrap().clone())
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
    fn needs_human(&self) -> Option<String> {
        self.waits.asked.fetch_add(1, Ordering::SeqCst);
        self.waits.what.lock().unwrap().clone()
    }
}

fn senju() -> Arc<Senju> {
    senju_with(Record::none())
}

fn senju_with(record: Record) -> Arc<Senju> {
    senju_on(Arc::default(), record)
}

fn senju_on(waits: Arc<Waits>, record: Record) -> Arc<Senju> {
    senju_made(waits, record, quick())
}

fn quick() -> Options {
    Options {
        settle_first: Duration::from_millis(1),
        settle_step: Duration::from_millis(1),
        settle_max: Duration::from_millis(20),
        ..Options::default()
    }
}

fn senju_made(waits: Arc<Waits>, record: Record, options: Options) -> Arc<Senju> {
    senju_showing(screen([1, 2, 3]), waits, record, options)
}

/// The small screen, all of one colour.
fn screen(rgb: [u8; 3]) -> Arc<Mutex<Frame>> {
    Arc::new(Mutex::new(Frame::filled(64, 48, rgb)))
}

fn senju_showing(screen: Arc<Mutex<Frame>>, waits: Arc<Waits>, record: Record, options: Options) -> Arc<Senju> {
    Senju::start(
        |events| {
            Ok(Small {
                _events: Mutex::new(Some(events)),
                waits,
                screen,
            })
        },
        options,
        record,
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
async fn a_command_that_waited_for_the_one_before_past_the_budget_is_not_done() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    // An operation takes 1.5 s to settle: three times the budget.
    let options = Options {
        settle_first: Duration::from_millis(1500),
        budget: Duration::from_millis(500),
        ..quick()
    };
    let s = senju_made(Arc::default(), Record::none(), options);
    let _run = connect(&s, &hub.url, None);
    let mut conn = hub.next().await;
    conn.status().await;
    for id in ["slow", "late"] {
        conn.send(json!({
            "type": "screen.request",
            "requestId": id,
            "session": { "machine": "m1", "sessionId": "s1" },
            "command": { "type": "move", "x": 1, "y": 1 },
        }))
        .await;
    }
    let r = conn.result("slow").await;
    assert!(r.get("refused").is_none(), "{r}");
    let r = conn.result("late").await;
    assert_eq!(r["refused"]["kind"], "failed", "{r}");
    assert!(
        r["refused"]["reason"].as_str().unwrap().contains("行っていません"),
        "{r}"
    );
    // One that came after them did not wait: it is done.
    let r = conn
        .request("next", json!({ "type": "move", "x": 1, "y": 1, "screenshot": false }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
}

#[test]
fn a_command_that_waited_past_the_budget_while_the_machine_slept_is_not_done() {
    let s = senju();
    // `Instant` stood still while the machine slept: only the date tells how long ago the command came.
    let refusal = |date: SystemTime| {
        let came = Came {
            at: std::time::Instant::now(),
            date,
        };
        let session = ScreenSession {
            machine: "m1".into(),
            session_id: "s1".into(),
            name: None,
        };
        let command = json!({ "type": "move", "x": 1, "y": 1, "screenshot": false });
        let command = serde_json::from_value(command).unwrap();
        let (_, m, _) = do_request(&s, (1, "r1".into(), session, command, came));
        let SenjuToHub::ScreenResult { result, .. } = m else {
            panic!("{m:?}")
        };
        result.refused
    };
    let now = SystemTime::now();
    let refused = refusal(now - quick().budget).expect("it is not done");
    assert_eq!(refused.kind, ScreenRefusalKind::Failed);
    assert!(refused.reason.contains("行っていません"), "{}", refused.reason);
    assert_eq!(refusal(now - quick().budget / 2), None);
    // The date was set back after it came.
    assert_eq!(refusal(now + Duration::from_secs(3600)), None);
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

/// Moves tokio's clock on by `d`. It runs again at once: left paused, it would run ahead of the sockets.
async fn time_passes(d: Duration) {
    tokio::time::pause();
    tokio::time::advance(d).await;
    tokio::time::resume();
}

#[tokio::test(flavor = "multi_thread")]
async fn once_the_person_is_done_the_gasho_server_is_told_without_a_command() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let waits = Arc::<Waits>::default();
    let s = senju_on(waits.clone(), Record::none());
    let _run = connect(&s, &hub.url, None);
    let mut conn = hub.next().await;
    conn.status().await;

    waits.set(Some("画面がロックされています。"));
    let r = conn.request("r1", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "needsHuman", "{r}");
    conn.status_until(|s| s["needsHuman"] == "画面がロックされています。")
        .await;

    // The Gasho server sends no command while it is told so.
    waits.set(None);
    conn.status_until(|s| s.get("needsHuman").is_none()).await;
    let r = conn.request("r2", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
}

#[tokio::test]
async fn the_desktop_is_asked_again_only_while_it_waits_for_the_person() {
    /// Longer than the desktop is left alone between two questions, several times.
    async fn a_while() {
        for _ in 0..5 {
            time_passes(Duration::from_secs(3)).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let waits = Arc::<Waits>::default();
    let s = senju_on(waits.clone(), Record::none());
    let _run = connect(&s, &hub.url, None);
    let mut conn = hub.next().await;
    conn.status().await;
    a_while().await;
    assert_eq!(waits.asked(), 0);

    waits.set(Some("画面がロックされています。"));
    conn.request("r1", json!({ "type": "screenshot" })).await;
    conn.status_until(|s| s.get("needsHuman").is_some()).await;
    assert_eq!(waits.asked(), 1);
    a_while().await;
    assert!(waits.asked() > 2, "{}", waits.asked());

    waits.set(None);
    conn.status_until(|s| s.get("needsHuman").is_none()).await;
    let asked = waits.asked();
    a_while().await;
    assert_eq!(waits.asked(), asked);
}

#[tokio::test]
async fn a_gasho_server_that_falls_silent_is_connected_to_again() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let s = senju();
    let _run = connect(&s, &hub.url, None);
    let mut first = hub.next().await;
    first.status().await;

    time_passes(Duration::from_secs(90)).await;
    let mut second = hub.next().await;
    second.status().await;
    let r = second.request("r1", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
}

#[tokio::test]
async fn a_gasho_server_that_falls_silent_while_an_answer_is_sent_to_it_is_connected_to_again() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let waits = Arc::<Waits>::default();
    let s = senju_on(waits.clone(), Record::none());
    let _run = connect(&s, &hub.url, None);
    let mut first = hub.next().await;
    first.status().await;

    // The answer has the requestId, more than the sockets hold: the rest waits for the Gasho server to read.
    first
        .send(json!({
            "type": "screen.request",
            "requestId": "r".repeat(12 << 20),
            "session": { "machine": "m1", "sessionId": "s1" },
            "command": { "type": "move", "x": 1, "y": 1, "screenshot": false },
        }))
        .await;
    until("the command", || (waits.asked() > 0).then_some(())).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    time_passes(Duration::from_secs(90)).await;
    let mut second = hub.next().await;
    second.status().await;
}

#[tokio::test]
async fn a_gasho_server_that_only_pings_is_kept() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let s = senju();
    let _run = connect(&s, &hub.url, None);
    let mut conn = hub.next().await;
    conn.status().await;
    // The Gasho server pings every 30 seconds; the last one comes after two that were missed.
    for wait in [30, 30, 30, 30, 85] {
        time_passes(Duration::from_secs(wait)).await;
        conn.ping().await;
    }
    let r = conn.request("r1", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    assert_eq!(hub.hellos().len(), 1);
}

#[tokio::test]
async fn a_gasho_server_that_does_not_open_the_connection_or_welcome_it_is_connected_to_again() {
    let answers = vec![Answer::Unopened, Answer::Unwelcomed, Answer::Welcome];
    let mut hub = TestHub::start(answers, None).await;
    let s = senju();
    let _run = connect(&s, &hub.url, None);
    hub.until("a connection, not opened", |h| !h.paths().is_empty()).await;
    time_passes(Duration::from_secs(30)).await;
    hub.until("a hello, not answered", |h| !h.hellos().is_empty()).await;
    time_passes(Duration::from_secs(30)).await;
    hub.next().await.status().await;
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

/// A server that answers `/.well-known/gasho-hub` with `head` (the status, and headers of its own) and `body`, and
/// nothing else: its URL, and how many times it was asked.
async fn well_known(head: String, body: String) -> (String, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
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
            let (head, body) = if line.starts_with("GET /.well-known/gasho-hub ") {
                count.fetch_add(1, Ordering::SeqCst);
                (head.as_str(), body.as_str())
            } else {
                ("404 Not Found", r#"{"error":"this is gasho-web"}"#)
            };
            let res = format!(
                "HTTP/1.1 {head}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(res.as_bytes()).await;
        }
    });
    (base, asked)
}

/// A gasho-web that took over the Gasho server's port: only `/.well-known/gasho-hub` answers, with where it went.
async fn says(hub: &str) -> (String, Arc<AtomicUsize>) {
    well_known("200 OK".into(), json!({ "hub": hub }).to_string()).await
}

/// One that sends whoever asks on to `url`'s `/.well-known/gasho-hub`.
async fn redirects(url: &str) -> (String, Arc<AtomicUsize>) {
    let head = format!("302 Found\r\nlocation: {url}/.well-known/gasho-hub");
    well_known(head, String::new()).await
}

async fn fake_web(hub: String) -> String {
    says(&hub).await.0
}

/// The key of `credentials::tests::CERTIFICATE` (PKCS #8 in DER), for the tests' own https server only.
const KEY: &str = "\
    MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgQwssDsfqOqcRw37gTxvJ6Lnb/U0sNKqEeaYhGOtweIyhRANCAATZ\
    SFpkBqNA2SY9z7uDvpqCxNuH2i+ELBJV6VUr+bW039heiVeykhras4t1RIUs9UhNiHw2SazSbhyO+evYnNz9";

/// An https door in front of `plain`, an http server of the test: its URL, and how many connections came to it.
async fn https(plain: &str) -> (String, Arc<AtomicUsize>) {
    let der = |s: &str| base64::engine::general_purpose::STANDARD.decode(s).unwrap();
    let certificate = CertificateDer::from(der(crate::credentials::tests::CERTIFICATE));
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der(KEY)));
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let to = plain.strip_prefix("http://").unwrap().to_string();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}", l.local_addr().unwrap());
    let came = Arc::new(AtomicUsize::new(0));
    let count = came.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            let (acceptor, to) = (acceptor.clone(), to.clone());
            tokio::spawn(async move {
                let Ok(mut s) = acceptor.accept(s).await else { return };
                let Ok(mut plain) = TcpStream::connect(&to).await else {
                    return;
                };
                let _ = tokio::io::copy_bidirectional(&mut s, &mut plain).await;
            });
        }
    });
    (url, came)
}

/// `url` (http://127.0.0.1:<port>) by another name of the same machine: another host, as URLs go.
fn by_name(url: &str) -> String {
    url.replace("127.0.0.1", "localhost")
}

/// Waits until `f` gives something.
async fn until<T>(what: &str, f: impl Fn() -> Option<T>) -> T {
    for _ in 0..1500 {
        if let Some(v) = f() {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for {what}");
}

/// The details of the events `what` in the record at `log`.
fn recorded(log: &Path, what: &str) -> Vec<String> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|l| l["event"] == what)
        .map(|l| l["detail"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Runs gasho-senju registered with `server`, which `asked` counts the questions of and which points to a URL that is
/// not to be followed, `hub`'s in the end: it stays with its registration, and tells the person (once) to register it
/// again. What it told.
async fn stays(server: &str, asked: &AtomicUsize, hub: &TestHub) -> String {
    let dir = tempfile::tempdir().unwrap();
    let (file, log) = (dir.path().join("senju.json"), dir.path().join("senju.jsonl"));
    save_credentials(&file, &creds(server)).unwrap();
    let s = senju_with(Record::at(log.clone()));
    let run = connect(&s, server, Some(file.clone()));
    let told = until("what it tells", || recorded(&log, "not followed").pop()).await;
    // It asks again each time it cannot connect, and still stays.
    let before = asked.load(Ordering::SeqCst);
    until("more questions", || {
        (asked.load(Ordering::SeqCst) >= before + 3).then_some(())
    })
    .await;
    run.abort();
    assert!(told.contains("register gasho-senju again"), "{told}");
    assert_eq!(recorded(&log, "not followed").len(), 1);
    assert_eq!(load_credentials(&file).unwrap(), creds(server));
    assert_eq!(hub.hellos(), Vec::<serde_json::Value>::new());
    told
}

/// Runs gasho-senju registered with `server`, which leads to `hub`: it follows and keeps the URL.
async fn follows(server: &str, hub: &mut TestHub) {
    let dir = tempfile::tempdir().unwrap();
    let (file, log) = (dir.path().join("senju.json"), dir.path().join("senju.jsonl"));
    save_credentials(&file, &creds(server)).unwrap();
    let s = senju_with(Record::at(log.clone()));
    let run = connect(&s, server, Some(file.clone()));
    let mut conn = hub.next().await;
    conn.status().await;
    run.abort();
    assert_eq!(load_credentials(&file).unwrap(), creds(&hub.url));
    assert_eq!(recorded(&log, "not followed"), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn to_another_host_it_does_not_go_but_tells_to_register_again() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let there = by_name(&hub.url);
    let (web, asked) = says(&there).await;
    let told = stays(&web, &asked, &hub).await;
    assert!(told.contains(&there), "{told}");
}

#[tokio::test(flavor = "multi_thread")]
async fn from_https_to_http_it_does_not_go_but_tells_to_register_again() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let (web, asked) = says(&hub.url).await;
    let (web, _) = https(&web).await;
    let told = stays(&web, &asked, &hub).await;
    assert!(told.contains(&hub.url), "{told}");
}

#[tokio::test(flavor = "multi_thread")]
async fn to_a_url_with_a_user_name_it_does_not_go_but_tells_to_register_again() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let (web, asked) = says(&hub.url.replace("http://", "http://user:pass@")).await;
    let told = stays(&web, &asked, &hub).await;
    assert!(!told.contains("pass"), "{told}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_to_another_host_is_not_followed() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let (there, reached) = says(&hub.url).await;
    let (web, asked) = redirects(&by_name(&there)).await;
    let told = stays(&web, &asked, &hub).await;
    assert!(told.contains(&by_name(&there)), "{told}");
    assert_eq!(reached.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_from_https_to_http_is_not_followed() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let (there, reached) = says(&hub.url).await;
    let (web, asked) = redirects(&there).await;
    let (web, _) = https(&web).await;
    let told = stays(&web, &asked, &hub).await;
    assert!(told.contains(&there), "{told}");
    assert_eq!(reached.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_to_another_port_or_to_https_of_the_same_host_is_followed() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let (there, _) = says(&hub.url).await;
    let (web, _) = redirects(&there).await;
    follows(&web, &mut hub).await;
    let (web, _) = redirects(&https(&there).await.0).await;
    follows(&web, &mut hub).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn from_http_to_https_of_the_same_host_it_goes() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let (there, came) = https(&hub.url).await;
    let (web, _) = says(&there).await;
    let dir = tempfile::tempdir().unwrap();
    let (file, log) = (dir.path().join("senju.json"), dir.path().join("senju.jsonl"));
    save_credentials(&file, &creds(&web)).unwrap();
    let s = senju_with(Record::at(log.clone()));
    let run = connect(&s, &web, Some(file.clone()));
    // It comes to the https door. It is not welcomed there (its WebSocket does not trust the test's certificate), so
    // the registration is left as it is.
    until("a connection to the https door", || {
        (came.load(Ordering::SeqCst) >= 2).then_some(())
    })
    .await;
    run.abort();
    assert_eq!(recorded(&log, "not followed"), Vec::<String>::new());
    assert_eq!(load_credentials(&file).unwrap(), creds(&web));
}

/// 0.0.0.0 is this machine to Linux's connect, though no loopback address: a Gasho server on another machine, to the
/// warning.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_plain_http_registration_is_warned_of_at_the_start_and_still_connects() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let elsewhere = hub.url.replace("127.0.0.1", "0.0.0.0");
    for (server, warned) in [(elsewhere, 1), (hub.url.clone(), 0)] {
        let dir = tempfile::tempdir().unwrap();
        let (file, log) = (dir.path().join("senju.json"), dir.path().join("senju.jsonl"));
        save_credentials(&file, &creds(&server)).unwrap();
        let s = senju_with(Record::at(log.clone()));
        let run = connect(&s, &server, Some(file.clone()));
        let mut conn = hub.next().await;
        conn.status().await;
        let r = conn.request("r1", json!({ "type": "screenshot" })).await;
        assert_eq!(r["image"]["width"], 64);
        run.abort();
        let told = recorded(&log, "plain http");
        assert_eq!(told.len(), warned, "{server}: {told:?}");
        assert!(told.iter().all(|t| t.contains("http://0.0.0.0")), "{told:?}");
        assert_eq!(load_credentials(&file).unwrap(), creds(&server));
    }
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

#[tokio::test(flavor = "multi_thread")]
async fn what_changed_is_not_clicked_when_the_connection_dropped_before_its_image_was_sent() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let (screen, waits) = (screen([1, 2, 3]), Arc::<Waits>::default());
    // An operation takes half a second to settle: the connection drops meanwhile.
    let options = Options {
        settle_first: Duration::from_millis(500),
        ..quick()
    };
    let s = senju_showing(screen.clone(), waits.clone(), Record::none(), options);
    let _run = connect(&s, &hub.url, None);
    let mut first = hub.next().await;
    first.status().await;
    let r = first.request("r1", json!({ "type": "screenshot" })).await;
    assert_eq!(r["image"]["width"], 64);
    let asked = waits.asked();
    first
        .send(json!({
            "type": "screen.request",
            "requestId": "r2",
            "session": { "machine": "m1", "sessionId": "s1" },
            "command": { "type": "move", "x": 1, "y": 1 },
        }))
        .await;
    until("the command", || (waits.asked() > asked).then_some(())).await;
    *screen.lock().unwrap() = Frame::filled(64, 48, [200, 200, 200]);
    first.close(1001, "going away").await;

    let mut second = hub.next().await;
    second.status().await;
    let click = json!({ "type": "click", "x": 30, "y": 20, "screenshot": false });
    let r = second.request("r3", click.clone()).await;
    assert_eq!(r["refused"]["kind"], "failed", "{r}");
    assert_eq!(r["image"]["width"], 64, "{r}");
    // That image was sent: the click goes.
    let r = second.request("r4", click).await;
    assert!(r.get("refused").is_none(), "{r}");
}
