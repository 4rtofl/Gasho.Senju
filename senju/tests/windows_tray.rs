// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju on Windows as it is double-clicked (4rtofl/Gasho.Epic#1087): a program of the GUI subsystem, whose
//! commands still write to the console they are started from; opened without arguments, it opens its window to
//! register, registers, stays in the notification area connected, opens the window again when the Gasho server does
//! not know the registration, and its icon's menu changes the stop key and the settings, which are kept. One runs for a
//! registration: a second does not connect.
//!
//! The window to register is a process of its own, drawn by GPUI (4rtofl/Gasho.Epic#1453): it has no controls to find,
//! so the tests find the window by its title among the windows of gasho-senju's children, and work it as the person
//! does, with the keyboard and the mouse.
//!
//! A test binary of its own, apart from senju/tests/windows.rs: that one leaves a topmost window over the desktop. The
//! tests of the windows send input to the desktop, so they run only when GASHO_SENJU_TEST_WINDOWS=1 says so, one at a
//! time.
#![cfg(windows)]

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, TOKEN, TestHub};
use gasho_senju_windows::app;
use serde_json::{Value, json};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD,
    THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOBOBJECT_BASIC_LIMIT_INFORMATION,
    JobObjectBasicLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Threading::{CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, KLF_NOTELLSHELL, LoadKeyboardLayoutW, MOD_ALT, MOD_CONTROL, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT, RegisterHotKey, SendInput,
    UnloadKeyboardLayout, UnregisterHotKey, VIRTUAL_KEY, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_OEM_4,
    VK_RETURN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, FindWindowW, GetClientRect, GetDlgItem, GetForegroundWindow,
    GetMenuItemRect, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId, HMENU, IsWindowVisible, MN_GETHMENU,
    PostMessageW, SC_CLOSE, SM_CXSCREEN, SM_CYSCREEN, SendMessageW, SetCursorPos, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_CONTEXTMENU, WM_GETTEXT, WM_INPUTLANGCHANGEREQUEST, WM_SYSCOMMAND,
};
use windows::core::{PCWSTR, w};

const BIN: &str = env!("CARGO_BIN_EXE_gasho-senju");
const WAIT: Duration = Duration::from_secs(20);
const REGISTER_TITLE: &str = "gasho-senju を登録する";

/// The desktop is one: a test that sends it input has it alone.
static DESKTOP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
        .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not found") && err.contains("register"), "{err}");
    let out = Command::new(BIN).args(["run", "--no-such-thing"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown argument --no-such-thing"));
}

/// GPUI brings a manifest of its own into every program it is in: the program has that one only (two do not link, or
/// leave Windows to choose), and it says what gasho-senju needs.
#[test]
fn it_has_one_manifest_per_monitor_dpi_aware_not_elevated_with_the_common_controls_of_version_6() {
    let exe = std::fs::read(BIN).unwrap();
    let count = |s: &str| exe.windows(s.len()).filter(|w| *w == s.as_bytes()).count();
    assert_eq!(count("urn:schemas-microsoft-com:asm.v1"), 1, "one manifest");
    for said in [
        "PerMonitorV2",
        "level=\"asInvoker\"",
        "Microsoft.Windows.Common-Controls",
        "8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a",
    ] {
        assert_eq!(count(said), 1, "{said}");
    }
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

/// Presses a button of the window of the stop key (as Enter does its default one).
fn press(form: HWND, id: i32) {
    let item = unsafe { GetDlgItem(Some(form), id) }.unwrap();
    unsafe { PostMessageW(Some(form), WM_COMMAND, WPARAM(id as usize), LPARAM(item.0 as isize)) }.unwrap();
}

/// The processes that `pid` started and that run.
fn children(pid: u32) -> Vec<u32> {
    let mut found = Vec::new();
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap();
        let mut p = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(all, &mut p).is_ok();
        while more {
            if p.th32ParentProcessID == pid {
                found.push(p.th32ProcessID);
            }
            more = Process32NextW(all, &mut p).is_ok();
        }
        let _ = CloseHandle(all);
    }
    found
}

/// The window to register, of a process of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Form {
    hwnd: HWND,
    pid: u32,
}

/// The window to register that the gasho-senju `senju` opened, if it shows one.
fn register_window(senju: u32) -> Option<Form> {
    children(senju)
        .into_iter()
        .find_map(|pid| window(PCWSTR::null(), Some(REGISTER_TITLE), pid).map(|hwnd| Form { hwnd, pid }))
}

