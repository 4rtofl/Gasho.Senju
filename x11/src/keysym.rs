// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// 試し（戻す）：デスクトップの部品から WebSocket の crate への禁じた依存
#[allow(unused_imports)]
use tokio_tungstenite::connect_async;

//! Keys and characters as X11's keysyms (X11/keysymdef.h).
use gasho_senju_core::keys::{Key, Modifier, Named};

pub type Keysym = u32;

pub const NO_SYMBOL: Keysym = 0;
pub const SHIFT_L: Keysym = 0xffe1;
pub const CONTROL_L: Keysym = 0xffe3;
pub const ALT_L: Keysym = 0xffe9;
pub const SUPER_L: Keysym = 0xffeb;
pub const RETURN: Keysym = 0xff0d;
pub const TAB: Keysym = 0xff09;

/// The keysym of a character: Latin-1 as it is, the rest of Unicode as 0x01000000 + its code point.
pub fn of_char(c: char) -> Keysym {
    match c {
        '\n' | '\r' => RETURN,
        '\t' => TAB,
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32,
        _ => 0x0100_0000 | c as u32,
    }
}

/// The character of a keysym, when it is one (for whoever reads keys, as the tests' window does).
pub fn to_char(k: Keysym) -> Option<char> {
    match k {
        RETURN => Some('\n'),
        TAB => Some('\t'),
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(k),
        0x0100_0000..=0x0110_ffff => char::from_u32(k - 0x0100_0000),
        _ => None,
    }
}

pub fn of_modifier(m: Modifier) -> Keysym {
    match m {
        Modifier::Shift => SHIFT_L,
        Modifier::Ctrl => CONTROL_L,
        Modifier::Alt => ALT_L,
        Modifier::Super => SUPER_L,
    }
}

pub fn of_key(k: &Key) -> Keysym {
    match k {
        Key::Modifier(m) => of_modifier(*m),
        Key::Char(c) => of_char(*c),
        Key::Named(n) => match n {
            Named::Return => RETURN,
            Named::Tab => TAB,
            Named::Escape => 0xff1b,
            Named::BackSpace => 0xff08,
            Named::Delete => 0xffff,
            Named::Insert => 0xff63,
            Named::Home => 0xff50,
            Named::End => 0xff57,
            Named::PageUp => 0xff55,
            Named::PageDown => 0xff56,
            Named::Left => 0xff51,
            Named::Up => 0xff52,
            Named::Right => 0xff53,
            Named::Down => 0xff54,
            Named::Space => 0x20,
            Named::Menu => 0xff67,
            Named::CapsLock => 0xffe5,
            Named::Print => 0xff61,
            Named::Pause => 0xff13,
            Named::F(n) => 0xffbe + u32::from(*n) - 1,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_are_keysyms_and_back() {
        for c in ['a', 'Z', '~', ' ', 'é', 'あ', '漢', '、', '😀', '\n'] {
            assert_eq!(to_char(of_char(c)), Some(c), "{c}");
        }
        assert_eq!(of_char('あ'), 0x0100_3042);
        assert_eq!(of_key(&Key::Named(Named::F(12))), 0xffc9);
    }
}
