// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The thread of the hidden window: the low-level hooks that tell the person's input from gasho-senju's, the stop key
//! (a hot key, which the windows never get), the icon in the notification area and its menu, the session's lock, the
//! screens' changes, and a look every half second at whether gasho-senju waits for the person.
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use gasho_senju_core::keys::Key;
use gasho_senju_core::platform::{Event, Shown};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HBITMAP};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, HC_ACTION, HHOOK, HICON, ICONINFO, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, LLMHF_INJECTED, MF_STRING, MSG, MSLLHOOKSTRUCT, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SetForegroundWindow, SetTimer, SetWindowsHookExW,
    TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_DISPLAYCHANGE, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_TIMER,
    WM_WTSSESSION_CHANGE, WM_XBUTTONDOWN, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use crate::{Shared, guard, input};

/// The hooks are functions without a context of their own: there is one Windows part a process.
static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
/// The stop key's key, as a virtual key: the keyboard hook tells whose press of it the hot key came after.
static STOP_VK: OnceLock<u16> = OnceLock::new();

const WM_TOUCHED: u32 = WM_APP + 1;
const WM_SHOW: u32 = WM_APP + 2;
const WM_ICON: u32 = WM_APP + 3;
const HOT_KEY: i32 = 1;
const ICON_ID: u32 = 1;
const LOOK: usize = 1;
const QUIT: usize = 1;

// WTSSESSION_NOTIFICATION's reasons (wParam of WM_WTSSESSION_CHANGE).
const WTS_CONSOLE_CONNECT: usize = 0x1;
const WTS_CONSOLE_DISCONNECT: usize = 0x2;
const WTS_REMOTE_CONNECT: usize = 0x3;
const WTS_REMOTE_DISCONNECT: usize = 0x4;
const WTS_SESSION_LOCK: usize = 0x7;
const WTS_SESSION_UNLOCK: usize = 0x8;

fn hwnd(s: &Shared) -> HWND {
    HWND(s.hwnd.load(Ordering::SeqCst) as *mut _)
}

