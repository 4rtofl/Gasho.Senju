// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju on an X display of its own (Xvfb), with a fake Gasho server: it registers, connects, and a test window
//! is captured, clicked and typed into (Japanese too); it waits for the person while the screen is locked, their touch
//! and the stop key stop it, and a command it cannot read is answered by its requestId.
//!
//! It sends input to the display, so it runs only on the one GASHO_SENJU_TEST_DISPLAY names (":99"), never on
//! DISPLAY. Without it, it is skipped; with GASHO_SENJU_REQUIRE_X11=1 (CI), it fails instead.
#![cfg(target_os = "linux")]

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use base64::Engine;
use gasho_senju_core::image::Frame;
use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, TestHub};
use serde_json::{Value, json};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::screensaver::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, Rectangle};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

const SQUARE: (i16, i16, u16, u16) = (200, 150, 100, 100);
const RED: u32 = 0xdc0000;
const GREEN: u32 = 0x00a000;
const WHITE: u32 = 0xffffff;

fn display() -> Option<String> {
    match std::env::var("GASHO_SENJU_TEST_DISPLAY") {
        Ok(d) if !d.is_empty() => Some(d),
        _ => {
            assert!(
                std::env::var("GASHO_SENJU_REQUIRE_X11").as_deref() != Ok("1"),
                "GASHO_SENJU_REQUIRE_X11 is set, but GASHO_SENJU_TEST_DISPLAY names no display"
            );
            eprintln!("skipped: GASHO_SENJU_TEST_DISPLAY names no X display of its own (Xvfb) for this test");
            None
        }
    }
}

#[derive(Default)]
struct Seen {
    clicks: Vec<(i16, i16, u8)>,
    text: String,
    green: bool,
}

/// A window over the whole screen: white, with a square that is red until it is clicked, and the text typed into it.
struct TestWindow {
    seen: Arc<Mutex<Seen>>,
    size: (u16, u16),
}

fn keysym_at(map: &(u8, u8, Vec<u32>), keycode: u8, shift: bool) -> u32 {
    let (min, per, syms) = map;
    let base = usize::from(keycode - min) * usize::from(*per);
    let level0 = syms.get(base).copied().unwrap_or(0);
    let level1 = syms.get(base + 1).copied().unwrap_or(0);
    if shift && level1 != 0 { level1 } else { level0 }
}

fn keyboard(conn: &RustConnection) -> (u8, u8, Vec<u32>) {
    let s = conn.setup();
    let m = conn
        .get_keyboard_mapping(s.min_keycode, s.max_keycode - s.min_keycode + 1)
        .unwrap()
        .reply()
        .unwrap();
    (s.min_keycode, m.keysyms_per_keycode, m.keysyms)
}

impl TestWindow {
    fn open(display: &str) -> TestWindow {
        let (conn, screen) = x11rb::connect(Some(display)).expect("the test display opens");
        let sc = conn.setup().roots[screen].clone();
        let size = (sc.width_in_pixels, sc.height_in_pixels);
        let win = conn.generate_id().unwrap();
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            sc.root,
            0,
            0,
            size.0,
            size.1,
            0,
            xproto::WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixel(WHITE)
                .event_mask(
                    EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS | EventMask::STRUCTURE_NOTIFY,
                ),
        )
        .unwrap();
        let gc = conn.generate_id().unwrap();
        conn.create_gc(gc, win, &CreateGCAux::new().foreground(RED)).unwrap();
        conn.map_window(win).unwrap();
        // Below gasho-senju's mark, which raises itself.
        conn.configure_window(
            win,
            &xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::BELOW),
        )
        .unwrap();
        conn.flush().unwrap();
        let seen: Arc<Mutex<Seen>> = Arc::default();
        let record = seen.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut map = keyboard(&conn);
            let draw = |conn: &RustConnection, color: u32| {
                conn.change_gc(gc, &xproto::ChangeGCAux::new().foreground(color))
                    .unwrap();
                let (x, y, w, h) = SQUARE;
                conn.poly_fill_rectangle(
                    win,
                    gc,
                    &[Rectangle {
                        x,
                        y,
                        width: w,
                        height: h,
                    }],
                )
                .unwrap();
                conn.flush().unwrap();
            };
            let mut ready = Some(ready_tx);
            loop {
                let Ok(e) = conn.wait_for_event() else { return };
                match e {
                    Event::Expose(_) => {
                        let green = record.lock().unwrap().green;
                        draw(&conn, if green { GREEN } else { RED });
                        if let Some(tx) = ready.take() {
                            conn.set_input_focus(xproto::InputFocus::PARENT, win, x11rb::CURRENT_TIME)
                                .unwrap();
                            conn.flush().unwrap();
                            let _ = tx.send(());
                        }
                    }
                    Event::ButtonPress(b) => {
                        let (x, y, w, h) = SQUARE;
                        let inside = (x..x + w as i16).contains(&b.event_x) && (y..y + h as i16).contains(&b.event_y);
                        let mut s = record.lock().unwrap();
                        s.clicks.push((b.event_x, b.event_y, b.detail));
                        if inside && b.detail == 1 {
                            s.green = true;
                            drop(s);
                            draw(&conn, GREEN);
                        }
                    }
                    Event::MappingNotify(_) => map = keyboard(&conn),
                    Event::KeyPress(k) => {
                        let shift = u16::from(k.state) & u16::from(xproto::KeyButMask::SHIFT) != 0;
                        let sym = keysym_at(&map, k.detail, shift);
                        let mut s = record.lock().unwrap();
                        if sym == 0xff08 {
                            s.text.pop();
                        } else if let Some(c) = gasho_senju_x11::keysym::to_char(sym) {
                            s.text.push(c);
                        }
                    }
                    _ => {}
                }
            }
        });
        ready_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the test window shows");
        TestWindow { seen, size }
    }

    fn text(&self) -> String {
        self.seen.lock().unwrap().text.clone()
    }

    fn until(&self, what: &str, f: impl Fn(&Seen) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if f(&self.seen.lock().unwrap()) {
                return;
            }
            sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}: text {:?}", self.text());
    }
}