impl Form {
    /// The window that `senju` opens, in front and drawn: the person's keys go to it.
    fn wait(senju: u32) -> Form {
        let form = until("the window to register", || register_window(senju));
        assert_ne!(form.pid, senju, "a process of its own");
        until("the window to register in front", || {
            (unsafe { GetForegroundWindow() } == form.hwnd).then_some(())
        });
        sleep(Duration::from_millis(800));
        form
    }

    /// Waits until the window and its process are gone.
    fn gone(self, senju: u32) {
        until("the window to register to close", || {
            (!children(senju).contains(&self.pid)).then_some(())
        });
    }

    /// The person clicks `right` and `bottom` (at 96 DPI) from the corner of what the window draws.
    fn click(self, right: i32, bottom: i32) {
        let mut r = RECT::default();
        let mut at = POINT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut r).unwrap();
            let dpi = GetDpiForWindow(self.hwnd) as i32;
            at.x = r.right - right * dpi / 96;
            at.y = r.bottom - bottom * dpi / 96;
            assert!(ClientToScreen(self.hwnd, &mut at).as_bool());
        }
        person_clicks(at.x, at.y);
    }

    /// 「登録する」, at the end of the window's last row.
    fn click_register(self) {
        self.click(60, 36);
    }

    /// 「やめる」, before it.
    fn click_cancel(self) {
        self.click(160, 36);
    }
}

/// The person types `text` (as an IME gives it to the window), in place of what the field has.
fn person_types(text: &str) {
    person_presses(&[VK_LCONTROL, VIRTUAL_KEY(u16::from(b'A'))]);
    for unit in text.encode_utf16() {
        for up in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
            person_input(&[INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | up,
                        ..Default::default()
                    },
                },
            }]);
        }
        sleep(Duration::from_millis(10));
    }
    sleep(Duration::from_millis(100));
}

/// The person pastes `text` in place of what the field has.
fn person_pastes(text: &str) {
    let copied = Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!("Set-Clipboard -Value '{text}'")])
        .status()
        .unwrap();
    assert!(copied.success());
    person_presses(&[VK_LCONTROL, VIRTUAL_KEY(u16::from(b'A'))]);
    person_presses(&[VK_LCONTROL, VIRTUAL_KEY(u16::from(b'V'))]);
    sleep(Duration::from_millis(300));
}

/// The command line that `pid` was started with.
fn command_line(pid: u32) -> String {
    let script = format!("(Get-CimInstance Win32_Process -Filter 'ProcessId={pid}').CommandLine");
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Lets `child` start no process of its own: Windows refuses it (the job has room for `child` only).
fn allow_no_children(child: &Child) {
    unsafe {
        let job = CreateJobObjectW(None, PCWSTR::null()).unwrap();
        let limit = JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            ActiveProcessLimit: 1,
            ..Default::default()
        };
        SetInformationJobObject(
            job,
            JobObjectBasicLimitInformation,
            (&limit as *const JOBOBJECT_BASIC_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>() as u32,
        )
        .unwrap();
        AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).unwrap();
    }
}

/// Lets a process started with CREATE_SUSPENDED go on.
fn resume(pid: u32) {
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).unwrap();
        let mut t = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut more = Thread32First(all, &mut t).is_ok();
        while more {
            if t.th32OwnerProcessID == pid {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, false, t.th32ThreadID).unwrap();
                ResumeThread(thread);
                let _ = CloseHandle(thread);
            }
            more = Thread32Next(all, &mut t).is_ok();
        }
        let _ = CloseHandle(all);
    }
}

/// What a message box says.
fn message_text(message: HWND) -> String {
    let mut text = String::new();
    let mut after = None;
    while let Ok(label) = unsafe { FindWindowExW(Some(message), after, w!("Static"), PCWSTR::null()) } {
        let mut buf = [0u16; 2048];
        let n = unsafe {
            SendMessageW(
                label,
                WM_GETTEXT,
                Some(WPARAM(buf.len())),
                Some(LPARAM(buf.as_mut_ptr() as isize)),
            )
        };
        text.push_str(&String::from_utf16_lossy(&buf[..n.0 as usize]));
        after = Some(label);
    }
    text
}

/// The hidden window behind the icon of the gasho-senju of the registration in `config`.
fn tray_window(config: &Path) -> HWND {
    until("the hidden window", || {
        let title = wide(&format!("gasho-senju {}", app::instance(config)));
        unsafe { FindWindowW(w!("GashoSenju"), PCWSTR(title.as_ptr())) }.ok()
    })
}

