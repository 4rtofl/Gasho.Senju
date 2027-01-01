// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju on the Windows desktop, with a fake Gasho server: it registers, connects, and a test window is captured,
//! clicked and typed into (an edit box, which takes Unicode: Japanese, and a character beyond the BMP); the person's
//! touch and the stop key stop it, and a command it cannot read is answered by its requestId.
//!
//! It sends input to the desktop it runs on, so it runs only when GASHO_SENJU_TEST_WINDOWS=1 says so (CI's runner, or
//! a desktop nobody uses meanwhile). Without it, it is skipped.
#![cfg(windows)]

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

use base64::Engine;
use gasho_senju_core::image::Frame;
use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, TestHub};
use serde_json::{Value, json};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetStockObject, HBRUSH,
    InvalidateRect, PAINTSTRUCT, WHITE_BRUSH,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_MOVE,
    MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, ES_AUTOVSCROLL, ES_MULTILINE, GetMessageW, GetSystemMetrics,
    GetWindowTextLengthW, GetWindowTextW, MSG, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW, SetForegroundWindow, ShowWindow, SystemParametersInfoW,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_LBUTTONDOWN, WM_PAINT, WM_SETFONT, WNDCLASSW, WS_BORDER,
    WS_CHILD, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

/// The square that turns green when clicked, and the edit box, in the window's (the work area's) coordinates.
const SQUARE: (i32, i32, i32, i32) = (200, 150, 100, 100);
const EDIT: (i32, i32, i32, i32) = (420, 150, 560, 200);
const RED: [u8; 3] = [0xdc, 0x00, 0x00];
const GREEN: [u8; 3] = [0x00, 0xa0, 0x00];
const WHITE: [u8; 3] = [0xff, 0xff, 0xff];

fn wanted() -> bool {
    if std::env::var("GASHO_SENJU_TEST_WINDOWS").as_deref() == Ok("1") {
        return true;
    }
    eprintln!("skipped: GASHO_SENJU_TEST_WINDOWS=1 does not say this desktop may be sent input");
    false
}

#[derive(Default)]
struct Seen {
    clicks: Vec<(i32, i32)>,
    green: bool,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen {
    clicks: Vec::new(),
    green: false,
});

fn colorref(c: [u8; 3]) -> COLORREF {
    COLORREF(u32::from(c[0]) | (u32::from(c[1]) << 8) | (u32::from(c[2]) << 16))
}

unsafe extern "system" fn proc_(w: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(w, &mut ps);
            let green = SEEN.lock().unwrap().green;
            let brush = CreateSolidBrush(colorref(if green { GREEN } else { RED }));
            let (x, y, sw, sh) = SQUARE;
            FillRect(
                dc,
                &RECT {
                    left: x,
                    top: y,
                    right: x + sw,
                    bottom: y + sh,
                },
                brush,
            );
            let _ = DeleteObject(brush.into());
            let _ = EndPaint(w, &ps);
            LRESULT(0)
        },
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32);
            let (sx, sy, sw, sh) = SQUARE;
            let mut s = SEEN.lock().unwrap();
            s.clicks.push((x, y));
            if (sx..sx + sw).contains(&x) && (sy..sy + sh).contains(&y) {
                s.green = true;
                let _ = unsafe { InvalidateRect(Some(w), None, true) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(w, msg, wp, lp) },
    }
}

/// A topmost window over the work area (the taskbar, with gasho-senju's icon, stays in sight): white, with a square
/// that is red until it is clicked, and an edit box for the text.
struct TestWindow {
    /// Where the window is on the screen.
    origin: (i32, i32),
    edit: isize,
}