/// Starts the window's thread, once it has the stop key, the hooks and the icon.
pub(crate) fn start(s: Arc<Shared>) -> Result<(), String> {
    if SHARED.set(s.clone()).is_err() {
        return Err("a process has one Windows part".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("senju-window".into())
        .spawn(move || run(s, tx))
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|_| "the window's thread ended".to_string())?
}

fn modifiers(combo: &[Key]) -> HOT_KEY_MODIFIERS {
    let mut m = MOD_NOREPEAT;
    for k in combo {
        if let Key::Modifier(x) = k {
            m |= match x {
                gasho_senju_core::keys::Modifier::Shift => MOD_SHIFT,
                gasho_senju_core::keys::Modifier::Ctrl => MOD_CONTROL,
                gasho_senju_core::keys::Modifier::Alt => MOD_ALT,
                gasho_senju_core::keys::Modifier::Super => MOD_WIN,
            };
        }
    }
    m
}

/// The stop key's key (not its modifiers), as a virtual key.
fn stop_vk(s: &Shared) -> Option<u16> {
    let main = s.options.stop_key.iter().find(|k| !matches!(k, Key::Modifier(_)))?;
    input::hot_key(main).ok().map(|vk| vk.0)
}

fn run(s: Arc<Shared>, ready: std::sync::mpsc::Sender<Result<(), String>>) {
    let fail = |why: String| {
        let _ = ready.send(Err(why));
    };
    let instance = match unsafe { GetModuleHandleW(None) } {
        Ok(m) => m.into(),
        Err(e) => return fail(e.to_string()),
    };
    let class = WNDCLASSW {
        lpfnWndProc: Some(proc_),
        hInstance: instance,
        lpszClassName: w!("GashoSenju"),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return fail(format!("RegisterClassW: {}", windows::core::Error::from_thread()));
    }
    // A top-level window that is never shown (not a message-only one): it hears TaskbarCreated and WM_DISPLAYCHANGE.
    let w = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("GashoSenju"),
            w!("gasho-senju"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    } {
        Ok(w) => w,
        Err(e) => return fail(format!("CreateWindowExW: {e}")),
    };
    s.hwnd.store(w.0 as isize, Ordering::SeqCst);

    let Some(vk) = stop_vk(&s) else {
        return fail("the keyboard has no key for the stop key: choose another one (--stop-key)".into());
    };
    let _ = STOP_VK.set(vk);
    if unsafe { RegisterHotKey(Some(w), HOT_KEY, modifiers(&s.options.stop_key), u32::from(vk)) }.is_err() {
        return fail("another program holds the stop key: choose another one (--stop-key)".into());
    }
    for (id, hook) in [
        (
            WH_MOUSE_LL,
            mouse_hook as unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT,
        ),
        (WH_KEYBOARD_LL, keyboard_hook),
    ] {
        if let Err(e) = unsafe { SetWindowsHookExW(id, Some(hook), Some(instance), 0) } {
            return fail(format!("cannot watch the person's input (SetWindowsHookExW): {e}"));
        }
    }
    let _ = unsafe { WTSRegisterSessionNotification(w, NOTIFY_FOR_THIS_SESSION) };
    if s.options.mark {
        add_icon(&s, Shown::Offline);
    }
    unsafe { SetTimer(Some(w), LOOK, 500, None) };
    let _ = ready.send(Ok(()));

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let _ = unsafe { WTSUnRegisterSessionNotification(w) };
}

fn touched_by_person(s: &Shared) {
    if !s.touch_posted.swap(true, Ordering::SeqCst) {
        let _ = unsafe { PostMessageW(Some(hwnd(s)), WM_TOUCHED, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Some(s) = SHARED.get()
    {
        let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
        let touch = matches!(
            wp.0 as u32,
            WM_MOUSEMOVE
                | WM_LBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_MBUTTONDOWN
                | WM_XBUTTONDOWN
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
        );
        if touch && !s.is_own(m.flags & LLMHF_INJECTED != 0, m.dwExtraInfo) {
            touched_by_person(s);
        }
    }
    unsafe { CallNextHookEx(None::<HHOOK>, code, wp, lp) }
}

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Some(s) = SHARED.get()
        && matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN)
    {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let person = !s.is_own(k.flags.contains(LLKHF_INJECTED), k.dwExtraInfo);
        // The hot key comes after its key's press: whose it was.
        if Some(&(k.vkCode as u16)) == STOP_VK.get() {
            s.stop_by_person.store(person, Ordering::SeqCst);
        }
        if person {
            touched_by_person(s);
        }
    }
    unsafe { CallNextHookEx(None::<HHOOK>, code, wp, lp) }
}

/// Tells the core whether gasho-senju waits for the person, when that changed.
fn look(s: &Shared) {
    let now = guard::needs_human(s);
    let mut told = s.told.lock().unwrap_or_else(|e| e.into_inner());
    if *told != now {
        *told = now.clone();
        drop(told);
        (s.events)(Event::NeedsHuman(now));
    }
}

/// A square of one colour, with a margin, the size of the small icons.
fn icon(rgb: [u8; 3]) -> Option<HICON> {
    let (w, h) = unsafe {
        (
            GetSystemMetrics(SM_CXSMICON).max(16),
            GetSystemMetrics(SM_CYSMICON).max(16),
        )
    };
    let margin = w / 8;
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let inside = (margin..w - margin).contains(&x) && (margin..h - margin).contains(&y);
            if inside {
                bgra.extend_from_slice(&[rgb[2], rgb[1], rgb[0], 0xff]);
            } else {
                bgra.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    let mask = vec![0u8; (((w + 15) / 16) * 2 * h) as usize];
    unsafe {
        let color: HBITMAP = CreateBitmap(w, h, 1, 32, Some(bgra.as_ptr().cast()));
        let mono: HBITMAP = CreateBitmap(w, h, 1, 1, Some(mask.as_ptr().cast()));
        let made = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mono,
            hbmColor: color,
        });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mono.into());
        made.ok()
    }
}

/// The colours of the X11 part's mark.
fn look_of(shown: Shown) -> ([u8; 3], &'static str) {
    match shown {
        Shown::Ready => ([0x2e, 0x7d, 0x32], "命令を待っています"),
        Shown::Working => ([0x15, 0x65, 0xc0], "命令をこなしています"),
        Shown::Stopped => ([0xc6, 0x28, 0x28], "止まっています"),
        Shown::NeedsHuman => ([0xef, 0x6c, 0x00], "人の操作を待っています"),
        Shown::Offline => ([0x75, 0x75, 0x75], "Gasho サーバーにつながっていません"),
    }
}

