// SPDX-FileCopyrightText: 2027 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The log that the Gasho server asks for (4rtofl/Gasho.Epic#2233): a page of it, and never the record of the commands.
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicI64;

use gasho_log::{Clock, Level, Log, Mirror, Sweep};
use serde_json::Value;

use super::*;
use crate::logs::Logs;
use crate::runlog;

/// 2026-01-02T12:00:00Z
const NOON: i64 = 1_767_355_200_000;
const DAY: i64 = 24 * 60 * 60 * 1000;
/// What is in the record of the commands only.
const SECRET: &str = "only-in-the-record";

struct Hands(AtomicI64);

impl Clock for Hands {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Two days of a log, the first compressed: `line 0` to `line 5`, an hour from each other within a day, each of its
/// level and from its part.
fn two_days(dir: &Path) {
    let clock = Arc::new(Hands(AtomicI64::new(0)));
    let set = |t| clock.0.store(t, Ordering::SeqCst);
    set(NOON - DAY);
    let log = Log::open(gasho_log::Options {
        clock: clock.clone(),
        mirror: Mirror::None,
        sweep: Sweep::Off,
        ..runlog::options(dir.to_path_buf())
    });
    for (i, (level, from)) in [
        (Level::Info, "hub"),
        (Level::Error, "update"),
        (Level::Warn, "hub"),
        (Level::Info, "hub"),
        (Level::Warn, "Wayland::bus"),
        (Level::Info, "hub"),
    ]
    .into_iter()
    .enumerate()
    {
        set(time_of(i));
        log.write(level, from, &format!("Line {i}"));
    }
    log.sweep_now().unwrap();
    let gz = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().ends_with(".jsonl.gz");
    assert_eq!(std::fs::read_dir(dir).unwrap().flatten().filter(gz).count(), 1);
}

fn time_of(line: usize) -> i64 {
    NOON - DAY + (line as i64 / 3) * DAY + (line as i64 % 3) * 3_600_000
}

fn connect_logs(s: &Arc<Senju>, server: &str, logs: Logs) -> tokio::task::JoinHandle<End> {
    tokio::spawn(run(
        s.clone(),
        Connect {
            credentials: creds(server),
            file: None,
            backoff: fast(),
            update: None,
            host: None,
            logs,
        },
    ))
}

/// Asks for a page, as the Gasho server does, and waits for it.
async fn page(conn: &mut gasho_senju_testhub::Senju, query: Value) -> Value {
    let mut m = json!({ "type": "log.get", "requestId": "l1", "limit": 100 });
    m.as_object_mut().unwrap().extend(query.as_object().unwrap().clone());
    let id = m["requestId"].clone();
    conn.send(m).await;
    let page = conn.recv_kind("log.page").await;
    assert_eq!(page["requestId"], id);
    page
}

fn texts(page: &Value) -> Vec<&str> {
    let lines = page["lines"].as_array().unwrap();
    lines.iter().map(|l| l["text"].as_str().unwrap()).collect()
}

fn refused(page: &Value, reason: &str) {
    assert_eq!(page["reason"], reason, "{page}");
    assert_eq!(page["lines"], json!([]), "{page}");
    assert!(page["error"].as_str().is_some_and(|e| !e.is_empty()), "{page}");
}

/// Condition 1.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_is_given_from_the_newest_line_on_page_by_page_through_the_days_before() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    let _run = connect_logs(&senju(), &hub.url, Logs::at(dir.path()));
    let mut conn = hub.next().await;
    assert_eq!(conn.status().await["canReadLogs"], true);