impl TestWindow {
    fn open() -> TestWindow {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let mut work = RECT::default();
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut work as *mut RECT).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .unwrap();
            let instance = GetModuleHandleW(None).unwrap().into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                hInstance: instance,
                lpszClassName: w!("GashoSenjuTest"),
                hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            let win = CreateWindowExW(
                WS_EX_TOPMOST,
                w!("GashoSenjuTest"),
                w!("gasho-senju test"),
                WS_POPUP | WS_VISIBLE,
                work.left,
                work.top,
                work.right - work.left,
                work.bottom - work.top,
                None,
                None,
                Some(instance),
                None,
            )
            .unwrap();
            let (x, y, ew, eh) = EDIT;
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL) as u32),
                x,
                y,
                ew,
                eh,
                Some(win),
                None,
                Some(instance),
                None,
            )
            .unwrap();
            let font = CreateFontW(
                -28,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                Default::default(),
                Default::default(),
                Default::default(),
                Default::default(),
                0,
                w!("Yu Gothic UI"),
            );
            SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            let _ = ShowWindow(win, SW_SHOW);
            let _ = SetForegroundWindow(win);
            tx.send((work.left, work.top, edit.0 as isize)).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let (x, y, edit) = rx.recv_timeout(Duration::from_secs(10)).expect("the test window shows");
        sleep(Duration::from_millis(500));
        TestWindow { origin: (x, y), edit }
    }

    fn text(&self) -> String {
        let edit = HWND(self.edit as *mut _);
        unsafe {
            let n = GetWindowTextLengthW(edit);
            let mut buf = vec![0u16; n as usize + 1];
            let got = GetWindowTextW(edit, &mut buf);
            String::from_utf16_lossy(&buf[..got as usize])
        }
    }

    fn until(&self, what: &str, f: impl Fn(&TestWindow) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if f(self) {
                return;
            }
            sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}: text {:?}", self.text());
    }

    fn clicks(&self) -> Vec<(i32, i32)> {
        SEEN.lock().unwrap().clicks.clone()
    }
}

/// The person, at the desktop: input that is injected, without gasho-senju's mark.
fn person_input(inputs: &[INPUT]) {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    assert_eq!(sent as usize, inputs.len());
}

fn person_moves() {
    person_input(&[INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 40,
                dy: 30,
                dwFlags: MOUSEEVENTF_MOVE,
                ..Default::default()
            },
        },
    }]);
}

fn person_key(vk: VIRTUAL_KEY, down: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP },
                ..Default::default()
            },
        },
    }
}

/// Ctrl+Alt+Shift+S, as a person presses them.
fn person_presses_the_stop_key() {
    let keys = [VK_LCONTROL, VK_LMENU, VK_LSHIFT, VIRTUAL_KEY(u16::from(b'S'))];
    for k in keys {
        person_input(&[person_key(k, true)]);
        sleep(Duration::from_millis(30));
    }
    for k in keys.iter().rev() {
        person_input(&[person_key(*k, false)]);
    }
}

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

