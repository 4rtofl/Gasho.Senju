// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Small windows of a few controls (the one to register, the one to choose the stop key), without a resource file: a
//! window of the system's look (the message font, at the DPI of its screen), with Tab between its controls, Enter for
//! its default button and Esc for "やめる". Each runs its own message loop, on the thread that opens it.
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, CreateFontIndirectW, DeleteObject, GetMonitorInfoW, GetSysColorBrush, HBRUSH, HDC, HFONT,
    InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos,
    GetDlgCtrlID, GetDlgItem, GetMessageW, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, HMENU,
    HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IsDialogMessageW, LoadCursorW, MSG, NONCLIENTMETRICSW, PostQuitMessage,
    RegisterClassW, SPI_GETNONCLIENTMETRICS, SW_SHOW, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, WA_INACTIVE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_NCCREATE, WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_CONTROLPARENT, WS_EX_DLGMODALFRAME, WS_OVERLAPPED,
    WS_SYSMENU, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

/// `text` as a NUL-terminated UTF-16 string.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The buttons that Enter and Esc press (IsDialogMessage's IDOK and IDCANCEL).
pub(crate) const OK: i32 = 1;
pub(crate) const CANCEL: i32 = 2;

/// What a window does with its buttons and its own messages.
pub(crate) trait Handler {
    /// A button was pressed (or Enter, `OK`; Esc and closing the window, `CANCEL`).
    fn command(&mut self, form: &Form, id: i32);
    /// A message of WM_APP or above: from the window's own threads.
    fn app(&mut self, _form: &Form, _msg: u32, _wp: WPARAM, _lp: LPARAM) {}
    /// The colour of a label's text, if not the system's.
    fn text_color(&self, _id: i32) -> Option<COLORREF> {
        None
    }
}

/// A window being made, or made.
pub(crate) struct Form {
    pub hwnd: HWND,
    pub dpi: u32,
    font: HFONT,
}

struct Slot {
    form: Form,
    handler: RefCell<Box<dyn Handler>>,
    /// The control that had the focus when the window was last left: it gets it back.
    focus: Cell<HWND>,
}

const CLASS: PCWSTR = w!("GashoSenjuForm");

fn class() -> Result<(), String> {
    static DONE: OnceLock<Result<(), String>> = OnceLock::new();
    DONE.get_or_init(|| {
        let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
        let c = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            hbrBackground: unsafe { GetSysColorBrush(COLOR_WINDOW) },
            ..Default::default()
        };
        if unsafe { RegisterClassW(&c) } == 0 {
            return Err(format!("RegisterClassW: {}", windows::core::Error::from_thread()));
        }
        Ok(())
    })
    .clone()
}

/// The message font of the system, at `dpi`.
fn message_font(dpi: u32) -> HFONT {
    let mut m = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    let read = unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            m.cbSize,
            Some((&mut m as *mut NONCLIENTMETRICSW).cast()),
            0,
            dpi,
        )
    };
    if read.is_err() {
        return HFONT::default();
    }
    unsafe { CreateFontIndirectW(&m.lfMessageFont) }
}

impl Form {
    /// `v` pixels at 96 DPI, at this window's.
    pub fn px(&self, v: i32) -> i32 {
        (i64::from(v) * i64::from(self.dpi) / 96) as i32
    }

    /// A child control at `x`, `y` (of 96 DPI) with the window's font.
    #[allow(clippy::too_many_arguments)]
    pub fn control(
        &self,
        class: PCWSTR,
        text: &str,
        style: WINDOW_STYLE,
        ex: WINDOW_EX_STYLE,
        (x, y, w, h): (i32, i32, i32, i32),
        id: i32,
    ) -> HWND {
        let text = wide(text);
        let instance = unsafe { GetModuleHandleW(None) }.ok().map(Into::into);
        let c = unsafe {
            CreateWindowExW(
                ex,
                class,
                PCWSTR(text.as_ptr()),
                WS_CHILD | WS_VISIBLE | style,
                self.px(x),
                self.px(y),
                self.px(w),
                self.px(h),
                Some(self.hwnd),
                Some(HMENU(id as isize as *mut _)),
                instance,
                None,
            )
        }
        .unwrap_or_default();
        unsafe {
            SendMessageW(c, WM_SETFONT, Some(WPARAM(self.font.0 as usize)), Some(LPARAM(1)));
        }
        c
    }

