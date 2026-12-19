// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The window to register gasho-senju with the Gasho server: its URL, the registration code (from Gasho's
//! 「端末」 screen) and the name. The code is exchanged on a thread of its own, so that the window stays alive meanwhile;
//! a failure is shown in the window, which stays open to try again.
use std::sync::{Arc, Mutex};

use gasho_senju_core::credentials::Credentials;
use windows::Win32::Foundation::{COLORREF, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, ES_AUTOHSCROLL, PostMessageW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WS_BORDER,
    WS_EX_CLIENTEDGE, WS_TABSTOP,
};
use windows::core::w;

use crate::ui::{self, CANCEL, Form, Handler, OK};

/// The window's controls (tests find them by these).
pub const SERVER: i32 = 101;
pub const CODE: i32 = 102;
pub const NAME: i32 = 103;
pub const STATUS: i32 = 104;
/// The title of the window (its class is the small windows' own, `GashoSenjuForm`).
pub const TITLE: &str = "gasho-senju を登録する";

/// The exchange's answer: lParam is a `Box<Result<Credentials, String>>`'s.
const WM_DONE: u32 = WM_APP + 1;

/// What the window starts with.
#[derive(Clone, Debug, Default)]
pub struct Registering {
    pub server: String,
    pub name: String,
    /// gasho-senju has a registration already (the menu's "登録し直す"): it is kept unless this one is made.
    pub again: bool,
    /// Why the window is open, if not for the first registration (the Gasho server forgot the registration).
    pub why: Option<String>,
}

/// Exchanges a code for a registration and keeps it: the Gasho server's URL, the code and the name.
pub type Register = Arc<dyn Fn(&str, &str, &str) -> Result<Credentials, String> + Send + Sync>;

struct Reg {
    register: Register,
    busy: bool,
    error: bool,
    done: Arc<Mutex<Option<Credentials>>>,
}

impl Handler for Reg {
    fn command(&mut self, form: &Form, id: i32) {
        match id {
            OK if !self.busy => {
                let (server, code, name) = (
                    form.text(SERVER).trim().to_string(),
                    form.text(CODE).trim().to_string(),
                    form.text(NAME).trim().to_string(),
                );
                if server.is_empty() || code.is_empty() || name.is_empty() {
                    self.error = true;
                    form.set_text(STATUS, "Gasho サーバーの URL・登録のコード・名前を入れてください。");
                    return;
                }
                self.busy = true;
                self.error = false;
                form.set_text(STATUS, "登録しています...");
                form.enable(OK, false);
                let register = self.register.clone();
                let to = form.hwnd.0 as isize;
                std::thread::spawn(move || {
                    let done = Box::into_raw(Box::new(register(&server, &code, &name)));
                    let posted = unsafe {
                        PostMessageW(
                            Some(windows::Win32::Foundation::HWND(to as *mut _)),
                            WM_DONE,
                            WPARAM(0),
                            LPARAM(done as isize),
                        )
                    };
                    // The window was closed meanwhile.
                    if posted.is_err() {
                        drop(unsafe { Box::from_raw(done) });
                    }
                });
            }
            CANCEL => form.close(),
            _ => {}
        }
    }

    fn app(&mut self, form: &Form, msg: u32, _wp: WPARAM, lp: LPARAM) {
        if msg != WM_DONE {
            return;
        }
        let result = unsafe { Box::from_raw(lp.0 as *mut Result<Credentials, String>) };
        self.busy = false;
        match *result {
            Ok(c) => {
                *self.done.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
                form.close();
            }
            Err(e) => {
                self.error = true;
                form.set_text(STATUS, &format!("登録できませんでした：{e}"));
                form.enable(OK, true);
                form.focus(CODE);
            }
        }
    }

    fn text_color(&self, id: i32) -> Option<COLORREF> {
        (id == STATUS && self.error).then_some(COLORREF(0x0028_28c6))
    }
}

/// Opens the window on this thread and waits until it closes: the registration made (and kept by `register`), or none
/// (the person closed the window).
pub fn register_window(start: Registering, register: Register) -> Option<Credentials> {
    let done = Arc::new(Mutex::new(None));
    let handler = Reg {
        register,
        busy: false,
        error: start.why.is_some(),
        done: done.clone(),
    };
    let intro = if start.again {
        "Gasho の「端末」の画面で作った登録のコードで、この機械を登録し直します。登録できるまでは、今の登録のままです。"
    } else {
        "Gasho の「端末」の画面で作った登録のコードで、この機械を Gasho サーバーに登録します。登録すると、通知領域に常駐して Gasho サーバーにつなぎます。"
    };
    let label = WINDOW_STYLE(0x80); // SS_NOPREFIX: "&" is shown as it is.
    let edit = WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
    let (width, margin) = (460, 16);
    let field = width - margin * 2;
    let built = ui::run(
        TITLE,
        (width, 340),
        |f: &Form| {
            let none = WINDOW_EX_STYLE(0);
            f.control(w!("STATIC"), intro, label, none, (margin, 14, field, 40), 100);
            f.control(
                w!("STATIC"),
                "Gasho サーバーの URL",
                label,
                none,
                (margin, 64, field, 20),
                110,
            );
            f.control(
                w!("EDIT"),
                &start.server,
                edit,
                WS_EX_CLIENTEDGE,
                (margin, 86, field, 26),
                SERVER,
            );
            f.control(w!("STATIC"), "登録のコード", label, none, (margin, 122, field, 20), 111);
            f.control(w!("EDIT"), "", edit, WS_EX_CLIENTEDGE, (margin, 144, field, 26), CODE);
            f.control(
                w!("STATIC"),
                "名前（Gasho に出る、この機械の名前）",
                label,
                none,
                (margin, 180, field, 20),
                112,
            );
            f.control(
                w!("EDIT"),
                &start.name,
                edit,
                WS_EX_CLIENTEDGE,
                (margin, 202, field, 26),
                NAME,
            );
            f.control(
                w!("STATIC"),
                start.why.as_deref().unwrap_or(""),
                label,
                none,
                (margin, 238, field, 44),
                STATUS,
            );
            let (bw, bh, by) = (104, 30, 294);
            f.control(
                w!("BUTTON"),
                "登録する",
                WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
                none,
                (width - margin - bw * 2 - 8, by, bw, bh),
                OK,
            );
            f.control(
                w!("BUTTON"),
                "やめる",
                WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                none,
                (width - margin - bw, by, bw, bh),
                CANCEL,
            );
            if start.server.is_empty() { SERVER } else { CODE }
        },
        Box::new(handler),
    );
    if let Err(e) = built {
        eprintln!("gasho-senju: the window to register did not open: {e}");
        return None;
    }
    done.lock().unwrap_or_else(|e| e.into_inner()).take()
}
