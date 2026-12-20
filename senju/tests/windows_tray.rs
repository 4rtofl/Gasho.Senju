// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju on Windows as it is double-clicked (4rtofl/Gasho.Epic#1087): a program of the GUI subsystem, whose
//! commands still write to the console they are started from; opened without arguments, it opens its window to
//! register, registers, stays in the notification area connected, opens the window again when the Gasho server does
//! not know the registration, and its icon's menu changes the stop key and the settings, which are kept. One runs for a
//! registration: a second does not connect.
//!
//! A test binary of its own, apart from senju/tests/windows.rs: that one leaves a topmost window over the desktop. The
//! test of the menu sends input to the desktop, so it runs only when GASHO_SENJU_TEST_WINDOWS=1 says so.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gasho_senju_testhub::{Answer, CODE, TestHub};
use gasho_senju_windows::app;
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_LCONTROL,
    VK_LMENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, FindWindowW, GetDlgItem, GetMenuItemRect, GetSystemMetrics, GetWindowRect,
    GetWindowThreadProcessId, HMENU, IsWindowVisible, MN_GETHMENU, PostMessageW, SM_CXSCREEN, SM_CYSCREEN,
    SendMessageW, SetCursorPos, WM_APP, WM_COMMAND, WM_CONTEXTMENU, WM_SETTEXT,
};
use windows::core::{PCWSTR, w};

