// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use base64::Engine;
use gasho_protocol::SenjuPlatform;
use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, Releases, TOKEN, TestHub, manifest};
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
use crate::logs::Logs;
use crate::platform::{Button, Display, Events, Failure, Platform};
use crate::record::Record;
use crate::senju::{Options, Senju};
use crate::update::{Place, Updater};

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
            update: None,
            host: None,
            logs: Logs::off(),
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
        json!({ "type": "status", "stopped": false, "screens": [{ "id": "0", "primary": true, "width": 64, "height": 48 }], "canReadLogs": true })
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
                update: None,
                host: None,
                logs: Logs::off(),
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

// ---- The updates from Gasho (4rtofl/Gasho.Epic#1979) ----

/// Where a test's gasho-senju is installed: a folder of the test's. A release's archive stands for the program in it,
/// and what was put in place is the file `installed`.
struct Fake {
    dir: PathBuf,
    /// What the new program says its version is, or why it does not start on this machine.
    says: std::result::Result<String, String>,
    /// The new program does not say it until the test lets it: the update is under way meanwhile.
    held: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl Place for Fake {
    fn platform(&self) -> String {
        "test-os".into()
    }
    fn work(&self) -> PathBuf {
        self.dir.join("work")
    }
    fn unpack(&self, archive: &Path, into: &Path) -> std::result::Result<PathBuf, String> {
        let program = into.join("program");
        std::fs::copy(archive, &program).map_err(|e| e.to_string())?;
        Ok(program)
    }
    fn says(&self, _: &Path) -> std::result::Result<String, String> {
        let held = self.held.lock().unwrap().take();
        if let Some(held) = held {
            let _ = held.recv();
        }
        self.says.clone()
    }
    fn put(&self, unpacked: &Path) -> std::result::Result<(), String> {
        std::fs::copy(unpacked.join("program"), installed(&self.dir))
            .map(drop)
            .map_err(|e| e.to_string())
    }
    fn restart(&self, _: &[String]) -> std::result::Result<(), String> {
        Ok(())
    }
}

/// What an update put in place, in the folder of a [`Fake`].
fn installed(dir: &Path) -> PathBuf {
    dir.join("installed")
}

/// The archive of the release the tests publish, and its name.
const ARCHIVE: &[u8] = b"the gasho-senju of 9.9.9";
const FILE: &str = "gasho-senju-test-os.tar.gz";

/// A place of releases with 9.9.9 for the test's machine.
async fn published() -> Releases {
    Releases::with("9.9.9", "test-os", FILE, ARCHIVE.to_vec()).await
}

/// The updates of a gasho-senju of version 1.2.3 installed in `dir`, whose new program says `says`.
fn updates(dir: &Path, releases: &str, says: std::result::Result<&str, &str>) -> Arc<Updater> {
    updates_held(dir, releases, says, None)
}

fn updates_held(
    dir: &Path,
    releases: &str,
    says: std::result::Result<&str, &str>,
    held: Option<std::sync::mpsc::Receiver<()>>,
) -> Arc<Updater> {
    let place = Fake {
        dir: dir.to_path_buf(),
        says: says.map(str::to_string).map_err(str::to_string),
        held: Mutex::new(held),
    };
    Updater::new(Ok(Box::new(place)), releases, "1.2.3")
}

fn connect_updating(s: &Arc<Senju>, server: &str, update: Arc<Updater>) -> tokio::task::JoinHandle<End> {
    tokio::spawn(run(
        s.clone(),
        Connect {
            credentials: creds(server),
            file: None,
            backoff: fast(),
            update: Some(update),
            host: None,
            logs: Logs::off(),
        },
    ))
}

async fn ended(run: tokio::task::JoinHandle<End>) -> End {
    tokio::time::timeout(Duration::from_secs(30), run)
        .await
        .expect("gasho-senju ends")
        .unwrap()
}

/// The status that tells the update failed: its `update`.
async fn failed(conn: &mut gasho_senju_testhub::Senju) -> serde_json::Value {
    let status = conn.status_until(|s| s["update"].get("failed").is_some()).await;
    assert!(status["update"].get("progress").is_none(), "{status}");
    assert_eq!(status["update"]["canUpdate"], true, "{status}");
    status["update"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn status_tells_that_it_can_be_updated_from_gasho_where_it_can() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let releases = published().await;
    let dir = tempfile::tempdir().unwrap();
    let s = senju();
    let _run = connect_updating(
        &s,
        &hub.url,
        updates(dir.path(), &releases.url, Ok("gasho-senju 9.9.9")),
    );
    let mut conn = hub.next().await;
    let status = conn.status().await;
    assert_eq!(status["update"], json!({ "canUpdate": true }), "{status}");
    // The rest of the status is as it was.
    assert_eq!(status["stopped"], false);
    assert_eq!(status["screens"][0]["id"], "0");
    // Nothing was asked of the releases: it does not look for a new version by itself.
    assert_eq!(releases.asked(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn where_it_cannot_be_updated_from_gasho_status_tells_why_and_an_update_is_refused() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let releases = published().await;
    let why = "gasho-senju の入っているフォルダー（/opt/gasho）に書き込めないので、Gasho からは更新できません。";
    let s = senju();
    let update = Updater::new(Err(why.to_string()), &releases.url, "1.2.3");
    let _run = connect_updating(&s, &hub.url, update);
    let mut conn = hub.next().await;
    let status = conn.status().await;
    assert_eq!(
        status["update"],
        json!({ "canUpdate": false, "reason": why }),
        "{status}"
    );

    let r = conn.update("u1", "9.9.9").await;
    assert_eq!(
        r,
        json!({ "type": "update.result", "requestId": "u1", "ok": false, "error": why })
    );
    let status = conn.status().await;
    assert_eq!(
        status["update"],
        json!({ "canUpdate": false, "reason": why }),
        "{status}"
    );
    assert_eq!(releases.asked(), Vec::<String>::new());

    // A gasho-senju that is not told where it is installed refuses, too, and says nothing of updates.
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let _run = connect(&s, &hub.url, None);
    let mut conn = hub.next().await;
    assert!(conn.status().await.get("update").is_none());
    let r = conn.update("u2", "9.9.9").await;
    assert_eq!(r["ok"], false, "{r}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_is_answered_then_installed_and_put_in_place_and_gasho_senju_ends_to_start_again() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let releases = published().await;
    let dir = tempfile::tempdir().unwrap();
    let s = senju();
    let run = connect_updating(
        &s,
        &hub.url,
        updates(dir.path(), &releases.url, Ok("gasho-senju 9.9.9")),
    );
    let mut conn = hub.next().await;
    conn.status().await;

    conn.send(json!({ "type": "update", "requestId": "u1", "version": "9.9.9" }))
        .await;
    // It is answered first, then the steps come in the status, in order.
    let mut told = Vec::new();
    loop {
        let m = conn.recv().await;
        let step = m["update"]["progress"]["step"].as_str().map(str::to_string);
        if m["type"] == "update.result" {
            assert_eq!(m, json!({ "type": "update.result", "requestId": "u1", "ok": true }));
            told.push("result".to_string());
        } else if let Some(step) = step {
            assert_eq!(m["update"]["progress"]["version"], "9.9.9", "{m}");
            assert!(m["update"]["progress"]["at"].as_i64().unwrap() > 0, "{m}");
            assert!(m["update"].get("failed").is_none(), "{m}");
            if told.last() != Some(&step) {
                told.push(step.clone());
            }
            if step == "restart" {
                break;
            }
        }
    }
    assert_eq!(told, ["result", "install", "restart"]);

    // It ends for whoever runs it to start the new one, which is in its place by then.
    assert_eq!(ended(run).await, End::Updated("9.9.9".into()));
    assert_eq!(std::fs::read(installed(dir.path())).unwrap(), ARCHIVE);
    assert_eq!(
        releases.asked(),
        ["/9.9.9/manifest.json".to_string(), format!("/9.9.9/{FILE}")]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archive_whose_sha256_is_not_the_manifests_is_not_put_in_place() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    // The manifest tells of another archive of the same size than the one that is there.
    let other = b"another gasho-senju of 9.9".to_vec();
    assert_eq!(other.len(), ARCHIVE.len() + 2);
    let same_size = b"some other bytes of 9.9.9...".to_vec()[..ARCHIVE.len()].to_vec();
    let releases = Releases::start(vec![
        (
            "/9.9.9/manifest.json".into(),
            manifest("9.9.9", "test-os", FILE, &same_size).into_bytes(),
        ),
        (format!("/9.9.9/{FILE}"), ARCHIVE.to_vec()),
        // And one of another size.
        (
            "/9.9.8/manifest.json".into(),
            manifest("9.9.8", "test-os", FILE, &other).into_bytes(),
        ),
        (format!("/9.9.8/{FILE}"), ARCHIVE.to_vec()),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let s = senju();
    let _run = connect_updating(
        &s,
        &hub.url,
        updates(dir.path(), &releases.url, Ok("gasho-senju 9.9.9")),
    );
    let mut conn = hub.next().await;
    conn.status().await;

    let r = conn.update("u1", "9.9.9").await;
    assert_eq!(r["ok"], true, "{r}");
    let update = failed(&mut conn).await;
    assert_eq!(update["failed"]["version"], "9.9.9", "{update}");
    assert!(
        update["failed"]["error"].as_str().unwrap().contains("SHA-256"),
        "{update}"
    );
    assert!(update["failed"]["at"].as_i64().unwrap() > 0, "{update}");
    assert!(!installed(dir.path()).exists());
    assert!(!dir.path().join("work").exists(), "what it downloaded is gone");

    // The next update takes the failure away, and fails by itself.
    let r = conn.update("u2", "9.9.8").await;
    assert_eq!(r["ok"], true, "{r}");
    let status = conn.status().await;
    assert!(status["update"].get("failed").is_none(), "{status}");
    let update = failed(&mut conn).await;
    assert_eq!(update["failed"]["version"], "9.9.8", "{update}");
    assert!(!installed(dir.path()).exists());

    // It still answers commands.
    let r = conn.request("r1", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_that_cannot_be_downloaded_is_told_and_nothing_is_put_in_place() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    // 9.9.9 has a manifest, but its archive is not there; 9.9.8 is not published; 9.9.7 is of another machine only.
    let releases = Releases::start(vec![
        (
            "/9.9.9/manifest.json".into(),
            manifest("9.9.9", "test-os", FILE, ARCHIVE).into_bytes(),
        ),
        (
            "/9.9.7/manifest.json".into(),
            manifest("9.9.7", "another-os", FILE, ARCHIVE).into_bytes(),
        ),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let s = senju();
    let _run = connect_updating(
        &s,
        &hub.url,
        updates(dir.path(), &releases.url, Ok("gasho-senju 9.9.9")),
    );
    let mut conn = hub.next().await;
    conn.status().await;
    for (id, version, why) in [
        ("u1", "9.9.9", "404"),
        ("u2", "9.9.8", "404"),
        ("u3", "9.9.7", "test-os"),
    ] {
        let r = conn.update(id, version).await;
        assert_eq!(r["ok"], true, "{r}");
        let update = failed(&mut conn).await;
        assert_eq!(update["failed"]["version"], version, "{update}");
        assert!(update["failed"]["error"].as_str().unwrap().contains(why), "{update}");
        assert!(!installed(dir.path()).exists());
    }

    // The place of the releases does not answer at all.
    let gone = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let _run = connect_updating(&s, &hub.url, updates(dir.path(), &gone, Ok("gasho-senju 9.9.9")));
    let mut conn = hub.next().await;
    conn.status().await;
    let r = conn.update("u4", "9.9.9").await;
    assert_eq!(r["ok"], true, "{r}");
    let update = failed(&mut conn).await;
    assert!(
        update["failed"]["error"].as_str().unwrap().contains("落とせません"),
        "{update}"
    );
    assert!(!installed(dir.path()).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_version_an_older_one_and_what_is_no_version_are_refused_without_a_download() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let releases = published().await;
    let dir = tempfile::tempdir().unwrap();
    let s = senju();
    let _run = connect_updating(
        &s,
        &hub.url,
        updates(dir.path(), &releases.url, Ok("gasho-senju 9.9.9")),
    );
    let mut conn = hub.next().await;
    conn.status().await;
    // It runs 1.2.3.
    for (n, version) in [
        "1.2.3",
        "1.2.2",
        "0.9.9",
        "1.2",
        "v9.9.9",
        "9.9.9-beta",
        "9.9.9.1",
        "09.9.9",
        "../9.9.9",
        "9.9.9/../../x",
        "",
    ]
    .into_iter()
    .enumerate()
    {
        let r = conn.update(&format!("u{n}"), version).await;
        assert_eq!(r["ok"], false, "{version}: {r}");
        assert!(!r["error"].as_str().unwrap().is_empty(), "{version}: {r}");
        let status = conn.status().await;
        assert_eq!(status["update"], json!({ "canUpdate": true }), "{version}: {status}");
    }
    assert_eq!(releases.asked(), Vec::<String>::new());
    assert!(!installed(dir.path()).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_that_comes_while_one_is_under_way_is_refused() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let releases = published().await;
    let dir = tempfile::tempdir().unwrap();
    let s = senju();
    let (go_on, held) = std::sync::mpsc::channel();
    let update = updates_held(dir.path(), &releases.url, Ok("gasho-senju 9.9.9"), Some(held));
    let run = connect_updating(&s, &hub.url, update);
    let mut conn = hub.next().await;
    conn.status().await;

    let r = conn.update("u1", "9.9.9").await;
    assert_eq!(r["ok"], true, "{r}");
    conn.status_until(|s| s["update"]["progress"]["step"] == "install")
        .await;
    let r = conn.update("u2", "9.9.9").await;
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("途中"), "{r}");
    // The one under way is as it was, and goes on.
    let status = conn.status().await;
    assert_eq!(status["update"]["progress"]["step"], "install", "{status}");
    assert!(status["update"].get("failed").is_none(), "{status}");
    go_on.send(()).unwrap();
    assert_eq!(ended(run).await, End::Updated("9.9.9".into()));
    assert_eq!(std::fs::read(installed(dir.path())).unwrap(), ARCHIVE);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_that_does_not_start_here_or_is_another_version_is_not_put_in_place() {
    let releases = published().await;
    for says in [
        Err("新しい gasho-senju が、この機械で起動しません（exit status: 127）。何も変えていません。"),
        Ok("gasho-senju 9.9.8"),
        Ok(""),
    ] {
        let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
        let dir = tempfile::tempdir().unwrap();
        let s = senju();
        let _run = connect_updating(&s, &hub.url, updates(dir.path(), &releases.url, says));
        let mut conn = hub.next().await;
        conn.status().await;
        let r = conn.update("u1", "9.9.9").await;
        assert_eq!(r["ok"], true, "{r}");
        let update = failed(&mut conn).await;
        assert_eq!(update["failed"]["version"], "9.9.9", "{update}");
        let error = update["failed"]["error"].as_str().unwrap();
        match says {
            Err(why) => assert_eq!(error, why),
            Ok(said) => assert!(error.contains(&format!("「{said}」")), "{error}"),
        }
        assert!(!installed(dir.path()).exists());
        // It goes on as the version it was.
        let r = conn.request("r1", json!({ "type": "screenshot" })).await;
        assert!(r.get("refused").is_none(), "{r}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_commands_it_still_has_are_answered_before_it_starts_again() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let releases = published().await;
    let dir = tempfile::tempdir().unwrap();
    // An operation takes half a second to settle.
    let options = Options {
        settle_first: Duration::from_millis(500),
        ..quick()
    };
    let s = senju_made(Arc::default(), Record::none(), options);
    let (go_on, held) = std::sync::mpsc::channel();
    let update = updates_held(dir.path(), &releases.url, Ok("gasho-senju 9.9.9"), Some(held));
    let run = connect_updating(&s, &hub.url, update);
    let mut conn = hub.next().await;
    conn.status().await;
    let r = conn.update("u1", "9.9.9").await;
    assert_eq!(r["ok"], true, "{r}");

    // One command is being done and two wait for it when the update is ready.
    for id in ["doing", "waiting", "waiting too"] {
        conn.ask(id, json!({ "type": "move", "x": 1, "y": 1 })).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    go_on.send(()).unwrap();
    conn.status_until(|s| s["update"]["progress"]["step"] == "restart")
        .await;
    // One that comes after that is answered too, not left waiting.
    conn.ask("late", json!({ "type": "screenshot" })).await;

    // The one being done is done; the others are answered that they were not.
    let r = conn.result("doing").await;
    assert!(r.get("refused").is_none(), "{r}");
    for id in ["waiting", "waiting too", "late"] {
        let r = conn.result(id).await;
        assert_eq!(r["refused"]["kind"], "failed", "{id}: {r}");
        assert!(r["refused"]["reason"].as_str().unwrap().contains("更新"), "{id}: {r}");
    }
    // Only then does it end to start again.
    assert_eq!(ended(run).await, End::Updated("9.9.9".into()));
    assert_eq!(std::fs::read(installed(dir.path())).unwrap(), ARCHIVE);
}

/// The log is one for a process: the test runs itself again as one of its own.
#[tokio::test(flavor = "multi_thread")]
async fn why_the_gasho_server_cannot_be_connected_to_is_in_the_log() {
    const DIR: &str = "GASHO_SENJU_TEST_HUB_RUNLOG";
    let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) else {
        let dir = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "hub::tests::why_the_gasho_server_cannot_be_connected_to_is_in_the_log",
                "--exact",
            ])
            .env(DIR, dir.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        let lines = gasho_senju_testhub::runlog(dir.path());
        let whys: Vec<&str> = lines
            .iter()
            .filter(|l| l["level"] == "warn" && l["from"] == "hub")
            .map(|l| l["text"].as_str().unwrap())
            .filter(|t| t.starts_with("cannot connect to ws://127.0.0.1:"))
            .collect();
        // Nothing listens there; then what listens is no Gasho server. Each is said once, not at each of the tries.
        assert_eq!(whys.len(), 2, "{lines:?}");
        assert!(whys[0].contains("/ws/senju: IO error: "), "{whys:?}");
        assert!(whys[1].contains("HTTP error: 404"), "{whys:?}");
        return;
    };
    crate::runlog::start_with(crate::runlog::options(dir.clone()));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap();
    drop(l);
    let s = senju();
    let run = connect(&s, &format!("http://{at}"), None);
    // The first try has failed (on Windows a refusal takes its time), and some after it.
    let said = || {
        let lines = gasho_senju_testhub::runlog(&dir);
        lines
            .iter()
            .any(|l| l["text"].as_str().unwrap().starts_with("cannot connect"))
    };
    for _ in 0..400 {
        if said() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let l = TcpListener::bind(at).await.unwrap();
    for _ in 0..4 {
        let (mut s, _) = l.accept().await.unwrap();
        let mut asked = [0u8; 4096];
        let _ = s.read(&mut asked).await;
        let _ = s
            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .await;
        let _ = s.shutdown().await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    run.abort();
}

#[test]
fn a_reason_that_stays_is_said_the_first_time_and_every_tenth() {
    let mut u = Unconnected::default();
    let said: Vec<u32> = (0..25).filter_map(|_| u.again("refused")).collect();
    assert_eq!(said, [1, 10, 20]);
    assert_eq!(u.again("no answer"), Some(1));
    assert_eq!(u.again("refused"), Some(1));
}

/// A connection that takes nothing: each message fails, or (`None`) is never taken.
struct TakesNothing(Option<fn() -> WsError>);

impl Sink<Message> for TakesNothing {
    type Error = WsError;
    fn poll_ready(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), WsError>> {
        match self.0 {
            Some(e) => std::task::Poll::Ready(Err(e())),
            None => std::task::Poll::Pending,
        }
    }
    fn start_send(self: std::pin::Pin<&mut Self>, _: Message) -> Result<(), WsError> {
        unreachable!("it is never ready")
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), WsError>> {
        std::task::Poll::Pending
    }
    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), WsError>> {
        std::task::Poll::Pending
    }
}

#[tokio::test]
async fn a_message_that_does_not_go_tells_why_and_not_what_it_said() {
    let by = Instant::now() + Duration::from_millis(50);
    let fails: [fn() -> WsError; 2] = [
        || WsError::Io(std::io::ErrorKind::BrokenPipe.into()),
        || WsError::WriteBufferFull(Box::new(Message::text(TOKEN))),
    ];
    for (fail, said) in fails.into_iter().zip(["IO error: broken pipe", "buffer is full"]) {
        let mut broken = None;
        let sent = send(&mut TakesNothing(Some(fail)), format!("hello {TOKEN}"), by).await;
        assert!(lost(&mut broken, sent));
        let why = broken.unwrap();
        assert!(why.contains("could not send") && why.contains(said), "{why}");
        assert!(!why.contains(TOKEN), "{why}");
    }
    let mut broken = None;
    assert!(lost(
        &mut broken,
        send(&mut TakesNothing(None), format!("hello {TOKEN}"), by).await
    ));
    assert_eq!(broken.as_deref(), Some("could not send in time"));
    let mut broken = None;
    assert!(!lost(&mut broken, Ok(())));
    assert_eq!(broken, None);
}

/// The connection is cut as soon as it is open, or once gasho-senju is welcomed: whichever of reading and sending meets
/// it first, the record says why.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_cut_after_it_opened_is_told_with_why() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let s = senju_with(Record::at(path.clone()));
    let run = connect(&s, &url, None);
    let (tcp, _) = l.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    let _hello = ws.next().await.unwrap().unwrap();
    ws.send(Message::text(r#"{"type":"welcome"}"#)).await.unwrap();
    let _status = ws.next().await.unwrap().unwrap();
    // No goodbye: the socket is just closed.
    drop(ws);
    let mut said = String::new();
    for _ in 0..200 {
        said = std::fs::read_to_string(&path).unwrap_or_default();
        if said.contains("\"disconnected\"") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    run.abort();
    let line = said.lines().find(|l| l.contains("\"disconnected\"")).expect(&said);
    let line: serde_json::Value = serde_json::from_str(line).unwrap();
    let detail = line["detail"].as_str().unwrap();
    assert!(detail.len() > "1006 ".len(), "{line}");
}

// ---- the machine it runs on (4rtofl/Gasho.Senju#109) ----

fn connect_from(s: &Arc<Senju>, server: &str, mark_file: &Path) -> tokio::task::JoinHandle<End> {
    tokio::spawn(run(
        s.clone(),
        Connect {
            credentials: creds(server),
            file: None,
            backoff: fast(),
            update: None,
            host: Some(crate::machine::host_of(Some(mark_file))),
            logs: Logs::off(),
        },
    ))
}

// 1, 2: whichever is first on the machine, and without a gasho-daemon too.
#[tokio::test(flavor = "multi_thread")]
async fn it_tells_the_mark_gasho_daemon_tells_and_makes_one_where_there_is_no_gasho_daemon() {
    for daemon_first in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join(".local/share/gasho/machine-mark");
        // What gasho-daemon does as it starts: it reads the mark with the same crate.
        let daemon = || crate::machine::mark(&file).unwrap();
        let before = daemon_first.then(daemon);
        let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
        let s = senju();
        let _run = connect_from(&s, &hub.url, &file);
        let conn = hub.next().await;
        let told = conn.hello["host"]["mark"].as_str().expect("a mark").to_string();
        assert_eq!(told.len(), 32, "{told}");
        assert_eq!(told, daemon());
        assert!(before.is_none_or(|b| b == told));
        assert!(conn.hello["host"]["os"].is_string(), "{}", conn.hello);
    }
}

// 3: the Gasho server of before answers as it did (testhub's knows no host), and every connection tells the same.
#[tokio::test(flavor = "multi_thread")]
async fn with_a_gasho_server_that_knows_no_mark_it_works_as_before() {
    let home = tempfile::tempdir().unwrap();
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let s = senju();
    let _run = connect_from(&s, &hub.url, &home.path().join("machine-mark"));
    let mut conn = hub.next().await;
    let status = conn.status().await;
    assert_eq!(status["stopped"], false);
    assert!(status.get("host").is_none(), "{status}");
    let r = conn.request("r1", json!({ "type": "screenshot" })).await;
    assert_eq!(r["image"]["width"], 64);
    assert_eq!(hub.hellos().len(), 1);
}

mod logs;
