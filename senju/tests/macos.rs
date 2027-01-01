// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju as a Mac runs it (Gasho Senju.app, opened by LaunchServices), with a fake Gasho server: it registers,
//! connects, and a test window (senju/tests/macos/TestWindow.swift, an app of its own) is captured, clicked and typed
//! into (Japanese too); the person's touch and the stop key stop it, and its mark is in the menu bar. Opened as from
//! the Finder, it tells in a window why it ended by itself.
//!
//! It sends input to the Mac's screen, so it runs only with the apps macos/ci/prepare-test.sh makes
//! (GASHO_SENJU_MACOS_APP and GASHO_SENJU_MACOS_WINDOW), allowed to record the screen and send input (macos/ci/
//! grant-tcc.sh in CI). Without them, it is skipped; with GASHO_SENJU_REQUIRE_MACOS=1 (CI), it fails instead.
#![cfg(target_os = "macos")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use base64::Engine;
use gasho_senju_core::image::Frame;
use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, TestHub};
use serde_json::{Value, json};

fn apps() -> Option<(PathBuf, PathBuf)> {
    match (
        std::env::var_os("GASHO_SENJU_MACOS_APP"),
        std::env::var_os("GASHO_SENJU_MACOS_WINDOW"),
    ) {
        (Some(a), Some(w)) if !a.is_empty() && !w.is_empty() => Some((a.into(), w.into())),
        _ => {
            assert!(
                std::env::var("GASHO_SENJU_REQUIRE_MACOS").as_deref() != Ok("1"),
                "GASHO_SENJU_REQUIRE_MACOS is set, but GASHO_SENJU_MACOS_APP and GASHO_SENJU_MACOS_WINDOW name no apps"
            );
            eprintln!(
                "skipped: GASHO_SENJU_MACOS_APP and GASHO_SENJU_MACOS_WINDOW name no apps (macos/ci/prepare-test.sh)"
            );
            None
        }
    }
}

/// The tests take turns at the Mac's screen.
static SCREEN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Ends a program an `open` started, found by an argument only it has.
struct Opened(String);

impl Opened {
    fn pid(&self) -> Option<i32> {
        let out = Command::new("pgrep").args(["-f", "--", &self.0]).output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .and_then(|l| l.trim().parse().ok())
    }

    /// Whether it ends by itself: a window it showed would keep it until the person closes it.
    fn ends(&self) -> bool {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if self.pid().is_none() {
                return true;
            }
            sleep(Duration::from_millis(100));
        }
        false
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = Command::new("pkill").args(["-f", "--", &self.0]).status();
    }
}

/// Gasho Senju.app, opened by LaunchServices. Without `stderr`, its standard error goes nowhere, as from the Finder.
fn open_senju(app: &Path, config: &Path, log: &Path, stderr: Option<&Path>) -> Opened {
    let mut c = Command::new("open");
    c.arg("-n");
    for (name, value) in gasho_senju_testhub::files_of(config) {
        c.arg("--env").arg(format!("{name}={}", value.display()));
    }
    if let Some(f) = stderr {
        c.arg("--stderr").arg(f);
    }
    let status = c.arg(app).args(["--args", "run", "--log"]).arg(log).status().unwrap();
    assert!(status.success(), "Gasho Senju.app opens");
    Opened(format!("--log {}", log.display()))
}

/// The test window: what it writes, and where it is told what to do.
struct TestWindow {
    out: PathBuf,
    commands: std::fs::File,
    read: usize,
    _opened: Opened,
    /// The main screen, in points.
    screen: (f64, f64),
}