/// Keeps a screenshot for whoever wants to look (GASHO_SENJU_SHOT_DIR).
fn keep(name: &str, f: &Frame) {
    if let Ok(dir) = std::env::var("GASHO_SENJU_SHOT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/{name}.png"), f.png()).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_windows_it_captures_clicks_and_types_japanese_and_the_person_stops_it() {
    if !wanted() {
        return;
    }
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let window = TestWindow::open();
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let log = dir.path().join("senju.jsonl");
    let bin = env!("CARGO_BIN_EXE_gasho-senju");

    // Registered with a code from the Gasho server.
    let out = Command::new(bin)
        .args(["register", "--server", &hub.url, "--code", CODE, "--name", "windows"])
        .env("GASHO_SENJU_CONFIG", &config)
        .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        hub.pairs(),
        vec![json!({ "code": CODE, "kind": "senju", "name": "windows" })]
    );

    let _senju = Running(
        Command::new(bin)
            .args(["run", "--log"])
            .arg(&log)
            .env("GASHO_SENJU_CONFIG", &config)
            .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut conn = hub.next().await;
    assert_eq!(conn.hello["deviceId"], DEVICE_ID);
    assert_eq!(conn.hello["platform"], "windows");
    assert_eq!(conn.hello["senjuVersion"], gasho_senju_core::VERSION);
    let status = conn.status().await;
    gasho_senju_testhub::assert_runlog(&config.with_file_name("runlog"), gasho_senju_core::VERSION, &[]);
    assert_eq!(status["stopped"], false, "{status}");
    assert!(status.get("needsHuman").is_none(), "{status}");
    let screen = status["screens"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["primary"] == true)
        .expect("a primary screen")
        .clone();
    let (sw, sh) = (screen["width"].as_i64().unwrap(), screen["height"].as_i64().unwrap());
    let (mw, mh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    // The primary screen is at (0, 0) of the system's coordinates; a screenshot of it may be smaller than it is.
    let at = |x: i32, y: i32| {
        (
            (i64::from(window.origin.0 + x) * sw / i64::from(mw)),
            (i64::from(window.origin.1 + y) * sh / i64::from(mh)),
        )
    };
    let middle = |(x, y, w, h): (i32, i32, i32, i32)| at(x + w / 2, y + h / 2);

    // Captured as it is.
    let r = conn.request("shot", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    let f = picture(&r);
    keep("1-screenshot", &f);
    assert_eq!((i64::from(f.width), i64::from(f.height)), (sw, sh));
    let (x, y) = middle(SQUARE);
    assert_eq!(f.pixel(x as u32, y as u32), RED);
    let (wx, wy) = at(100, 100);
    assert_eq!(f.pixel(wx as u32, wy as u32), WHITE);

    // Clicked where the screenshot says; the answer shows what the click did.
    let r = conn.request("click", json!({ "type": "click", "x": x, "y": y })).await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the click", |_| SEEN.lock().unwrap().green);
    assert_eq!(window.clicks().len(), 1);
    let f = picture(&r);
    keep("2-clicked", &f);
    assert_eq!(f.pixel(x as u32, y as u32), GREEN);

    // Typed into the edit box once it has the focus: ASCII, Japanese, and a character beyond the BMP.
    let (ex, ey) = middle(EDIT);
    let r = conn
        .request(
            "focus",
            json!({ "type": "click", "x": ex, "y": ey, "screenshot": false }),
        )
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    let text = "Hello, 1+1=2! 🙂 こんにちは、世界。ｶﾀｶﾅ と 漢字";
    let r = conn
        .request(
            "type",
            json!({ "type": "type_text", "text": text, "screenshot": false }),
        )
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    assert!(r.get("image").is_none());
    window.until("the text", |w| w.text() == text);
    let r = conn
        .request("key", json!({ "type": "key", "keys": "BackSpace", "count": 2 }))
        .await;
    assert!(r.get("refused").is_none(), "{r}");
    window.until("the keys", |w| {
        w.text() == "Hello, 1+1=2! 🙂 こんにちは、世界。ｶﾀｶﾅ と "
    });
    keep("3-typed", &picture(&r));

    // A command may not press the stop key; one it cannot read is answered by its requestId.
    let r = conn
        .request("stopkey", json!({ "type": "key", "keys": "ctrl+alt+shift+s" }))
        .await;
    assert_eq!(r["refused"]["kind"], "failed", "{r}");
    conn.send(json!({
        "type": "screen.request",
        "requestId": "unknown-field",
        "session": { "machine": "m1", "sessionId": "s1" },
        "command": { "type": "click", "x": x, "y": y, "force": 3 },
    }))
    .await;
    assert_eq!(conn.result("unknown-field").await["refused"]["kind"], "unsupported");
    assert_eq!(window.clicks().len(), 1);

    // The person moves the mouse: gasho-senju stops, tells the Gasho server, and refuses everything.
    sleep(Duration::from_millis(800));
    person_moves();
    conn.status_until(|s| s["stopped"] == true).await;
    let r = conn.request("stopped", json!({ "type": "screenshot" })).await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");
    let r = conn
        .request("stopped2", json!({ "type": "click", "x": x, "y": y }))
        .await;
    assert_eq!(r["refused"]["kind"], "stopped", "{r}");
    assert_eq!(window.clicks().len(), 1);

    // The person presses the stop key: gasho-senju starts again.
    sleep(Duration::from_millis(1200));
    person_presses_the_stop_key();
    conn.status_until(|s| s["stopped"] == false).await;
    let r = conn.request("again", json!({ "type": "screenshot" })).await;
    assert!(r.get("refused").is_none(), "{r}");
    keep("4-started-again", &picture(&r));
    // The stop key did not reach the window.
    assert!(
        !window.text().ends_with('s') && !window.text().ends_with('S'),
        "{}",
        window.text()
    );

    // For whoever looks at the screenshots: gasho-senju's icon, which Windows 11 keeps in the hidden icons at first,
    // is put on the taskbar as the person does in Settings, and the corner is captured and zoomed.
    if std::env::var_os("GASHO_SENJU_SHOT_DIR").is_some() {
        let promoted = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                r"Get-ChildItem 'HKCU:\Control Panel\NotifyIconSettings' -ErrorAction SilentlyContinue | Where-Object { (Get-ItemProperty $_.PSPath).ExecutablePath -like '*gasho-senju.exe' } | ForEach-Object { Set-ItemProperty $_.PSPath IsPromoted 1 -Type DWord }",
            ])
            .status();
        eprintln!("the icon put on the taskbar: {promoted:?}");
        sleep(Duration::from_millis(1500));
        let r = conn.request("tray", json!({ "type": "screenshot" })).await;
        assert!(r.get("refused").is_none(), "{r}");
        keep("5-tray", &picture(&r));
        let (zw, zh) = (sw.min(320), sh.min(60));
        let r = conn
            .request(
                "tray-zoom",
                json!({ "type": "zoom", "x": sw - zw, "y": sh - zh, "width": zw, "height": zh }),
            )
            .await;
        assert!(r.get("refused").is_none(), "{r}");
        keep("6-tray-zoom", &picture(&r));
    }

    // And presses it again: it stops.
    person_presses_the_stop_key();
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