const BIN: &str = env!("CARGO_BIN_EXE_gasho-senju");
const WAIT: Duration = Duration::from_secs(20);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The subsystem in the program's PE header (2: the GUI's, 3: the console's).
fn subsystem(exe: &Path) -> u16 {
    let b = std::fs::read(exe).unwrap();
    let pe = u32::from_le_bytes(b[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&b[pe..pe + 4], b"PE\0\0");
    // The optional header follows the 20 bytes of the COFF header; Subsystem is at 68 in it (PE32 and PE32+ alike).
    let at = pe + 4 + 20 + 68;
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}

#[test]
fn it_is_a_program_of_the_gui_subsystem_whose_commands_write_to_their_console() {
    assert_eq!(subsystem(Path::new(BIN)), 2, "IMAGE_SUBSYSTEM_WINDOWS_GUI");
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let out = Command::new(BIN).arg("version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("gasho-senju {}", gasho_senju_core::VERSION)
    );
    let out = Command::new(BIN).arg("help").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("usage:"));
    // `run` without a registration ends with why, as it did (it opens no window: it has arguments).
    let out = Command::new(BIN)
        .arg("run")
        .env("GASHO_SENJU_CONFIG", &config)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not found") && err.contains("register"), "{err}");
    let out = Command::new(BIN).args(["run", "--no-such-thing"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown argument --no-such-thing"));
}

fn wanted() -> bool {
    if std::env::var("GASHO_SENJU_TEST_WINDOWS").as_deref() == Ok("1") {
        return true;
    }
    eprintln!("skipped: GASHO_SENJU_TEST_WINDOWS=1 does not say this desktop may be sent input");
    false
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Takes HKCU's Run value away whatever happens: the runner's own logon is not the test's.
struct NoLogon;

impl Drop for NoLogon {
    fn drop(&mut self) {
        let _ = app::set_run_value(app::RUN_KEY, app::RUN_NAME, None);
    }
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

/// A visible top-level window of `class` (and `title`) of the process `pid`.
fn window(class: PCWSTR, title: Option<&str>, pid: u32) -> Option<HWND> {
    let title = title.map(wide);
    let title = title.as_ref().map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr()));
    let mut after = None;
    loop {
        let w = unsafe { FindWindowExW(None, after, class, title) }.ok()?;
        let mut owner = 0u32;
        unsafe { GetWindowThreadProcessId(w, Some(&mut owner)) };
        if owner == pid && unsafe { IsWindowVisible(w) }.as_bool() {
            return Some(w);
        }
        after = Some(w);
    }
}

fn rect(w: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetWindowRect(w, &mut r) }.unwrap();
    r
}

/// Keeps a picture of the screen, or of `r` and a margin around it, for whoever wants to look (GASHO_SENJU_SHOT_DIR).
fn shot(name: &str, r: Option<RECT>) {
    let Ok(dir) = std::env::var("GASHO_SENJU_SHOT_DIR") else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let (l, t, r, b) = match r {
        Some(r) => (
            (r.left - 24).max(0),
            (r.top - 24).max(0),
            (r.right + 24).min(sw),
            (r.bottom + 24).min(sh),
        ),
        None => (0, 0, sw, sh),
    };
    let path = PathBuf::from(&dir).join(format!("{name}.png"));
    let script = format!(
        "Add-Type -AssemblyName System.Drawing; \
         $b = New-Object System.Drawing.Bitmap {w}, {h}; \
         $g = [System.Drawing.Graphics]::FromImage($b); \
         $g.CopyFromScreen({l}, {t}, 0, 0, $b.Size); \
         $b.Save('{p}', [System.Drawing.Imaging.ImageFormat]::Png)",
        w = r - l,
        h = b - t,
        p = path.display()
    );
    let ok = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .status()
        .map(|s| s.success());
    eprintln!("{name}: {ok:?}");
}

/// Keeps the corner of the notification area, three times larger: gasho-senju's icon, put on the taskbar as the person
/// does in Settings (Windows keeps a new icon among the hidden ones at first).
fn shot_tray(name: &str) {
    let Ok(dir) = std::env::var("GASHO_SENJU_SHOT_DIR") else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let (w, h) = (sw.min(360), sh.min(48));
    let path = PathBuf::from(&dir).join(format!("{name}.png"));
    let script = format!(
        "Get-ChildItem 'HKCU:\\Control Panel\\NotifyIconSettings' -ErrorAction SilentlyContinue | \
         Where-Object {{ (Get-ItemProperty $_.PSPath).ExecutablePath -like '*gasho-senju.exe' }} | \
         ForEach-Object {{ Set-ItemProperty $_.PSPath IsPromoted 1 -Type DWord }}; \
         Start-Sleep -Milliseconds 1500; \
         Add-Type -AssemblyName System.Drawing; \
         $s = New-Object System.Drawing.Bitmap {w}, {h}; \
         [System.Drawing.Graphics]::FromImage($s).CopyFromScreen({l}, {t}, 0, 0, $s.Size); \
         $b = New-Object System.Drawing.Bitmap ({w} * 3), ({h} * 3); \
         $g = [System.Drawing.Graphics]::FromImage($b); \
         $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::NearestNeighbor; \
         $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half; \
         $g.DrawImage($s, 0, 0, ({w} * 3), ({h} * 3)); \
         $b.Save('{p}', [System.Drawing.Imaging.ImageFormat]::Png)",
        l = sw - w,
        t = sh - h,
        p = path.display()
    );
    let ok = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .status()
        .map(|s| s.success());
    eprintln!("{name}: {ok:?}");
}

fn set_text(form: HWND, id: i32, text: &str) {
    let item = unsafe { GetDlgItem(Some(form), id) }.unwrap();
    let text = wide(text);
    unsafe { SendMessageW(item, WM_SETTEXT, Some(WPARAM(0)), Some(LPARAM(text.as_ptr() as isize))) };
}

/// Presses a window's button (as Enter does its default one).
fn press(form: HWND, id: i32) {
    let item = unsafe { GetDlgItem(Some(form), id) }.unwrap();
    unsafe { PostMessageW(Some(form), WM_COMMAND, WPARAM(id as usize), LPARAM(item.0 as isize)) }.unwrap();
}

fn person_input(inputs: &[INPUT]) {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    assert_eq!(sent as usize, inputs.len());
}

/// The person clicks at `x`, `y` of the screen.
fn person_clicks(x: i32, y: i32) {
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let mouse = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: x * 65535 / (sw - 1),
                dy: y * 65535 / (sh - 1),
                dwFlags: flags | MOUSEEVENTF_ABSOLUTE,
                ..Default::default()
            },
        },
    };
    person_input(&[mouse(MOUSEEVENTF_MOVE)]);
    sleep(Duration::from_millis(150));
    person_input(&[mouse(MOUSEEVENTF_LEFTDOWN)]);
    sleep(Duration::from_millis(50));
    person_input(&[mouse(MOUSEEVENTF_LEFTUP)]);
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