    pub fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(self.hwnd), id) }.unwrap_or_default()
    }

    pub fn text(&self, id: i32) -> String {
        let c = self.item(id);
        let n = unsafe { GetWindowTextLengthW(c) }.max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = unsafe { GetWindowTextW(c, &mut buf) }.max(0) as usize;
        String::from_utf16_lossy(&buf[..got])
    }

    pub fn set_text(&self, id: i32, text: &str) {
        let text = wide(text);
        let item = self.item(id);
        let _ = unsafe { SetWindowTextW(item, PCWSTR(text.as_ptr())) };
        // Drawn again once the handler is done: a label redraws itself as it gets its text, while the handler that
        // knows its colour is still busy.
        let _ = unsafe { InvalidateRect(Some(item), None, true) };
    }

    pub fn enable(&self, id: i32, on: bool) {
        let _ = unsafe { EnableWindow(self.item(id), on) };
    }

    pub fn focus(&self, id: i32) {
        let _ = unsafe { SetFocus(Some(self.item(id))) };
    }

    /// Closes the window: its message loop ends.
    pub fn close(&self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// Opens a window titled `title` with a client area of `size` (at 96 DPI), on the screen of the pointer, in front:
/// `build` makes its controls and says which one has the focus first. Then runs its message loop until it closes.
pub(crate) fn run(
    title: &str,
    size: (i32, i32),
    build: impl FnOnce(&Form) -> i32,
    handler: Box<dyn Handler>,
) -> Result<(), String> {
    class()?;
    let title_w = wide(title);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    let ex = WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT;
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    let slot = Box::into_raw(Box::new(Slot {
        form: Form {
            hwnd: HWND::default(),
            dpi: 96,
            font: HFONT::default(),
        },
        handler: RefCell::new(handler),
        focus: Cell::new(HWND::default()),
    }));
    let instance = unsafe { GetModuleHandleW(None) }.ok().map(Into::into);
    // Made where the pointer is, so that its DPI is that screen's; moved to the middle of the screen once its size is
    // known.
    let made = unsafe {
        CreateWindowExW(
            ex,
            CLASS,
            PCWSTR(title_w.as_ptr()),
            style,
            at.x,
            at.y,
            1,
            1,
            None,
            None,
            instance,
            Some(slot as *const _),
        )
    };
    let hwnd = match made {
        Ok(h) => h,
        Err(e) => {
            drop(unsafe { Box::from_raw(slot) });
            return Err(format!("CreateWindowExW: {e}"));
        }
    };
    {
        let s = unsafe { &mut *slot };
        s.form.hwnd = hwnd;
        s.form.dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        s.form.font = message_font(s.form.dpi);
        let first = build(&s.form);
        s.focus.set(s.form.item(first));
        let dpi = s.form.dpi;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: s.form.px(size.0),
            bottom: s.form.px(size.1),
        };
        let _ = unsafe { AdjustWindowRectExForDpi(&mut r, style, false, ex, dpi) };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) };
        let work = if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            }
        };
        let x = work.left + ((work.right - work.left) - w).max(0) / 2;
        let y = work.top + ((work.bottom - work.top) - h).max(0) / 2;
        unsafe {
            let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER);
            let _ = ShowWindow(hwnd, SW_SHOW);
            // Over the other windows even when Windows does not let it in front (opened by gasho-senju itself, after
            // the Gasho server turned it away): topmost for a moment, then not.
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(s.focus.get()));
        }
    }
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        unsafe {
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    let s = unsafe { Box::from_raw(slot) };
    if !s.form.font.is_invalid() {
        let _ = unsafe { DeleteObject(s.form.font.into()) };
    }
    Ok(())
}

fn slot(w: HWND) -> Option<&'static Slot> {
    let p = unsafe { GetWindowLongPtrW(w, GWLP_USERDATA) } as *const Slot;
    (!p.is_null()).then(|| unsafe { &*p })
}

unsafe extern "system" fn proc_(w: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = unsafe { &*(lp.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(w, GWLP_USERDATA, create.lpCreateParams as isize) };
        return unsafe { DefWindowProcW(w, msg, wp, lp) };
    }
    let Some(s) = slot(w) else {
        return unsafe { DefWindowProcW(w, msg, wp, lp) };
    };
    match msg {
        // A button's click (BN_CLICKED, 0), or Enter and Esc: not the edit boxes' notifications.
        WM_COMMAND if (wp.0 >> 16) & 0xffff == 0 => {
            if let Ok(mut h) = s.handler.try_borrow_mut() {
                h.command(&s.form, (wp.0 & 0xffff) as i32);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                s.focus.set(unsafe { GetFocus() });
            } else if !s.focus.get().is_invalid() {
                let _ = unsafe { SetFocus(Some(s.focus.get())) };
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut h) = s.handler.try_borrow_mut() {
                h.command(&s.form, CANCEL);
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            let dc = HDC(wp.0 as *mut _);
            let id = unsafe { GetDlgCtrlID(HWND(lp.0 as *mut _)) };
            unsafe {
                let _ = SetBkMode(dc, TRANSPARENT);
                if let Some(c) = s.handler.try_borrow().ok().and_then(|h| h.text_color(id)) {
                    let _ = SetTextColor(dc, c);
                }
            }
            let brush: HBRUSH = unsafe { GetSysColorBrush(COLOR_WINDOW) };
            LRESULT(brush.0 as isize)
        }
        // The slot is freed by `run` once the loop ends: a button's handler may close the window while it runs.
        WM_DESTROY => {
            unsafe { SetWindowLongPtrW(w, GWLP_USERDATA, 0) };
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        m if m >= WM_APP => {
            if let Ok(mut h) = s.handler.try_borrow_mut() {
                h.app(&s.form, m, wp, lp);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(w, msg, wp, lp) },
    }
}