fn stop_key_name(s: &Shared) -> String {
    s.options
        .stop_key
        .iter()
        .map(|k| match k {
            Key::Modifier(m) => format!("{m:?}"),
            Key::Char(c) => c.to_ascii_uppercase().to_string(),
            Key::Named(n) => format!("{n:?}"),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn icon_data(s: &Shared, shown: Shown) -> NOTIFYICONDATAW {
    let (rgb, what) = look_of(shown);
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd(s),
        uID: ICON_ID,
        uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP,
        uCallbackMessage: WM_ICON,
        hIcon: icon(rgb).unwrap_or_default(),
        ..Default::default()
    };
    let tip = format!("gasho-senju：{what}（{} で止める・戻す）", stop_key_name(s));
    for (i, u) in tip.encode_utf16().take(d.szTip.len() - 1).enumerate() {
        d.szTip[i] = u;
    }
    d
}

fn add_icon(s: &Shared, shown: Shown) {
    let mut d = icon_data(s, shown);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        if !d.hIcon.is_invalid() {
            let _ = DestroyIcon(d.hIcon);
        }
    }
}

static LAST_SHOWN: std::sync::Mutex<Option<Shown>> = std::sync::Mutex::new(None);

fn shown_of(n: usize) -> Shown {
    match n {
        0 => Shown::Ready,
        1 => Shown::Working,
        2 => Shown::Stopped,
        3 => Shown::NeedsHuman,
        _ => Shown::Offline,
    }
}

/// Shows the state on the icon (from any thread: the window's thread changes it).
pub(crate) fn show(s: &Shared, shown: Shown) {
    if !s.options.mark {
        return;
    }
    let n = match shown {
        Shown::Ready => 0,
        Shown::Working => 1,
        Shown::Stopped => 2,
        Shown::NeedsHuman => 3,
        Shown::Offline => 4,
    };
    let _ = unsafe { PostMessageW(Some(hwnd(s)), WM_SHOW, WPARAM(n), LPARAM(0)) };
}

fn taskbar_created() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// The icon's menu: gasho-senju ends from it.
fn menu(w: HWND, s: &Shared) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let label: Vec<u16> = "gasho-senju を終わる\0".encode_utf16().collect();
        let _ = windows::Win32::UI::WindowsAndMessaging::AppendMenuW(m, MF_STRING, QUIT, PCWSTR(label.as_ptr()));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(w);
        let picked = TrackPopupMenu(
            m,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            at.x,
            at.y,
            None,
            w,
            None,
        );
        let _ = windows::Win32::UI::WindowsAndMessaging::DestroyMenu(m);
        if picked.0 as usize == QUIT {
            let d = icon_data(s, Shown::Offline);
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            if !d.hIcon.is_invalid() {
                let _ = DestroyIcon(d.hIcon);
            }
            eprintln!("gasho-senju: ended from its icon");
            std::process::exit(0);
        }
    }
}

unsafe extern "system" fn proc_(w: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(s) = SHARED.get() else {
        return unsafe { DefWindowProcW(w, msg, wp, lp) };
    };
    match msg {
        WM_TOUCHED => {
            s.touch_posted.store(false, Ordering::SeqCst);
            (s.events)(Event::Touched);
        }
        WM_HOTKEY if wp.0 as i32 == HOT_KEY => {
            let person = s.stop_by_person.load(Ordering::SeqCst);
            (s.events)(Event::StopKey { person });
        }
        WM_SHOW => {
            let shown = shown_of(wp.0);
            *LAST_SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(shown);
            let d = icon_data(s, shown);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
                if !d.hIcon.is_invalid() {
                    let _ = DestroyIcon(d.hIcon);
                }
            }
        }
        WM_ICON => {
            // NOTIFYICON_VERSION_4: the event in the low word of lParam.
            let event = (lp.0 as u32) & 0xffff;
            if event == WM_CONTEXTMENU || event == WM_RBUTTONUP {
                menu(w, s);
            }
        }
        WM_TIMER if wp.0 == LOOK => look(s),
        WM_DISPLAYCHANGE => (s.events)(Event::ScreensChanged),
        WM_WTSSESSION_CHANGE => {
            let why = match wp.0 {
                WTS_SESSION_LOCK => Some(Some(
                    "画面がロックされています。gasho-senju はロック画面を操作しません。人がロックを外してください。",
                )),
                WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => Some(Some(
                    "このセッションは画面につながっていません（リモート デスクトップが切れたなど）。人がつなぎ直してください。",
                )),
                WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => Some(None),
                _ => None,
            };
            if let Some(why) = why {
                *s.locked.lock().unwrap_or_else(|e| e.into_inner()) = why.map(str::to_string);
                look(s);
                (s.events)(Event::ScreensChanged);
            }
        }
        m if m == taskbar_created() && s.options.mark => {
            let shown = LAST_SHOWN
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or(Shown::Offline);
            add_icon(s, shown);
        }
        _ => return unsafe { DefWindowProcW(w, msg, wp, lp) },
    }
    LRESULT(0)
}