    let first = page(&mut conn, json!({ "limit": 2 })).await;
    assert_eq!(
        first["lines"],
        json!([
            { "at": time_of(5), "level": "info", "source": "hub", "text": "Line 5" },
            { "at": time_of(4), "level": "warn", "source": "Wayland::bus", "text": "Line 4" },
        ])
    );
    assert!(first.get("error").is_none() && first.get("reason").is_none(), "{first}");
    let (mut got, mut cursor) = (Vec::new(), first["cursor"].clone());
    for _ in 0..10 {
        let Some(c) = cursor.as_str() else { break };
        let next = page(&mut conn, json!({ "limit": 2, "cursor": c })).await;
        got.extend(texts(&next).into_iter().map(str::to_string));
        cursor = next["cursor"].clone();
    }
    assert!(cursor.is_null(), "{cursor}");
    assert_eq!(got, ["Line 3", "Line 2", "Line 1", "Line 0"]);
}

/// Condition 1.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_lines_that_are_asked_for_are_given() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    let _run = connect_logs(&senju(), &hub.url, Logs::at(dir.path()));
    let mut conn = hub.next().await;
    for (query, lines) in [
        (json!({ "level": "error" }), &["Line 1"][..]),
        (json!({ "level": "warn" }), &["Line 4", "Line 2", "Line 1"]),
        (json!({ "text": "lINE 3" }), &["Line 3"]),
        // What a line is from, too.
        (json!({ "text": "wayland" }), &["Line 4"]),
        (json!({ "text": "nowhere" }), &[]),
        // From `since` on, and before `until`.
        (
            json!({ "since": time_of(1), "until": time_of(4) }),
            &["Line 3", "Line 2", "Line 1"],
        ),
        (
            json!({ "until": time_of(4), "level": "warn", "text": "hub" }),
            &["Line 2"],
        ),
        // A limit that is none of 1 to 500 is the nearest that is.
        (json!({ "limit": 0 }), &["Line 5"]),
        (
            json!({ "limit": 1_000_000 }),
            &["Line 5", "Line 4", "Line 3", "Line 2", "Line 1", "Line 0"],
        ),
    ] {
        let p = page(&mut conn, query.clone()).await;
        assert_eq!(texts(&p), lines, "{query}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_no_longer_than_a_message_may_be() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    // Each byte of the text is six in JSON.
    let text = "\u{1}".repeat(8000);
    let line = json!({ "at": "2026-01-02T12:00:00.000Z", "level": "info", "from": "hub", "text": text });
    std::fs::write(dir.path().join("20260102-000.jsonl"), format!("{line}\n").repeat(100)).unwrap();
    let _run = connect_logs(&senju(), &hub.url, Logs::at(dir.path()));
    let mut conn = hub.next().await;
    let (mut lines, mut cursor) = (0, Value::Null);
    for _ in 0..100 {
        let p = match cursor.as_str() {
            Some(c) => page(&mut conn, json!({ "limit": 500, "cursor": c })).await,
            None => page(&mut conn, json!({ "limit": 500 })).await,
        };
        assert!(p.to_string().len() < 1 << 20, "{}", p.to_string().len());
        lines += texts(&p).len();
        cursor = p["cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(lines, 100);
}

/// Condition 2: with the record in the log's own folder.
#[tokio::test(flavor = "multi_thread")]
async fn the_record_of_the_commands_is_not_given_however_it_is_asked_for() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    gasho_senju_testhub::strangers_in(dir.path(), SECRET);
    let s = senju_with(Record::at(dir.path().join("senju.jsonl")));
    let _run = connect_logs(&s, &hub.url, Logs::at(dir.path()));
    let mut conn = hub.next().await;
    let all = page(&mut conn, json!({})).await;
    assert_eq!(
        texts(&all),
        ["Line 5", "Line 4", "Line 3", "Line 2", "Line 1", "Line 0"],
        "{all}"
    );
    for query in [
        json!({ "text": SECRET }),
        json!({ "text": "command" }),
        json!({ "since": 0, "until": NOON * 2 }),
        json!({ "cursor": "20260102-007:100000" }),
        json!({ "cursor": "20260102-008:0" }),
        // The links to it.
        json!({ "cursor": "20260102-008:100000" }),
        json!({ "cursor": "20260102-009:100000" }),
        json!({ "level": "error" }),
    ] {
        let p = page(&mut conn, query.clone()).await;
        assert!(!p.to_string().contains(SECRET), "{query}: {p}");
    }
    // A cursor says no file but the log's own.
    for cursor in [
        "senju.jsonl",
        "senju.jsonl:0",
        "senju.jsonl.1:10",
        "../senju:10",
        "/20260102-007.jsonl:10",
        "20260102-007/../senju.jsonl:10",
        "",
    ] {
        refused(&page(&mut conn, json!({ "cursor": cursor })).await, "invalid");
    }
    // No more than 200 characters are looked for.
    let p = page(&mut conn, json!({ "text": "あ".repeat(200) })).await;
    assert!(texts(&p).is_empty() && p.get("error").is_none(), "{p}");
    refused(&page(&mut conn, json!({ "text": "あ".repeat(201) })).await, "invalid");
    // Nothing that is asked says where to read, and it is answered by its requestId all the same.
    for field in ["path", "dir", "file"] {
        let p = page(
            &mut conn,
            json!({ "requestId": field, field: dir.path().join("senju.jsonl") }),
        );
        refused(&p.await, "unsupported");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_is_not_there_is_told_of() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "no folder").unwrap();
    for (logs, reason) in [
        (Logs::off(), Some("off")),
        (Logs::at(&file), Some("unreadable")),
        // Nothing was written yet.
        (Logs::at(dir.path().join("not-yet")), None),
    ] {
        let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
        let _run = connect_logs(&senju(), &hub.url, logs);
        let p = page(&mut hub.next().await, json!({})).await;
        match reason {
            Some(r) => refused(&p, r),
            None => assert!(
                texts(&p).is_empty() && p.get("error").is_none() && p.get("cursor").is_none(),
                "{p}"
            ),
        }
    }
    assert!(!dir.path().join("not-yet").exists());
}

/// Condition 3: a Gasho server that knows nothing of the log passes what it does not know in a `status` by (all of them
/// that know a Senju do), and is sent nothing else that is new.
#[tokio::test(flavor = "multi_thread")]
async fn a_gasho_server_that_never_asks_for_the_log_is_sent_what_it_was() {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    let s = senju();
    let _run = connect_logs(&s, &hub.url, Logs::at(dir.path()));
    let mut conn = hub.next().await;
    assert!(conn.hello.get("canReadLogs").is_none(), "{}", conn.hello);
    let mut status = conn.status().await;
    status.as_object_mut().unwrap().remove("canReadLogs");
    assert_eq!(
        status,
        json!({ "type": "status", "stopped": false, "screens": [{ "id": "0", "primary": true, "width": 64, "height": 48 }] })
    );
    let r = conn.request("r1", json!({ "type": "screenshot" })).await;
    assert_eq!(r["image"]["width"], 64);
    s.stop("試験");
    conn.status_until(|s| s["stopped"] == true).await;
    conn.ping().await;
    assert!(
        conn.received()
            .iter()
            .all(|m| m["type"] == "status" || m["type"] == "screen.result"),
        "{:?}",
        conn.received()
    );
}

/// Neither the commands nor the connection wait for the log, and a page goes only to the connection that asked for it.
#[tokio::test(flavor = "multi_thread")]
async fn while_the_log_is_read_commands_are_answered_and_a_new_connection_is_not_sent_the_page_of_the_one_before() {
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    let p = after_a_connection_that_asked_too(Logs::at(dir.path())).await;
    assert_eq!(texts(&p).len(), 6, "{p}");
}

/// Nor does why there is none.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_connection_is_not_sent_why_the_one_before_was_refused_either() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "no folder").unwrap();
    refused(&after_a_connection_that_asked_too(Logs::at(file)).await, "unreadable");
}

/// What a connection is answered that asks for a page while that of the one before, which dropped, is read still: the
/// only answer it is sent.
async fn after_a_connection_that_asked_too(logs: Logs) -> Value {
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    // Each page is held until the test lets it go.
    let (go_on, held) = std::sync::mpsc::channel();
    let _run = connect_logs(&senju(), &hub.url, logs.held(held));
    let ask = |id: &str| json!({ "type": "log.get", "requestId": id, "limit": 100 });
    let mut first = hub.next().await;
    first.status().await;
    first.send(ask("old")).await;
    let r = first.request("r1", json!({ "type": "screenshot" })).await;
    assert_eq!(r["image"]["width"], 64);
    first.ping().await;
    assert!(
        first.received().iter().all(|m| m["type"] != "log.page"),
        "{:?}",
        first.received()
    );

    first.close(1001, "going away").await;
    let mut second = hub.next().await;
    second.status().await;
    second.send(ask("new")).await;
    let r = second.request("r2", json!({ "type": "screenshot" })).await;
    assert_eq!(r["image"]["width"], 64);
    // The pages are read one after the other: that of "old" is done first.
    go_on.send(()).unwrap();
    go_on.send(()).unwrap();
    let p = second.recv_kind("log.page").await;
    assert_eq!(p["requestId"], "new", "{p}");
    assert!(!second.closed_within(Duration::from_millis(300)).await);
    assert!(
        second.received().iter().all(|m| m["type"] != "log.page"),
        "{:?}",
        second.received()
    );
    p
}

const AGAIN: &str = "GASHO_SENJU_TEST_LOGS_DIR";

/// That it was asked is in no log: whoever reads it would read of their own reading. What is known to be a secret since
/// a line was written is not in what is given. The log is one for a process: the test runs itself again as one of its
/// own.
#[test]
fn to_be_asked_writes_nothing_and_a_secret_told_since_is_left_out() {
    const TOLD_LATER: &str = "told-later";
    if let Some(dir) = std::env::var_os(AGAIN).map(PathBuf::from) {
        runlog::start();
        return tokio::runtime::Runtime::new().unwrap().block_on(async {
            let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
            let s = senju_with(Record::at(dir.join("senju.jsonl")));
            crate::log_info!("before: {TOLD_LATER}");
            let _run = connect_logs(&s, &hub.url, Logs::here());
            let mut conn = hub.next().await;
            conn.status().await;
            runlog::secret(TOLD_LATER);
            let written = || {
                (
                    gasho_senju_testhub::runlog(&dir.join("log")).len(),
                    std::fs::read_to_string(dir.join("senju.jsonl")).unwrap(),
                )
            };
            let before = written();
            for query in [
                json!({}),
                json!({ "text": "before" }),
                json!({ "cursor": "no cursor" }),
                json!({ "unknown": 1 }),
            ] {
                let p = page(&mut conn, query).await;
                assert!(!p.to_string().contains(TOLD_LATER), "{p}");
            }
            // Nor is it told by what is found, with the whole of it or with a part.
            for sought in [TOLD_LATER, "TOLD-LATER", "told", "ld-lat", "later", "before: t"] {
                let p = page(&mut conn, json!({ "text": sought })).await;
                assert!(texts(&p).is_empty() && p.get("error").is_none(), "{sought}: {p}");
            }
            // Those that cannot be answered are passed by. Each message is read after the one before.
            for m in [
                json!({ "type": "log.get", "limit": 1 }),
                json!({ "type": "log.get", "limit": 1, "requestId": 7 }),
                json!({ "type": "log.get", "limit": 1, "requestId": "", "unknown": 1 }),
            ] {
                conn.send(m).await;
            }
            let p = page(&mut conn, json!({ "text": "before: " })).await;
            assert_eq!(texts(&p), ["before: …"]);
            assert_eq!(written(), before);
        });
    }
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "hub::tests::logs::to_be_asked_writes_nothing_and_a_secret_told_since_is_left_out",
            "--exact",
            "--nocapture",
        ])
        .env(AGAIN, dir.path())
        .env(runlog::ENV, dir.path().join("log"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
}