/// The X server's screen saver, kept on as a lock screen keeps it: whatever turns it off, it goes on again.
struct Locked {
    end: std::sync::mpsc::Sender<()>,
    keeper: std::thread::JoinHandle<()>,
}

impl Locked {
    fn start(display: &str) -> Locked {
        let (conn, _) = x11rb::connect(Some(display)).unwrap();
        let on = move || {
            conn.force_screen_saver(xproto::ScreenSaver::ACTIVE).unwrap();
            conn.sync().unwrap();
        };
        on();
        let (end, ended) = std::sync::mpsc::channel();
        let keeper = std::thread::spawn(move || {
            while ended.recv_timeout(Duration::from_millis(20)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                on();
            }
        });
        Locked { end, keeper }
    }

    /// Keeps it on no more: it is on until something turns it off.
    fn leave(self) {
        drop(self.end);
        self.keeper.join().unwrap();
    }
}

/// The person, at the X server: input through XTest, from a connection of their own.
struct Person {
    conn: RustConnection,
    root: xproto::Window,
}

impl Person {
    fn new(display: &str) -> Person {
        let (conn, screen) = x11rb::connect(Some(display)).unwrap();
        let root = conn.setup().roots[screen].root;
        Person { conn, root }
    }

    fn moves(&self, x: i16, y: i16) {
        self.conn
            .xtest_fake_input(xproto::MOTION_NOTIFY_EVENT, 0, 0, self.root, x, y, 0)
            .unwrap();
        self.conn.sync().unwrap();
    }

    fn screen_saver_is_on(&self) -> bool {
        let info = self.conn.screensaver_query_info(self.root).unwrap().reply().unwrap();
        info.state == u8::from(screensaver::State::ON)
    }

    fn turns_the_screen_saver_off(&self) {
        self.conn.force_screen_saver(xproto::ScreenSaver::RESET).unwrap();
        self.conn.sync().unwrap();
    }

    fn keycode(&self, sym: u32) -> u8 {
        let (min, per, syms) = keyboard(&self.conn);
        let i = syms.iter().position(|s| *s == sym).expect("the key is on the keyboard");
        min + (i / usize::from(per)) as u8
    }

    /// Presses keys together, as a person does.
    fn presses(&self, syms: &[u32]) {
        let codes: Vec<u8> = syms.iter().map(|s| self.keycode(*s)).collect();
        for c in &codes {
            self.conn
                .xtest_fake_input(xproto::KEY_PRESS_EVENT, *c, 0, self.root, 0, 0, 0)
                .unwrap();
            self.conn.sync().unwrap();
            sleep(Duration::from_millis(30));
        }
        for c in codes.iter().rev() {
            self.conn
                .xtest_fake_input(xproto::KEY_RELEASE_EVENT, *c, 0, self.root, 0, 0, 0)
                .unwrap();
            self.conn.sync().unwrap();
        }
    }
}

trait RoundTrip {
    fn sync(&self) -> Result<(), x11rb::errors::ReplyError>;
}

impl RoundTrip for RustConnection {
    fn sync(&self) -> Result<(), x11rb::errors::ReplyError> {
        self.get_input_focus()?.reply().map(|_| ())
    }
}

