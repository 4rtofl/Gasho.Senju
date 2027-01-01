// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The thread of the hidden window: the low-level hooks that tell the person's input from gasho-senju's, the stop key
//! (a hot key, which the windows never get), the icon in the notification area, its menu and its notifications, the
//! session's lock, the screens' changes, and a look every half second at whether gasho-senju waits for the person.
use std::sync::atomic::{AtomicI32, AtomicU16, Ordering};
use std::sync::{Arc, OnceLock};

use gasho_senju_core::keys::{Combo, Key};
use gasho_senju_core::platform::{Event, Shown};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HBITMAP};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallNextHookEx, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, HC_ACTION, HHOOK, HICON, HMENU,
    ICONINFO, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MENU_ITEM_FLAGS, MF_CHECKED, MF_DISABLED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MSG, MSLLHOOKSTRUCT, PostMessageW, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON,
    SM_CYSMICON, SendMessageW, SetForegroundWindow, SetTimer, SetWindowsHookExW, TPM_BOTTOMALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOW_EX_STYLE, WM_APP,
    WM_CONTEXTMENU, WM_DISPLAYCHANGE, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_TIMER,
    WM_WTSSESSION_CHANGE, WM_XBUTTONDOWN, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use crate::{Pick, Shared, guard, input, ui};

/// The hooks are functions without a context of their own: there is one Windows part a process.
static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
/// The stop key's key, as a virtual key: the keyboard hook tells whose press of it the hot key came after.
static STOP_VK: AtomicU16 = AtomicU16::new(0);
/// Which of `HOT_KEYS` the stop key has.
static STOP_ID: AtomicI32 = AtomicI32::new(HOT_KEYS[0]);

const WM_TOUCHED: u32 = WM_APP + 1;
const WM_SHOW: u32 = WM_APP + 2;
const WM_ICON: u32 = WM_APP + 3;
/// A notification to show: lParam is a `Box<Note>`'s.
const WM_NOTE: u32 = WM_APP + 4;
/// The stop key to change to: lParam points to a `ChangeKey` (sent, not posted: the sender waits).
const WM_STOP_KEY: u32 = WM_APP + 5;
/// The stop key's ids as a hot key: a new stop key takes the one that the old one does not have.
const HOT_KEYS: [i32; 2] = [1, 2];
const ICON_ID: u32 = 1;
const LOOK: usize = 1;

// The menu's items.
const QUIT: usize = 1;
const STATE: usize = 2;
const STOP: usize = 10;
const RESUME: usize = 11;
const STOP_KEY: usize = 12;
const MARK: usize = 13;
const TOUCH_STOP: usize = 14;
const LOG: usize = 15;
const AT_LOGON: usize = 16;
const REGISTER: usize = 17;
const RECONNECT: usize = 18;

struct Note {
    title: String,
    text: String,
    warning: bool,
}

struct ChangeKey {
    combo: Combo,
    result: Option<Result<(), String>>,
}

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

/// A stop key's key (not its modifiers), as a virtual key.
pub(crate) fn stop_vk(combo: &[Key]) -> Option<u16> {
    let main = combo.iter().find(|k| !matches!(k, Key::Modifier(_)))?;
    input::hot_key(main, input::layout_in_front()).ok().map(|vk| vk.0)
}