fn person_presses(keys: &[VIRTUAL_KEY]) {
    for k in keys {
        person_input(&[person_key(*k, true)]);
        sleep(Duration::from_millis(30));
    }
    for k in keys.iter().rev() {
        person_input(&[person_key(*k, false)]);
    }
}

/// The person opens the icon's menu (as Windows tells gasho-senju of a right click on its icon), near the corner of
/// the notification area: its window.
fn open_menu(tray: HWND, pid: u32) -> HWND {
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    unsafe {
        let _ = AllowSetForegroundWindow(pid);
        let _ = SetCursorPos(sw - 160, sh - 24);
        // The icon's message (WM_APP + 3), NOTIFYICON_VERSION_4: the event in lParam's low word.
        PostMessageW(Some(tray), WM_APP + 3, WPARAM(0), LPARAM(WM_CONTEXTMENU as isize)).unwrap();
    }
    let m = until("the menu", || window(w!("#32768"), None, pid));
    sleep(Duration::from_millis(400));
    m
}

/// The person clicks the menu's item at `index` (separators count).
fn pick(menu: HWND, index: u32) {
    let hmenu = HMENU(unsafe { SendMessageW(menu, MN_GETHMENU, None, None) }.0 as *mut _);
    let mut r = RECT::default();
    unsafe { GetMenuItemRect(None, hmenu, index, &mut r) }.unwrap();
    person_clicks((r.left + r.right) / 2, (r.top + r.bottom) / 2);
}

