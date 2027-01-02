// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The window to choose the stop key: Windows' hot key control (msctls_hotkey32), which takes the keys the person
//! presses as they are. Ctrl or Alt is needed with them (a key alone, or with Shift only, would be taken from typing),
//! and the Windows key cannot be chosen there (`--stop-key` still takes it).
use std::sync::{Arc, Mutex};

use gasho_senju_core::keys::{self, Combo, Key, Modifier};
use windows::Win32::Foundation::{COLORREF, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{
    HKM_GETHOTKEY, HKM_SETHOTKEY, HOTKEY_CLASSW, HOTKEYF_ALT, HOTKEYF_CONTROL, HOTKEYF_SHIFT, ICC_HOTKEY_CLASS,
    INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, SendMessageW, WINDOW_EX_STYLE, WINDOW_STYLE, WS_EX_CLIENTEDGE, WS_TABSTOP,
};
use windows::core::w;

use crate::shell::{key_name, stop_vk};
use crate::ui::{self, CANCEL, Form, Handler, OK};

pub const KEYS: i32 = 201;
pub const STATUS: i32 = 202;
pub const TITLE: &str = "止めるキーを変える";

/// Makes the keys the stop key, or says why not.
pub type Apply = Box<dyn Fn(Combo) -> Result<(), String>>;

/// A virtual key as `--stop-key` names it, if it can be the stop key's key.
pub(crate) fn vk_name(vk: u16) -> Option<String> {
    let named = |n: &str| Some(n.to_string());
    match vk {
        0x41..=0x5a => Some(char::from(vk as u8).to_ascii_lowercase().to_string()),
        0x30..=0x39 => Some(char::from(vk as u8).to_string()),
        0x70..=0x87 => Some(format!("f{}", vk - 0x6f)),
        0x08 => named("backspace"),
        0x09 => named("tab"),
        0x0d => named("return"),
        0x13 => named("pause"),
        0x1b => named("escape"),
        0x20 => named("space"),
        0x21 => named("page_up"),
        0x22 => named("page_down"),
        0x23 => named("end"),
        0x24 => named("home"),
        0x25 => named("left"),
        0x26 => named("up"),
        0x27 => named("right"),
        0x28 => named("down"),
        0x2c => named("print"),
        0x2d => named("insert"),
        0x2e => named("delete"),
        // The keys of punctuation (VK_OEM_*): the character the keyboard's layout gives them.
        0xba..=0xc0 | 0xdb..=0xdf | 0xe2 => {
            let c = char::from_u32(unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) } & 0x7fff)?;
            char_name(c)
        }
        _ => None,
    }
}

/// A character's key as `--stop-key` names it.
fn char_name(c: char) -> Option<String> {
    let n = match c {
        '+' => "plus",
        '-' => "minus",
        ',' => "comma",
        '.' => "period",
        '/' => "slash",
        '\\' => "backslash",
        ';' => "semicolon",
        '\'' => "apostrophe",
        '`' => "grave",
        '[' => "bracketleft",
        ']' => "bracketright",
        '=' => "equal",
        c if c.is_ascii_graphic() => return Some(c.to_string()),
        _ => return None,
    };
    Some(n.to_string())
}

/// The hot key control's value (its virtual key, and HOTKEYF_* above it) as `--stop-key` takes it, or why it cannot be
/// the stop key.
pub(crate) fn keys_of(vk: u16, mods: u32) -> Result<String, &'static str> {
    if vk == 0 {
        return Err("止めるキーにする組み合わせを、上の欄で押してください。");
    }
    if mods & (HOTKEYF_CONTROL | HOTKEYF_ALT) == 0 {
        return Err("Ctrl か Alt を含む組み合わせにしてください（ほかのキーだけでは、字を打つのと区別できません）。");
    }
    let key = vk_name(vk).ok_or("このキーは止めるキーに使えません。ほかのキーを選んでください。")?;
    let mut parts = Vec::new();
    if mods & HOTKEYF_CONTROL != 0 {
        parts.push("ctrl".to_string());
    }
    if mods & HOTKEYF_ALT != 0 {
        parts.push("alt".to_string());
    }
    if mods & HOTKEYF_SHIFT != 0 {
        parts.push("shift".to_string());
    }
    parts.push(key);
    Ok(parts.join("+"))
}

struct Choose {
    apply: Apply,
    error: bool,
    done: Arc<Mutex<Option<String>>>,
}