impl TestWindow {
    fn open(app: &Path, dir: &Path) -> TestWindow {
        let out = dir.join("window.jsonl");
        let fifo = dir.join("window-commands");
        assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let status = Command::new("open")
            .arg("-n")
            .arg(app)
            .arg("--args")
            .arg("--out")
            .arg(&out)
            .arg("--commands")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success(), "the test window opens");
        let opened = Opened(out.display().to_string());
        // Opening the FIFO waits for the window to open it too.
        let (tx, rx) = mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let _ = tx.send(std::fs::OpenOptions::new().write(true).open(path));
        });
        let commands = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the test window reads its commands")
            .unwrap();
        let mut w = TestWindow {
            out,
            commands,
            read: 0,
            _opened: opened,
            screen: (0.0, 0.0),
        };
        let ready = w.until("the test window", |l| l.get("ready").is_some());
        w.screen = (
            ready["screen"][0].as_f64().unwrap(),
            ready["screen"][1].as_f64().unwrap(),
        );
        w
    }

    fn lines(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.out)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// The first line after those read that `f` takes.
    fn until(&mut self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            let lines = self.lines();
            if let Some(i) = lines.iter().skip(self.read).position(&f) {
                self.read += i + 1;
                return lines[self.read - 1].clone();
            }
            sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}: {:?}", self.lines());
    }

    fn text(&self) -> String {
        self.lines()
            .iter()
            .rev()
            .find_map(|l| l["text"].as_str().map(str::to_string))
            .unwrap_or_default()
    }

    fn clicks(&self) -> Vec<Value> {
        self.lines()
            .into_iter()
            .filter_map(|l| l.get("click").cloned())
            .collect()
    }

    fn text_until(&self, want: &str) {
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            if self.text() == want {
                return;
            }
            sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for the text {want:?}: {:?}", self.text());
    }

    /// Has the window do something as the person.
    fn person(&mut self, command: &str) -> Value {
        writeln!(self.commands, "{command}").unwrap();
        self.commands.flush().unwrap();
        let word = command.split(' ').next().unwrap().to_string();
        self.until(command, |l| l["done"] == word.as_str() || l.get(&word).is_some())
    }

    /// The texts of the window the program `pid` shows.
    fn alert(&mut self, pid: i32) -> Vec<String> {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let r = self.person(&format!("alert {pid}"));
            let texts: Vec<String> = serde_json::from_value(r["alert"].clone()).unwrap();
            if !texts.is_empty() {
                return texts;
            }
            assert!(Instant::now() < end, "timed out waiting for the window of {pid}");
            sleep(Duration::from_millis(200));
        }
    }
}

fn picture(r: &Value) -> Frame {
    let data = r["image"]["data"].as_str().expect("an image");
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
    Frame::from_png(&bytes).unwrap()
}

/// Colors as the screen shows them (sRGB, but for the display's own color): near enough.
fn reddish(p: [u8; 3]) -> bool {
    p[0] > 150 && p[1] < 90 && p[2] < 90
}
fn greenish(p: [u8; 3]) -> bool {
    p[1] > 110 && p[0] < 90 && p[2] < 90
}
fn whitish(p: [u8; 3]) -> bool {
    p.iter().all(|c| *c > 220)
}