/// Holds `combo` as the hot key `id` of the window `w` (on its thread).
fn hold(w: HWND, id: i32, combo: &[Key]) -> Result<u16, String> {
    let vk = stop_vk(combo).ok_or("the keyboard has no key for the stop key: choose another one (--stop-key)")?;
    unsafe { RegisterHotKey(Some(w), id, modifiers(combo), u32::from(vk)) }
        .map_err(|_| "another program holds the stop key: choose another one (--stop-key)".to_string())?;
    Ok(vk)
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
    let title = ui::wide(&match &s.options.instance {
        Some(i) => format!("gasho-senju {i}"),
        None => "gasho-senju".into(),
    });
    let w = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("GashoSenju"),
            PCWSTR(title.as_ptr()),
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

    match hold(w, STOP_ID.load(Ordering::SeqCst), &s.stop_key()) {
        Ok(vk) => STOP_VK.store(vk, Ordering::SeqCst),
        Err(e) => return fail(e),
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
    add_icon(&s, Shown::Offline);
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
    if s.touch_stops() && !s.touch_posted.swap(true, Ordering::SeqCst) {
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
        if k.vkCode as u16 == STOP_VK.load(Ordering::SeqCst) {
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

/// A square of one colour, with a margin, the size of the small icons; only its outline when `hollow`.
fn icon(rgb: [u8; 3], hollow: bool) -> Option<HICON> {
    let (w, h) = unsafe {
        (
            GetSystemMetrics(SM_CXSMICON).max(16),
            GetSystemMetrics(SM_CYSMICON).max(16),
        )
    };
    let margin = w / 8;
    let line = (w / 8).max(2);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut inside = (margin..w - margin).contains(&x) && (margin..h - margin).contains(&y);
            if hollow {
                inside &= !((margin + line..w - margin - line).contains(&x)
                    && (margin + line..h - margin - line).contains(&y));
            }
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

/// The stop key for people: "Ctrl+Alt+Shift+S".
pub(crate) fn key_name(combo: &[Key]) -> String {
    combo
        .iter()
        .map(|k| match k {
            Key::Modifier(gasho_senju_core::keys::Modifier::Super) => "Win".to_string(),
            Key::Modifier(m) => format!("{m:?}"),
            Key::Char(c) => c.to_ascii_uppercase().to_string(),
            Key::Named(n) => format!("{n:?}"),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn stop_key_name(s: &Shared) -> String {
    key_name(&s.stop_key())
}

/// Copies `text` into a fixed field of a Win32 structure, cut to fit with its NUL.
fn put(field: &mut [u16], text: &str) {
    let n = field.len() - 1;
    for (i, u) in text.encode_utf16().take(n).enumerate() {
        field[i] = u;
    }
}

fn icon_data(s: &Shared, shown: Shown) -> NOTIFYICONDATAW {
    let mark = s.mark.load(Ordering::SeqCst);
    let (rgb, what) = if mark { look_of(shown) } else { ([0x9e, 0x9e, 0x9e], "") };
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd(s),
        uID: ICON_ID,
        uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP,
        uCallbackMessage: WM_ICON,
        hIcon: icon(rgb, !mark).unwrap_or_default(),
        ..Default::default()
    };
    let tip = if mark {
        format!("gasho-senju：{what}（{} で止める・戻す）", stop_key_name(s))
    } else {
        format!("gasho-senju（{} で止める・戻す）", stop_key_name(s))
    };
    put(&mut d.szTip, &tip);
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

fn last_shown() -> Shown {
    LAST_SHOWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .unwrap_or(Shown::Offline)
}

/// Draws the icon again as it is (the mark was turned on or off).
pub(crate) fn refresh(s: &Shared) {
    show(s, last_shown());
}

/// Shows the state on the icon (from any thread: the window's thread changes it).
pub(crate) fn show(s: &Shared, shown: Shown) {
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

/// Tells the person something, as a notification of the icon (from any thread).
pub(crate) fn notify(s: &Shared, title: &str, text: &str, warning: bool) {
    let note = Box::into_raw(Box::new(Note {
        title: title.to_string(),
        text: text.to_string(),
        warning,
    }));
    if unsafe { PostMessageW(Some(hwnd(s)), WM_NOTE, WPARAM(0), LPARAM(note as isize)) }.is_err() {
        drop(unsafe { Box::from_raw(note) });
    }
}

fn show_note(s: &Shared, note: &Note) {
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd(s),
        uID: ICON_ID,
        uFlags: NIF_INFO,
        dwInfoFlags: if note.warning { NIIF_WARNING } else { NIIF_INFO },
        ..Default::default()
    };
    put(&mut d.szInfoTitle, &note.title);
    put(&mut d.szInfo, &note.text);
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
}

/// Makes `combo` the stop key: the window's thread holds the hot key (from any thread; it waits for the answer).
pub(crate) fn set_stop_key(s: &Shared, combo: Combo) -> Result<(), String> {
    let mut change = ChangeKey { combo, result: None };
    unsafe {
        SendMessageW(
            hwnd(s),
            WM_STOP_KEY,
            Some(WPARAM(0)),
            Some(LPARAM(&mut change as *mut ChangeKey as isize)),
        )
    };
    change
        .result
        .unwrap_or_else(|| Err("the window's thread did not answer".into()))
}

/// On the window's thread: holds the new stop key, and only then lets the old one go, so that there is always one.
fn change_stop_key(w: HWND, s: &Shared, combo: &[Key]) -> Result<(), String> {
    let held = (modifiers(&s.stop_key()), STOP_VK.load(Ordering::SeqCst));
    // Windows does not hold the same keys twice, not even for one window.
    if stop_vk(combo).map(|vk| (modifiers(combo), vk)) != Some(held) {
        let old = STOP_ID.load(Ordering::SeqCst);
        let new = if old == HOT_KEYS[0] { HOT_KEYS[1] } else { HOT_KEYS[0] };
        let vk = hold(w, new, combo)?;
        STOP_VK.store(vk, Ordering::SeqCst);
        STOP_ID.store(new, Ordering::SeqCst);
        let _ = unsafe { UnregisterHotKey(Some(w), old) };
    }
    *s.stop_key.lock().unwrap_or_else(|e| e.into_inner()) = combo.to_vec();
    refresh(s);
    Ok(())
}

fn add(m: HMENU, flags: MENU_ITEM_FLAGS, id: usize, label: &str) {
    let label = ui::wide(label);
    let _ = unsafe { AppendMenuW(m, flags, id, PCWSTR(label.as_ptr())) };
}

fn separator(m: HMENU) {
    let _ = unsafe { AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null()) };
}

fn checked(on: bool) -> MENU_ITEM_FLAGS {
    if on { MF_STRING | MF_CHECKED } else { MF_STRING }
}

/// The icon's menu: the state, stopping and starting, the settings, registering again, and ending gasho-senju.
fn menu(w: HWND, s: &Shared) {
    let Ok(m) = (unsafe { CreatePopupMenu() }) else { return };
    let program = s.options.menu.as_ref();
    let state = program.map(|p| p.state());
    if let Some(st) = &state {
        add(m, MF_STRING | MF_GRAYED | MF_DISABLED, STATE, &st.line);
        separator(m);
        if st.stopped {
            add(m, MF_STRING, RESUME, "再開する");
        } else {
            add(m, MF_STRING, STOP, "止める");
        }
        add(
            m,
            MF_STRING,
            STOP_KEY,
            &format!("止めるキーを変える...（{}）", stop_key_name(s)),
        );
        separator(m);
        add(m, checked(s.mark.load(Ordering::SeqCst)), MARK, "印を出す");
        add(
            m,
            checked(s.touch_stop.load(Ordering::SeqCst)),
            TOUCH_STOP,
            "人が触れたら止まる",
        );
        add(m, checked(st.log), LOG, "ログを書く");
        add(m, checked(st.at_logon), AT_LOGON, "ログオン時に起動する");
        separator(m);
        if st.reconnect {
            add(m, MF_STRING, RECONNECT, "つなぎ直す");
        }
        add(m, MF_STRING, REGISTER, "登録し直す...");
        separator(m);
    }
    add(m, MF_STRING, QUIT, "gasho-senju を終わる");
    let mut at = POINT::default();
    let picked = unsafe {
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
        let _ = DestroyMenu(m);
        picked.0 as usize
    };
    let pick = match (picked, &state) {
        (QUIT, _) => {
            remove_icon(s);
            gasho_senju_core::log_info!("ended from its icon");
            std::process::exit(0);
        }
        (_, None) => return,
        (STOP, _) => Pick::Stop,
        (RESUME, _) => Pick::Resume,
        (STOP_KEY, _) => Pick::StopKey,
        (MARK, _) => Pick::Mark(!s.mark.load(Ordering::SeqCst)),
        (TOUCH_STOP, _) => Pick::TouchStop(!s.touch_stop.load(Ordering::SeqCst)),
        (LOG, Some(st)) => Pick::Log(!st.log),
        (AT_LOGON, Some(st)) => Pick::AtLogon(!st.at_logon),
        (REGISTER, _) => Pick::Register,
        (RECONNECT, _) => Pick::Reconnect,
        _ => return,
    };
    if let Some(p) = program {
        p.pick(pick);
    }
}

/// Takes the icon away (gasho-senju ends).
pub(crate) fn remove_icon(s: &Shared) {
    let d = icon_data(s, Shown::Offline);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &d);
        if !d.hIcon.is_invalid() {
            let _ = DestroyIcon(d.hIcon);
        }
    }
}

/// What a second gasho-senju posts the first's window (see `app::single`).
pub(crate) fn running_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("GashoSenju.AlreadyRunning")) })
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
        WM_HOTKEY if HOT_KEYS.contains(&(wp.0 as i32)) => {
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
            // NOTIFYICON_VERSION_4: the event in the low word of lParam. The left button opens the menu too: the icon
            // has nothing else to do.
            let event = (lp.0 as u32) & 0xffff;
            if event == WM_CONTEXTMENU || event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                menu(w, s);
            }
        }
        WM_NOTE => {
            let note = unsafe { Box::from_raw(lp.0 as *mut Note) };
            show_note(s, &note);
        }
        WM_STOP_KEY => {
            let change = unsafe { &mut *(lp.0 as *mut ChangeKey) };
            change.result = Some(change_stop_key(w, s, &change.combo));
        }
        m if m == running_message() => notify(
            s,
            "gasho-senju はもう動いています",
            "通知領域の gasho-senju のアイコンから、止める・設定を変える・終わる、ができます。",
            false,
        ),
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
        m if m == taskbar_created() => add_icon(s, last_shown()),
        _ => return unsafe { DefWindowProcW(w, msg, wp, lp) },
    }
    LRESULT(0)
}