const STOP_KEY: [u32; 4] = [0xffe3, 0xffe9, 0xffe1, 0x73]; // Control_L, Alt_L, Shift_L, s

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn picture(r: &Value) -> Frame {
    let data = r["image"]["data"].as_str().expect("an image");
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
    Frame::from_png(&bytes).unwrap()
}

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// Keeps a screenshot for whoever wants to look (GASHO_SENJU_SHOT_DIR).
fn keep(name: &str, f: &Frame) {
    if let Ok(dir) = std::env::var("GASHO_SENJU_SHOT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/{name}.png"), f.png()).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_xvfb_it_captures_clicks_and_types_japanese_and_the_person_stops_it() {
    let Some(display) = display() else { return };
    let window = TestWindow::open(&display);
    let person = Person::new(&display);
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let log = dir.path().join("senju.jsonl");
    let bin = env!("CARGO_BIN_EXE_gasho-senju");

    // Registered with a code from the Gasho server.
    let out = Command::new(bin)
        .args(["register", "--server", &hub.url, "--code", CODE, "--name", "xvfb"])
        .env("GASHO_SENJU_CONFIG", &config)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        hub.pairs(),
        vec![json!({ "code": CODE, "kind": "senju", "name": "xvfb" })]
    );

    let _senju = Running(
        Command::new(bin)
            .args(["run", "--display", &display, "--log"])
            .arg(&log)
            .env("GASHO_SENJU_CONFIG", &config)
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut conn = hub.next().await;
    assert_eq!(conn.hello["deviceId"], DEVICE_ID);
    assert_eq!(conn.hello["platform"], "x11");
    assert_eq!(conn.hello["senjuVersion"], gasho_senju_core::VERSION);
    let status = conn.status().await;
    assert_eq!(status["stopped"], false);
    let screen = &status["screens"][0];
    assert_eq!(screen["primary"], true);
    assert_eq!(
        (screen["width"].as_u64().unwrap(), screen["height"].as_u64().unwrap()),
        (u64::from(window.size.0), u64::from(window.size.1))
    );

    // Captured as it is.
    let r = conn.request("shot", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    let f = picture(&r);
    keep("1-screenshot", &f);
    assert_eq!(
        (f.width, f.height),
        (u32::from(window.size.0), u32::from(window.size.1))
    );
    assert_eq!(f.pixel(250, 200), rgb(RED));
    assert_eq!(f.pixel(100, 100), rgb(WHITE));

    // Clicked where the screenshot says; the answer shows what the click did.
    let r = conn
        .request("click", json!({ "type": "click", "x": 250, "y": 200 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the click", |s| s.green);
    assert_eq!(window.seen.lock().unwrap().clicks, vec![(250, 200, 1)]);
    let f = picture(&r);
    keep("2-clicked", &f);
    assert_eq!(f.pixel(250, 200), rgb(GREEN));

    // Typed: what the keyboard has, and Japanese, which it does not.
    let text = "Hello, 1+1=2! こんにちは、世界。ｶﾀｶﾅ と 漢字";
    let r = conn
        .request(
            "type",
            json!({ "type": "type_text", "text": text, "screenshot": false }),
        )
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    assert!(r.get("image").is_none());
    window.until("the text", |s| s.text == text);
    let r = conn
        .request("key", json!({ "type": "key", "keys": "BackSpace", "count": 2 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the keys", |s| s.text == "Hello, 1+1=2! こんにちは、世界。ｶﾀｶﾅ と ");

    // A command may not press the stop key; one it cannot read is answered by its requestId.
    let r = conn
        .request("stopkey", json!({ "type": "key", "keys": "ctrl+alt+shift+s" }))
        .await;
    assert_eq!(r["refused"]["kind"], "failed", "{r}");
    conn.send(json!({
        "type": "screen.request",
        "requestId": "unknown-field",
        "session": { "machine": "m1", "sessionId": "s1" },
        "command": { "type": "click", "x": 250, "y": 200, "force": 3 },
    }))
    .await;
    assert_eq!(conn.result("unknown-field").await["refused"]["kind"], "unsupported");
    assert_eq!(window.seen.lock().unwrap().clicks.len(), 1);

    // The screen is locked: it waits for the person. It asks again whether they are done, and leaves the screen saver
    // on for that.
    let locked = Locked::start(&display);
    let r = conn.request("locked", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "needsHuman", "{r}");
    conn.status_until(|s| s.get("needsHuman").is_some()).await;
    locked.leave();
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        assert!(person.screen_saver_is_on(), "gasho-senju turned the screen saver off");
        sleep(Duration::from_millis(100));
    }
    // Once they are, the Gasho server is told without a command.
    person.turns_the_screen_saver_off();
    conn.status_until(|s| s.get("needsHuman").is_none()).await;
    let r = conn.request("unlocked", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");

    // The person moves the mouse: gasho-senju stops, tells the Gasho server, and refuses everything.
    sleep(Duration::from_millis(800));
    person.moves(700, 500);
    conn.status_until(|s| s["stopped"] == true).await;
    let r = conn.request("stopped", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");
    let r = conn
        .request("stopped2", json!({ "type": "click", "x": 250, "y": 200 }))
        .await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");
    assert_eq!(window.seen.lock().unwrap().clicks.len(), 1);

    // The person presses the stop key: gasho-senju starts again.
    sleep(Duration::from_millis(1200));
    person.presses(&STOP_KEY);
    conn.status_until(|s| s["stopped"] == false).await;
    let r = conn.request("again", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    keep("3-started-again", &picture(&r));
    // The stop key did not reach the window.
    assert!(!window.text().ends_with('s') && !window.text().ends_with('S'));

    // And presses it again: it stops.
    person.presses(&STOP_KEY);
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
    assert!(
        lines
            .iter()
            .any(|l| l["kind"] == "unreadable" && l["requestId"] == "unknown-field")
    );
    assert!(lines.iter().all(|l| l["result"]["image"].get("data").is_none()));
}