/// Keeps a screenshot for whoever wants to look (GASHO_SENJU_SHOT_DIR).
fn keep(name: &str, f: &Frame) {
    if let Ok(dir) = std::env::var("GASHO_SENJU_SHOT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/{name}.png"), f.png()).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_a_mac_it_captures_clicks_and_types_japanese_and_the_person_stops_it() {
    let Some((app, window_app)) = apps() else { return };
    let _screen = SCREEN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let log = dir.path().join("senju.jsonl");
    let stderr = dir.path().join("senju.stderr");
    let bin = app.join("Contents/MacOS/gasho-senju");
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;

    // Registered with a code from the Gasho server, from a shell (it needs no permission).
    let out = gasho_senju_testhub::senju(&bin, &config)
        .args(["register", "--server", &hub.url, "--code", CODE, "--name", "mac"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        hub.pairs(),
        vec![json!({ "code": CODE, "kind": "senju", "name": "mac" })]
    );

    // Run from a shell, it does not start: macOS would give its permissions to the shell.
    let out = gasho_senju_testhub::senju(&bin, &config).arg("run").output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("open gasho-senju as an app"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let mut window = TestWindow::open(&window_app, dir.path());
    let _senju = open_senju(&app, &config, &log, Some(&stderr));
    let mut conn = tokio::time::timeout(Duration::from_secs(30), hub.next())
        .await
        .unwrap_or_else(|_| {
            panic!(
                "gasho-senju connects: {}",
                std::fs::read_to_string(&stderr).unwrap_or_default()
            )
        });
    assert_eq!(conn.hello["deviceId"], DEVICE_ID);
    assert_eq!(conn.hello["platform"], "macos");
    assert_eq!(conn.hello["senjuVersion"], gasho_senju_core::VERSION);
    let status = conn.status().await;
    gasho_senju_testhub::assert_runlog(&config.with_file_name("runlog"), gasho_senju_core::VERSION, &[]);
    assert_eq!(status["stopped"], false, "{status}");
    let screen = status["screens"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["primary"] == true)
        .expect("a main screen")
        .clone();
    let (sw, sh) = (screen["width"].as_f64().unwrap(), screen["height"].as_f64().unwrap());
    // A point of the window on the screenshot.
    let points = window.screen;
    let px = |x: f64, y: f64| ((x * sw / points.0) as i64, (y * sh / points.1) as i64);

    // Captured as it is (the first command also tells whether macOS waits for the person).
    let r = conn.request("shot", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    let f = picture(&r);
    keep("1-screenshot", &f);
    assert_eq!((f64::from(f.width), f64::from(f.height)), (sw, sh));
    let (cx, cy) = px(250.0, 200.0);
    assert!(
        reddish(f.pixel(cx as u32, cy as u32)),
        "{:?}",
        f.pixel(cx as u32, cy as u32)
    );
    let (wx, wy) = px(100.0, 100.0);
    assert!(
        whitish(f.pixel(wx as u32, wy as u32)),
        "{:?}",
        f.pixel(wx as u32, wy as u32)
    );

    // Its mark is in the menu bar.
    let marks = window.person("marks");
    assert!(
        marks["marks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o == "Gasho Senju" || o == "gasho-senju"),
        "{marks}"
    );

    // Clicked where the screenshot says; the answer shows what the click did.
    let r = conn
        .request("click", json!({ "type": "click", "x": cx, "y": cy }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the click", |l| l.get("click").is_some());
    let clicks = window.clicks();
    assert_eq!(clicks.len(), 1, "{clicks:?}");
    let (x, y) = (clicks[0][0].as_f64().unwrap(), clicks[0][1].as_f64().unwrap());
    assert!((x - 250.0).abs() <= 2.0 && (y - 200.0).abs() <= 2.0, "{clicks:?}");
    assert_eq!((clicks[0][2].as_i64(), clicks[0][3].as_i64()), (Some(0), Some(1)));
    let f = picture(&r);
    keep("2-clicked", &f);
    assert!(
        greenish(f.pixel(cx as u32, cy as u32)),
        "{:?}",
        f.pixel(cx as u32, cy as u32)
    );

    // A double click is read as one.
    // Below the text view, on the window itself.
    let (tx, ty) = px(150.0, 600.0);
    let r = conn
        .request(
            "double",
            json!({ "type": "click", "x": tx, "y": ty, "count": 2, "screenshot": false }),
        )
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the double click", |l| l["click"][3] == 2);

    // Typed: ASCII and Japanese, as Unicode (into the text view the click gave the focus to).
    let text = "Hello, 1+1=2! こんにちは、世界。ｶﾀｶﾅ と 漢字";
    let r = conn
        .request(
            "type",
            json!({ "type": "type_text", "text": text, "screenshot": false }),
        )
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    assert!(r.get("image").is_none());
    window.text_until(text);
    let r = conn
        .request("key", json!({ "type": "key", "keys": "BackSpace", "count": 2 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.text_until("Hello, 1+1=2! こんにちは、世界。ｶﾀｶﾅ と ");
    keep("3-typed", &picture(&r));

    // The mark, near: the right of the menu bar.
    let bar = (sh * 0.04).ceil().max(24.0) as i64;
    let r = conn
        .request(
            "bar",
            json!({ "type": "zoom", "x": (sw as i64) * 2 / 3, "y": 0, "width": (sw as i64) / 3, "height": bar }),
        )
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    keep("4-menu-bar", &picture(&r));

    // A command may not press the stop key; one it cannot read is answered by its requestId.
    let r = conn
        .request("stopkey", json!({ "type": "key", "keys": "ctrl+alt+shift+s" }))
        .await;
    assert_eq!(r["refused"]["kind"], "failed", "{r}");
    conn.send(json!({
        "type": "screen.request",
        "requestId": "unknown-field",
        "session": { "machine": "m1", "sessionId": "s1" },
        "command": { "type": "click", "x": cx, "y": cy, "force": 3 },
    }))
    .await;
    assert_eq!(conn.result("unknown-field").await["refused"]["kind"], "unsupported");
    let clicks_before = window.clicks().len();

    // The person moves the mouse: gasho-senju stops, tells the Gasho server, and refuses everything.
    sleep(Duration::from_millis(800));
    window.person("move 700 500");
    conn.status_until(|s| s["stopped"] == true).await;
    let r = conn.request("stopped", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");
    let r = conn
        .request("stopped2", json!({ "type": "click", "x": cx, "y": cy }))
        .await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");
    assert_eq!(window.clicks().len(), clicks_before);

    // The person presses the stop key: gasho-senju starts again, stays so as they let the keys go, and the key does
    // not reach the window.
    sleep(Duration::from_millis(1200));
    window.person("stopkey");
    conn.status_until(|s| s["stopped"] == false).await;
    let r = conn.request("again", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    keep("5-started-again", &picture(&r));
    assert!(
        !window.text().ends_with('s') && !window.text().ends_with('S'),
        "{:?}",
        window.text()
    );

    // Another key of theirs stops it, and so does the mouse.
    for touch in ["arrow", "move 710 510"] {
        window.person(touch);
        conn.status_until(|s| s["stopped"] == true).await;
        sleep(Duration::from_millis(1200));
        window.person("stopkey");
        conn.status_until(|s| s["stopped"] == false).await;
    }

    // And presses it again: it stops.
    window.person("stopkey");
    conn.status_until(|s| s["stopped"] == true).await;
    let r = conn
        .request("typed-stopped", json!({ "type": "type_text", "text": "x" }))
        .await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");

    // The record has the commands and their answers, not the images.
    let text = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let ids: Vec<_> = lines
        .iter()
        .filter(|l| l["kind"] == "command")
        .map(|l| l["requestId"].as_str().unwrap().to_string())
        .collect();
    assert!(
        ids.contains(&"shot".to_string()) && ids.contains(&"stopped".to_string()),
        "{ids:?}"
    );
    assert!(lines.iter().all(|l| l["result"]["image"].get("data").is_none()));
}

#[tokio::test(flavor = "multi_thread")]
async fn on_a_mac_opened_from_the_finder_it_tells_in_a_window_why_it_ended_by_itself() {
    let Some((app, window_app)) = apps() else { return };
    let _screen = SCREEN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let out = gasho_senju_testhub::senju(app.join("Contents/MacOS/gasho-senju"), &config)
        .args(["register", "--server", &hub.url, "--code", CODE, "--name", "mac"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut window = TestWindow::open(&window_app, dir.path());

    // Its registration is revoked: the window says why, and what to do next.
    let revoked = open_senju(&app, &config, &dir.path().join("revoked.jsonl"), None);
    let mut turned_away = hub.next().await;
    turned_away.close(4001, "revoked").await;
    let pid = revoked.pid().expect("it stays until the window is closed");
    let texts = window.alert(pid);
    for want in [
        "gasho-senju を終わりました",
        "Gasho サーバーが、この登録を知りません。登録し直してください。",
    ] {
        assert!(texts.iter().any(|t| t == want), "{want}: {texts:?}");
    }

    // The window as the person sees it, captured by another gasho-senju, whose standard error goes to a file.
    let stderr = dir.path().join("replaced.stderr");
    let replaced = open_senju(&app, &config, &dir.path().join("replaced.jsonl"), Some(&stderr));
    let mut conn = hub.next().await;
    let r = conn.request("window", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    keep("6-ended", &picture(&r));

    // It ends once the person closes the window.
    window.person(&format!("close {pid}"));
    assert!(revoked.ends(), "it ends with its window");

    // The other is replaced: its standard error says so, and it ends without a window.
    conn.close(4002, "replaced").await;
    assert!(replaced.ends(), "it ends without a window");
    let said = std::fs::read_to_string(&stderr).unwrap();
    assert!(
        said.contains("another gasho-senju with this registration connected (replaced): run only one of them"),
        "{said}"
    );

    // Ended by the person, it shows no window: as its mark's menu does (terminate:), and by Ctrl+C.
    let quit = open_senju(&app, &config, &dir.path().join("quit.jsonl"), None);
    let _conn = hub.next().await;
    let pid = quit.pid().expect("it runs");
    window.person(&format!("quit {pid}"));
    assert!(quit.ends(), "it ends without a window");

    let interrupted = open_senju(&app, &config, &dir.path().join("interrupted.jsonl"), None);
    let _conn = hub.next().await;
    let pid = interrupted.pid().expect("it runs");
    let status = Command::new("kill").args(["-INT", &pid.to_string()]).status().unwrap();
    assert!(status.success());
    assert!(interrupted.ends(), "it ends without a window");
}

/// An update opens the new app before the old one has ended, which keeps the record's file open and may write on to it:
/// the record is rewritten once nobody has it open, and another gasho-senju, with a record of its own, that runs all
/// the while does not keep it from that.
#[tokio::test(flavor = "multi_thread")]
async fn on_a_mac_the_old_record_is_rewritten_once_nobody_has_it_open() {
    let Some((app, _)) = apps() else { return };
    let _screen = SCREEN.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let out = gasho_senju_testhub::senju(app.join("Contents/MacOS/gasho-senju"), &config)
        .args(["register", "--server", &hub.url, "--code", CODE, "--name", "mac"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let resident = open_senju(&app, &config, &dir.path().join("resident.jsonl"), None);
    let _resident = hub.next().await;

    let typed =
        |text: &str| json!({ "kind": "command", "command": { "type": "type_text", "text": text } }).to_string() + "\n";
    let log = dir.path().join("senju-of-before.jsonl");
    // Nothing was typed yet.
    let click = r#"{"kind":"command","command":{"type":"click","x":1}}"#;
    std::fs::write(&log, format!("{click}\n")).unwrap();
    // The one before, as it has its record: open for as long as it runs.
    let mut old = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    let after = open_senju(&app, &config, &log, None);
    let _after = hub.next().await;
    sleep(Duration::from_secs(3));
    old.write_all(typed("あとの文").as_bytes()).unwrap();
    sleep(Duration::from_secs(2));
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains(click) && text.contains("あとの文"), "{text}");

    drop(old);
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let text = std::fs::read_to_string(&log).unwrap();
        if !text.contains("あとの文") {
            // What the one before wrote meanwhile is there, without the text.
            assert!(text.contains(click), "{text}");
            assert_eq!(text.matches("textChars").count(), 1, "{text}");
            break;
        }
        assert!(Instant::now() < end, "{text}");
        sleep(Duration::from_millis(100));
    }
    assert!(after.pid().is_some() && resident.pid().is_some(), "both go on");
}