/// A registration with `server`, kept in `config`: as text.
fn write_registration(config: &Path, server: &str) -> String {
    let kept = json!({ "server": server, "deviceId": DEVICE_ID, "token": TOKEN, "name": "windows-tray" }).to_string();
    std::fs::write(config, &kept).unwrap();
    kept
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
const REGISTER: u32 = 10;
const QUIT: u32 = 12;

#[tokio::test(flavor = "multi_thread")]
async fn double_clicked_it_registers_stays_in_the_tray_and_its_menu_changes_the_settings() {
    if !wanted() {
        return;
    }
    let _desktop = DESKTOP.lock().await;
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
            .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
            .env("GASHO_SENJU_LOG", &log)
            .stdin(Stdio::null());
        c
    };
    let child = start().spawn().unwrap();
    let pid = child.id();
    let mut senju = Running(child);
    let form_class = w!("GashoSenjuForm");

    // Without a registration, the window to register, a process of its own.
    let form = Form::wait(pid);
    shot("tray-1-register", Some(rect(form.hwnd)));
    // The Gasho server's URL is pasted; Tab goes to the code, and to the name.
    person_pastes(&hub.url);
    person_presses(&[VK_TAB]);
    person_types("WRONG-CODE");
    person_presses(&[VK_TAB]);
    person_types("登録の試験機");
    form.click_register();
    // A wrong code: the window says why, and stays.
    hub.until("the wrong code", |h| h.pairs().len() == 1).await;
    sleep(Duration::from_millis(1500));
    shot("tray-2-register-failed", Some(rect(form.hwnd)));
    assert_eq!(register_window(pid), Some(form));
    assert!(!config.exists());
    // What was filled in stays, and the code has the focus: only it is typed again, and Enter registers.
    person_types(CODE);
    person_presses(&[VK_RETURN]);
    form.gone(pid);
    let pair = |code: &str| json!({ "code": code, "kind": "senju", "name": "登録の試験機" });
    assert_eq!(hub.pairs(), [pair("WRONG-CODE"), pair(CODE)]);
    assert_eq!(settings(&config)["deviceId"], DEVICE_ID);

    // The Gasho server does not know it: the window opens again, saying so.
    let form = Form::wait(pid);
    shot("tray-3-register-again", Some(rect(form.hwnd)));
    shot("tray-3-register-again-screen", None);
    // The Gasho server's URL and the name are filled in, and the code has the focus. Tab goes over the name and
    // 「やめる」 to 「登録する」, which Enter presses.
    person_types(CODE);
    person_presses(&[VK_TAB]);
    person_presses(&[VK_TAB]);
    person_presses(&[VK_TAB]);
    person_presses(&[VK_RETURN]);
    let mut conn = hub.next().await;
    form.gone(pid);
    assert_eq!(hub.pairs().last(), Some(&pair(CODE)));
    assert_eq!(conn.hello["platform"], "windows");
    // The person's keys in the window stopped it, as any touch does; the stop key starts it again.
    conn.status_until(|s| s["stopped"] == true).await;
    sleep(Duration::from_millis(1200));
    person_presses(&[VK_LCONTROL, VK_LMENU, VK_LSHIFT, VIRTUAL_KEY(u16::from(b'S'))]);
    conn.status_until(|s| s["stopped"] == false).await;
    assert_eq!(hub.hellos().len(), 2);
    shot_tray("tray-4-icon");

    // The icon's menu.
    let tray = tray_window(&config);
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

#[tokio::test(flavor = "multi_thread")]
async fn closed_or_ended_the_window_to_register_changes_nothing_and_gasho_senju_goes_on() {
    if !wanted() {
        return;
    }
    let _desktop = DESKTOP.lock().await;
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let kept = write_registration(&config, &hub.url);
    // The person's touch does not stop it here: the commands below tell that it goes on.
    std::fs::write(dir.path().join("senju-settings.json"), r#"{"touchStop":false}"#).unwrap();
    let mut senju = Running(
        Command::new(BIN)
            .env("GASHO_SENJU_CONFIG", &config)
            .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
            .env("GASHO_SENJU_LOG", dir.path().join("senju.jsonl"))
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let pid = senju.0.id();
    let mut conn = hub.next().await;
    let tray = tray_window(&config);
    let open = || {
        let menu = open_menu(tray, pid);
        pick(menu, REGISTER);
        Form::wait(pid)
    };
    let unchanged = || assert_eq!(std::fs::read_to_string(&config).unwrap(), kept);

    // Esc, the window's own close and 「やめる」 leave the registration as it is.
    let form = open();
    shot("tray-9-register-from-menu", Some(rect(form.hwnd)));
    person_types("NOT-SENT");
    person_presses(&[VK_ESCAPE]);
    form.gone(pid);
    unchanged();
    let form = open();
    unsafe { PostMessageW(Some(form.hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) }.unwrap();
    form.gone(pid);
    unchanged();
    let form = open();
    form.click_cancel();
    form.gone(pid);
    unchanged();
    assert!(hub.pairs().is_empty());

    // Ended from outside with a code typed (and refused): gasho-senju stays connected and does its commands.
    let form = open();
    person_types("WRONG-CODE");
    person_presses(&[VK_RETURN]);
    hub.until("the wrong code", |h| h.pairs().len() == 1).await;
    // The code is in no command line, where the machine's other programs would read it.
    let line = command_line(form.pid);
    assert!(line.contains("gasho-senju") && !line.contains("WRONG-CODE"), "{line}");
    let ended = Command::new("taskkill")
        .args(["/F", "/PID", &form.pid.to_string()])
        .status()
        .unwrap();
    assert!(ended.success());
    form.gone(pid);
    unchanged();
    sleep(Duration::from_millis(500));
    assert!(senju.0.try_wait().unwrap().is_none());
    let shown = conn.request("after", json!({ "type": "screenshot" })).await;
    assert!(shown.get("refused").is_none(), "{shown}");
    assert!(shown["image"]["data"].is_string());
    // Its stop key works, too.
    person_presses(&[VK_LCONTROL, VK_LMENU, VK_LSHIFT, VIRTUAL_KEY(u16::from(b'S'))]);
    conn.status_until(|s| s["stopped"] == true).await;
    // (Within a second of the stop, the key does not start it again.)
    sleep(Duration::from_millis(1200));
    person_presses(&[VK_LCONTROL, VK_LMENU, VK_LSHIFT, VIRTUAL_KEY(u16::from(b'S'))]);
    conn.status_until(|s| s["stopped"] == false).await;
    assert_eq!(hub.hellos().len(), 1);

    // The menu opens the window again, which goes with gasho-senju.
    let form = open();
    let menu = open_menu(tray, pid);
    pick(menu, QUIT);
    let code = until("gasho-senju to end", || senju.0.try_wait().ok().flatten());
    assert!(code.success());
    until("the window to register to end with it", || {
        window(PCWSTR::null(), Some(REGISTER_TITLE), form.pid)
            .is_none()
            .then_some(())
    });
    unchanged();
}

/// On a Russian keyboard's layout, which has no Latin letters: a stop key that another program holds is not taken, and
/// the one before still stops gasho-senju. The Gasho server turns the registration away while the window of the stop key
/// is open: the window to register opens once that one closes.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_key_it_cannot_change_stays_and_the_window_to_register_waits_for_the_stop_keys() {
    if !wanted() {
        return;
    }
    let _desktop = DESKTOP.lock().await;
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let settings_file = dir.path().join("senju-settings.json");
    write_registration(&config, &hub.url);
    // Only the stop key stops it here. The Russian layout has no "[": the key it has now is not found again there.
    std::fs::write(
        &settings_file,
        r#"{"touchStop":false,"stopKey":"ctrl+alt+bracketleft"}"#,
    )
    .unwrap();
    let mut senju = Running(
        Command::new(BIN)
            .env("GASHO_SENJU_CONFIG", &config)
            .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
            .env("GASHO_SENJU_LOG", dir.path().join("senju.jsonl"))
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let pid = senju.0.id();
    let mut conn = hub.next().await;
    let menu = open_menu(tray_window(&config), pid);
    pick(menu, STOP_KEY);
    let form = until("the window of the stop key in front", || {
        window(w!("GashoSenjuForm"), Some("止めるキーを変える"), pid).filter(|w| unsafe { GetForegroundWindow() } == *w)
    });
    let russian = unsafe { LoadKeyboardLayoutW(w!("00000419"), KLF_NOTELLSHELL) }.unwrap();
    unsafe {
        PostMessageW(
            Some(form),
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(russian.0 as isize),
        )
    }
    .unwrap();
    until("the window on the Russian layout", || {
        let thread = unsafe { GetWindowThreadProcessId(form, None) };
        (unsafe { GetKeyboardLayout(thread) } == russian).then_some(())
    });
    // HKM_SETHOTKEY, with Ctrl and Alt (HOTKEYF_CONTROL | HOTKEYF_ALT), and 「変える」.
    let choose = |key: u8| {
        let keys = unsafe { GetDlgItem(Some(form), 201) }.unwrap();
        let value = usize::from(key) | (0x06 << 8);
        unsafe { SendMessageW(keys, 0x0401, Some(WPARAM(value)), Some(LPARAM(0))) };
        sleep(Duration::from_millis(300));
        press(form, 1);
    };

    // Another program (this one) holds Ctrl+Alt+J.
    unsafe { RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT, u32::from(b'J')) }.unwrap();
    choose(b'J');
    until("why the stop key was not changed", || {
        message_text(form)
            .contains("ほかのプログラムが使っています")
            .then_some(())
    });
    let _ = unsafe { UnregisterHotKey(None, 1) };
    let stop_key = [VK_LCONTROL, VK_LMENU, VK_OEM_4];
    person_presses(&stop_key);
    conn.status_until(|s| s["stopped"] == true).await;
    // (Within a second of the stop, the key does not start it again.)
    sleep(Duration::from_millis(1200));
    person_presses(&stop_key);
    conn.status_until(|s| s["stopped"] == false).await;

    // The Gasho server revokes the registration: no window opens beside the one that is open.
    conn.close(4001, "unknown device").await;
    assert!(conn.closed_within(WAIT).await);
    sleep(Duration::from_millis(1500));
    assert_eq!(register_window(pid), None);
    // A free stop key is taken, and its window closes: the window to register opens, once.
    choose(b'K');
    let register = until("the window to register", || register_window(pid));
    assert_eq!(settings(&settings_file)["stopKey"], "ctrl+alt+k");
    sleep(Duration::from_millis(1500));
    shot("tray-12-register-after-stop-key", Some(rect(register.hwnd)));
    let open = children(pid)
        .into_iter()
        .filter(|p| window(PCWSTR::null(), Some(REGISTER_TITLE), *p).is_some());
    assert_eq!(open.count(), 1);
    unsafe { PostMessageW(Some(register.hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) }.unwrap();
    register.gone(pid);
    sleep(Duration::from_millis(1500));
    assert_eq!(register_window(pid), None);
    assert!(senju.0.try_wait().unwrap().is_none());
    drop(senju);
    let _ = unsafe { UnloadKeyboardLayout(russian) };
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_at_the_first_registration_gasho_senju_ends() {
    if !wanted() {
        return;
    }
    let _desktop = DESKTOP.lock().await;
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let mut senju = Running(
        Command::new(BIN)
            .env("GASHO_SENJU_CONFIG", &config)
            .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    Form::wait(senju.0.id());
    // Enter with nothing filled in asks for it, and the window stays.
    person_presses(&[VK_RETURN]);
    sleep(Duration::from_millis(800));
    let form = register_window(senju.0.id()).expect("the window stays");
    shot("tray-10-register-empty", Some(rect(form.hwnd)));
    person_presses(&[VK_ESCAPE]);
    let code = until("gasho-senju to end", || senju.0.try_wait().ok().flatten());
    assert!(code.success());
    assert!(!config.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_window_to_register_does_not_open_it_tells_why_and_the_command() {
    if !wanted() {
        return;
    }
    let _desktop = DESKTOP.lock().await;
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let told = |text: &str| {
        assert!(text.contains("登録のウィンドウを開けませんでした"), "{text}");
        assert!(text.contains("register --server"), "{text}");
        assert!(text.contains("--code"), "{text}");
        // Windows' own words of why, with its number (ERROR_NOT_ENOUGH_QUOTA).
        assert!(text.contains("os error 1816"), "{text}");
    };

    // At the first registration, it ends, saying so (in a window when it has no console: main.rs).
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let child = Command::new(BIN)
        .env("GASHO_SENJU_CONFIG", &config)
        .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_SUSPENDED.0)
        .spawn()
        .unwrap();
    allow_no_children(&child);
    resume(child.id());
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    told(&String::from_utf8_lossy(&out.stderr));

    // From the menu, a window says so, and gasho-senju goes on.
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let kept = write_registration(&config, &hub.url);
    let mut senju = Running(
        Command::new(BIN)
            .env("GASHO_SENJU_CONFIG", &config)
            .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
            .env("GASHO_SENJU_LOG", dir.path().join("senju.jsonl"))
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let pid = senju.0.id();
    let _conn = hub.next().await;
    allow_no_children(&senju.0);
    let menu = open_menu(tray_window(&config), pid);
    pick(menu, REGISTER);
    let message = until("the message", || window(w!("#32770"), Some("gasho-senju"), pid));
    sleep(Duration::from_millis(500));
    shot("tray-11-register-not-opened", Some(rect(message)));
    told(&message_text(message));
    unsafe { PostMessageW(Some(message), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    until("the message to close", || {
        window(w!("#32770"), Some("gasho-senju"), pid).is_none().then_some(())
    });
    assert!(senju.0.try_wait().unwrap().is_none());
    assert_eq!(std::fs::read_to_string(&config).unwrap(), kept);
}