impl Handler for Choose {
    fn command(&mut self, form: &Form, id: i32) {
        match id {
            OK => {
                let v = unsafe { SendMessageW(form.item(KEYS), HKM_GETHOTKEY, None, None) }.0 as u32;
                let chosen = keys_of((v & 0xff) as u16, (v >> 8) & 0xff)
                    .map_err(str::to_string)
                    .and_then(|text| {
                        let combo = keys::parse_combo(&text)?;
                        (self.apply)(combo).map(|_| text)
                    });
                match chosen {
                    Ok(text) => {
                        *self.done.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
                        form.close();
                    }
                    Err(e) => {
                        self.error = true;
                        let why = if e.contains("another program holds") {
                            "この組み合わせは、ほかのプログラムが使っています。ほかの組み合わせを選んでください。"
                                .to_string()
                        } else {
                            e
                        };
                        form.set_text(STATUS, &why);
                        form.focus(KEYS);
                    }
                }
            }
            CANCEL => form.close(),
            _ => {}
        }
    }

    fn text_color(&self, id: i32) -> Option<COLORREF> {
        (id == STATUS && self.error).then_some(COLORREF(0x0028_28c6))
    }
}

/// The hot key control's value of `combo`.
fn value_of(combo: &[Key]) -> usize {
    let Some(vk) = stop_vk(combo) else { return 0 };
    let mut mods = 0;
    for k in combo {
        mods |= match k {
            Key::Modifier(Modifier::Ctrl) => HOTKEYF_CONTROL,
            Key::Modifier(Modifier::Alt) => HOTKEYF_ALT,
            Key::Modifier(Modifier::Shift) => HOTKEYF_SHIFT,
            _ => 0,
        };
    }
    usize::from(vk & 0xff) | ((mods as usize) << 8)
}

/// Opens the window on this thread and waits until it closes: the keys chosen (made the stop key by `apply`), as
/// `--stop-key` takes them, or none.
pub fn stop_key_window(current: &Combo, apply: Apply) -> Option<String> {
    let init = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_HOTKEY_CLASS,
    };
    let _ = unsafe { InitCommonControlsEx(&init) };
    let done = Arc::new(Mutex::new(None));
    let handler = Choose {
        apply,
        error: false,
        done: done.clone(),
    };
    let intro = format!(
        "止めるキーにする組み合わせを、下の欄で押してください。Ctrl か Alt と、ほかのキー 1 つの組み合わせにします（Shift も足せます）。今は {} です。",
        key_name(current)
    );
    let label = WINDOW_STYLE(0x80); // SS_NOPREFIX
    let (width, margin) = (420, 16);
    let field = width - margin * 2;
    let value = value_of(current);
    let built = ui::run(
        TITLE,
        (width, 214),
        |f: &Form| {
            let none = WINDOW_EX_STYLE(0);
            f.control(w!("STATIC"), &intro, label, none, (margin, 14, field, 60), 200);
            let keys = f.control(
                HOTKEY_CLASSW,
                "",
                WS_TABSTOP,
                WS_EX_CLIENTEDGE,
                (margin, 82, field, 28),
                KEYS,
            );
            unsafe { SendMessageW(keys, HKM_SETHOTKEY, Some(WPARAM(value)), Some(LPARAM(0))) };
            f.control(w!("STATIC"), "", label, none, (margin, 118, field, 44), STATUS);
            let (bw, bh, by) = (104, 30, 170);
            f.control(
                w!("BUTTON"),
                "変える",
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
            KEYS
        },
        Box::new(handler),
    );
    if let Err(e) = built {
        gasho_senju_core::log_warn!("the window to choose the stop key did not open: {e}");
        return None;
    }
    done.lock().unwrap_or_else(|e| e.into_inner()).take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hot_key_controls_keys_are_named_as_the_stop_key_takes_them() {
        let (c, a, s) = (HOTKEYF_CONTROL, HOTKEYF_ALT, HOTKEYF_SHIFT);
        assert_eq!(keys_of(0x53, c | a | s).unwrap(), "ctrl+alt+shift+s");
        assert_eq!(keys_of(0x4b, c | a).unwrap(), "ctrl+alt+k");
        assert_eq!(keys_of(0x7b, a).unwrap(), "alt+f12");
        assert_eq!(keys_of(0x31, c | s).unwrap(), "ctrl+shift+1");
        assert_eq!(keys_of(0x22, c).unwrap(), "ctrl+page_down");
        // Every name reads as a stop key.
        for vk in (0x41..=0x5a).chain(0x30..=0x39).chain(0x70..=0x87) {
            let text = keys_of(vk, c).unwrap();
            keys::parse_combo(&text).unwrap();
        }
        assert!(keys_of(0, c).is_err());
        assert!(keys_of(0x53, s).is_err());
        assert!(keys_of(0x53, 0).is_err());
        // The number pad's keys are not named.
        assert!(keys_of(0x60, c).is_err());
        assert_eq!(char_name('/').as_deref(), Some("slash"));
        assert_eq!(char_name('@').as_deref(), Some("@"));
        assert_eq!(char_name('あ'), None);
    }
}