fn settings(file: &Path) -> Value {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

// The menu's items, as their index: the state, a separator, 止める／再開する, 止めるキーを変える, a separator, 印を出す,
// 人が触れたら止まる, ログを書く, ログオン時に起動する, a separator, 登録し直す, a separator, gasho-senju を終わる.
const STOP_KEY: u32 = 3;
const MARK: u32 = 5;
const TOUCH_STOP: u32 = 6;
const LOG: u32 = 7;
const AT_LOGON: u32 = 8;
const QUIT: u32 = 12;

#[tokio::test(flavor = "multi_thread")]
async fn double_clicked_it_registers_stays_in_the_tray_and_its_menu_changes_the_settings() {
    if !wanted() {
        return;
    }
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _no_logon = NoLogon;
    // The first connection is told the registration is not known: gasho-senju asks to register again.
    let mut hub = TestHub::start(vec![Answer::Close(4001, "unknown device"), Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let settings_file = dir.path().join("senju-settings.json");
    let log = dir.path().join("senju.jsonl");
    let start = || {
        let mut c = Command::new(BIN);
        c.env("GASHO_SENJU_CONFIG", &config)
            .env("GASHO_SENJU_LOG", &log)
            .stdin(Stdio::null());
        c
    };
    let child = start().spawn().unwrap();
    let pid = child.id();
    let mut senju = Running(child);
    let form_class = w!("GashoSenjuForm");
    let register_title = "gasho-senju を登録する";

    // Without a registration, the window to register.
    let form = until("the window to register", || {
        window(form_class, Some(register_title), pid)
    });
    sleep(Duration::from_millis(500));
    shot("tray-1-register", Some(rect(form)));
    set_text(form, 101, &hub.url);
    set_text(form, 102, "WRONG-CODE");
    set_text(form, 103, "windows-tray");
    press(form, 1);
    // A wrong code: the window says why, and stays.
    sleep(Duration::from_millis(1500));
    shot("tray-2-register-failed", Some(rect(form)));
    assert!(window(form_class, Some(register_title), pid).is_some());
    set_text(form, 102, CODE);
    press(form, 1);
    // Closed: gone, or already the window opened again after the Gasho server's answer, which can come before this looks.
    let first = form;
    until("the window to close", || {
        (window(form_class, Some(register_title), pid) != Some(first)).then_some(())
    });
    assert!(
        hub.pairs()
            .contains(&json!({ "code": CODE, "kind": "senju", "name": "windows-tray" })),
        "{:?}",
        hub.pairs()
    );

    // The Gasho server does not know it: the window opens again, saying so.
    let form = until("the window to register again", || {
        window(form_class, Some(register_title), pid).filter(|w| *w != first)
    });
    sleep(Duration::from_millis(800));
    shot("tray-3-register-again", Some(rect(form)));
    shot("tray-3-register-again-screen", None);
    set_text(form, 102, CODE);
    press(form, 1);
    let mut conn = hub.next().await;
    assert_eq!(conn.hello["platform"], "windows");
    let status = conn.status().await;
    assert_eq!(status["stopped"], false, "{status}");
    assert_eq!(hub.hellos().len(), 2);
    shot_tray("tray-4-icon");

    // The icon's menu.
    let tray = until("the hidden window", || {
        let title = wide(&format!("gasho-senju {}", app::instance(&config)));
        unsafe { FindWindowW(w!("GashoSenju"), PCWSTR(title.as_ptr())) }.ok()
    });
    let menu = open_menu(tray, pid);
    shot("tray-4-menu", Some(rect(menu)));
    shot("tray-4-menu-screen", None);

    // The stop key is changed in its window, and kept.
    pick(menu, STOP_KEY);
    let form = until("the window of the stop key", || {
        window(form_class, Some("止めるキーを変える"), pid)
    });
    sleep(Duration::from_millis(500));
    shot("tray-5-stop-key", Some(rect(form)));
    let keys = unsafe { GetDlgItem(Some(form), 201) }.unwrap();
    // HKM_SETHOTKEY: K, with Ctrl and Alt (HOTKEYF_CONTROL | HOTKEYF_ALT).
    unsafe { SendMessageW(keys, 0x0401, Some(WPARAM(0x4b | (0x06 << 8))), Some(LPARAM(0))) };
    sleep(Duration::from_millis(300));
    shot("tray-6-stop-key-chosen", Some(rect(form)));
    press(form, 1);
    until("the stop key kept", || {
        (settings(&settings_file)["stopKey"] == "ctrl+alt+k").then_some(())
    });
    // The person's clicks stopped it; the new stop key starts it again.
    conn.status_until(|s| s["stopped"] == true).await;
    sleep(Duration::from_millis(1200));
    person_presses(&[VK_LCONTROL, VK_LMENU, VIRTUAL_KEY(u16::from(b'K'))]);
    conn.status_until(|s| s["stopped"] == false).await;

    // The toggles, each kept.
    for (index, key) in [(MARK, "mark"), (TOUCH_STOP, "touchStop"), (LOG, "log")] {
        let menu = open_menu(tray, pid);
        pick(menu, index);
        until(key, || (settings(&settings_file)[key] == false).then_some(()));
        if key == "mark" {
            shot_tray("tray-7-icon-without-mark");
        }
    }
    let menu = open_menu(tray, pid);
    pick(menu, AT_LOGON);
    let command = format!("\"{BIN}\"");
    until("the start at logon", || {
        app::run_value(app::RUN_KEY, app::RUN_NAME)
            .filter(|v| v.eq_ignore_ascii_case(&command))
            .map(|_| ())
    });
    let menu = open_menu(tray, pid);
    sleep(Duration::from_millis(300));
    shot("tray-7-menu-changed", Some(rect(menu)));
    pick(menu, AT_LOGON);
    until("no start at logon", || {
        app::run_value(app::RUN_KEY, app::RUN_NAME).is_none().then_some(())
    });
    // The record is off: nothing more is written.
    let before = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
    // (Refused or not, an answer is recorded when the record is on.)
    conn.request("shot", json!({ "type": "screenshot" })).await;
    assert_eq!(std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0), before);

    // One gasho-senju a registration: a second `run` ends with why, a second double click tells the first.
    let out = start().arg("run").output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("another gasho-senju runs"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = start().output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    sleep(Duration::from_millis(1500));
    shot("tray-8-already-running", None);
    assert_eq!(hub.hellos().len(), 2);

    // Ended from its menu.
    let menu = open_menu(tray, pid);
    pick(menu, QUIT);
    let code = until("gasho-senju to end", || senju.0.try_wait().ok().flatten());
    assert!(code.success());

    // What the menu changed is kept for the next start.
    let s = settings(&settings_file);
    assert_eq!(
        (
            s["stopKey"].clone(),
            s["mark"].clone(),
            s["touchStop"].clone(),
            s["log"].clone()
        ),
        (json!("ctrl+alt+k"), json!(false), json!(false), json!(false))
    );
}
