// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Keys as macOS's virtual key codes (kVK_* of Carbon's Events.h), where an ANSI (US) keyboard has them: the keys
//! macOS names by their place, whatever the layout puts on them. A character a combo names is the key of the US layout
//! that types it (with Shift when it needs it); text is not typed by these keys, but as Unicode (`type_text`).
use gasho_senju_core::keys::{Key, Modifier, Named};

pub type KeyCode = u16;

pub const RETURN: KeyCode = 0x24;
pub const TAB: KeyCode = 0x30;
pub const SPACE: KeyCode = 0x31;
pub const DELETE: KeyCode = 0x33;
pub const ESCAPE: KeyCode = 0x35;
pub const COMMAND: KeyCode = 0x37;
pub const SHIFT: KeyCode = 0x38;
pub const CAPS_LOCK: KeyCode = 0x39;
pub const OPTION: KeyCode = 0x3a;
pub const CONTROL: KeyCode = 0x3b;

/// The keys that change an event's flags as they go down and up, by IOKit's IOLLEvent.h: the key, the flag of its
/// modifier (the left key's and the right one's), and the flag of the key itself.
const FLAG_KEYS: [(KeyCode, u64, u64); 9] = [
    (CONTROL, 0x4_0000, 0x1),
    (0x3e, 0x4_0000, 0x2000),
    (SHIFT, 0x2_0000, 0x2),
    (0x3c, 0x2_0000, 0x4),
    (COMMAND, 0x10_0000, 0x8),
    (0x36, 0x10_0000, 0x10),
    (OPTION, 0x8_0000, 0x20),
    (0x3d, 0x8_0000, 0x40),
    // fn has no flag besides its modifier's.
    (0x3f, 0x80_0000, 0x80_0000),
];

/// Whether `code` went down, by the flags its event (kCGEventFlagsChanged) carries; it went up otherwise. Caps Lock,
/// whose flag says that it is on, not that it is held, and keys not known here are taken as going down.
pub fn modifier_went_down(code: KeyCode, flags: u64) -> bool {
    let Some((_, modifier, own)) = FLAG_KEYS.iter().find(|k| k.0 == code) else {
        return true;
    };
    let keys = FLAG_KEYS
        .iter()
        .filter(|k| k.1 == *modifier)
        .fold(0, |all, k| all | k.2);
    // An event a program made may have the modifier's flag alone.
    let flag = if flags & keys == 0 { modifier } else { own };
    flags & flag != 0
}

/// fn's flag and the keypad's, by IOLLEvent.h too.
const FN: u64 = 0x80_0000;
const KEYPAD: u64 = 0x20_0000;

/// The flags an event of the key `code` is sent with, the modifiers `held`: macOS gives some keys flags of their own,
/// and its shortcuts (Control and an arrow for the spaces and Mission Control) look at them too. They are told by the
/// key, not taken from the event macOS makes: that one may also have the flags of the keys the person holds.
pub fn flags_of(code: KeyCode, held: u64) -> u64 {
    let own = match code {
        // The arrows.
        0x7b..=0x7e => FN | KEYPAD,
        // F1 to F19 (F20 has none), Help, Home, End, Page Up, Page Down and the forward Delete.
        0x40 | 0x4f | 0x50 | 0x60..=0x65 | 0x67 | 0x69..=0x6b | 0x6d | 0x6f | 0x71..=0x7a => FN,
        _ => 0,
    };
    own | held
}

/// The key of a modifier (the left one).
pub fn of_modifier(m: Modifier) -> KeyCode {
    match m {
        Modifier::Shift => SHIFT,
        Modifier::Ctrl => CONTROL,
        Modifier::Alt => OPTION,
        Modifier::Super => COMMAND,
    }
}

fn of_named(n: Named) -> Option<KeyCode> {
    Some(match n {
        Named::Return => RETURN,
        Named::Tab => TAB,
        Named::Escape => ESCAPE,
        Named::BackSpace => DELETE,
        Named::Delete => 0x75,
        // A Mac's keyboard has Help where a PC's has Insert.
        Named::Insert => 0x72,
        Named::Home => 0x73,
        Named::End => 0x77,
        Named::PageUp => 0x74,
        Named::PageDown => 0x79,
        Named::Left => 0x7b,
        Named::Right => 0x7c,
        Named::Down => 0x7d,
        Named::Up => 0x7e,
        Named::Space => SPACE,
        Named::CapsLock => CAPS_LOCK,
        Named::F(f) => match f {
            1 => 0x7a,
            2 => 0x78,
            3 => 0x63,
            4 => 0x76,
            5 => 0x60,
            6 => 0x61,
            7 => 0x62,
            8 => 0x64,
            9 => 0x65,
            10 => 0x6d,
            11 => 0x67,
            12 => 0x6f,
            13 => 0x69,
            14 => 0x6b,
            15 => 0x71,
            16 => 0x6a,
            17 => 0x40,
            18 => 0x4f,
            19 => 0x50,
            20 => 0x5a,
            _ => return None,
        },
        // A Mac's keyboard has none of these.
        Named::Menu | Named::Print | Named::Pause => return None,
    })
}

/// The key of a character on the US layout, and whether Shift is needed for it.
pub fn of_char(c: char) -> Option<(KeyCode, bool)> {
    let plain = |c: char| -> Option<KeyCode> {
        Some(match c {
            'a' => 0x00,
            's' => 0x01,
            'd' => 0x02,
            'f' => 0x03,
            'h' => 0x04,
            'g' => 0x05,
            'z' => 0x06,
            'x' => 0x07,
            'c' => 0x08,
            'v' => 0x09,
            'b' => 0x0b,
            'q' => 0x0c,
            'w' => 0x0d,
            'e' => 0x0e,
            'r' => 0x0f,
            'y' => 0x10,
            't' => 0x11,
            '1' => 0x12,
            '2' => 0x13,
            '3' => 0x14,
            '4' => 0x15,
            '6' => 0x16,
            '5' => 0x17,
            '=' => 0x18,
            '9' => 0x19,
            '7' => 0x1a,
            '-' => 0x1b,
            '8' => 0x1c,
            '0' => 0x1d,
            ']' => 0x1e,
            'o' => 0x1f,
            'u' => 0x20,
            '[' => 0x21,
            'i' => 0x22,
            'p' => 0x23,
            'l' => 0x25,
            'j' => 0x26,
            '\'' => 0x27,
            'k' => 0x28,
            ';' => 0x29,
            '\\' => 0x2a,
            ',' => 0x2b,
            '/' => 0x2c,
            'n' => 0x2d,
            'm' => 0x2e,
            '.' => 0x2f,
            '`' => 0x32,
            ' ' => SPACE,
            '\n' | '\r' => RETURN,
            '\t' => TAB,
            _ => return None,
        })
    };
    if let Some(k) = plain(c) {
        return Some((k, false));
    }
    let base = match c {
        'A'..='Z' => c.to_ascii_lowercase(),
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        '_' => '-',
        '+' => '=',
        '{' => '[',
        '}' => ']',
        '|' => '\\',
        ':' => ';',
        '"' => '\'',
        '<' => ',',
        '>' => '.',
        '?' => '/',
        '~' => '`',
        _ => return None,
    };
    plain(base).map(|k| (k, true))
}

/// The key a [`Key`] presses, and whether Shift is needed for it (for a character only).
pub fn of_key(k: &Key) -> Option<(KeyCode, bool)> {
    match k {
        Key::Modifier(m) => Some((of_modifier(*m), false)),
        Key::Named(n) => of_named(*n).map(|c| (c, false)),
        Key::Char(c) => of_char(*c),
    }
}

/// A key typed as itself rather than as Unicode: what apps take as keys more than as text.
pub fn typed_as_key(c: char) -> Option<KeyCode> {
    match c {
        '\n' | '\r' => Some(RETURN),
        '\t' => Some(TAB),
        _ => None,
    }
}

/// Text in pieces of UTF-16 for CGEventKeyboardSetUnicodeString (up to 20 units an event): one character each, so
/// that apps read them as typed one by one.
pub fn utf16_of(c: char) -> Vec<u16> {
    let mut buf = [0u16; 2];
    c.encode_utf16(&mut buf).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gasho_senju_core::keys::parse_combo;

    #[test]
    fn keys_are_where_an_ansi_keyboard_has_them() {
        assert_eq!(of_char('a'), Some((0x00, false)));
        assert_eq!(of_char('S'), Some((0x01, true)));
        assert_eq!(of_char('+'), Some((0x18, true)));
        assert_eq!(of_char('?'), Some((0x2c, true)));
        assert_eq!(of_char('あ'), None);
        let combo: Vec<_> = parse_combo("ctrl+alt+shift+s")
            .unwrap()
            .iter()
            .map(|k| of_key(k).unwrap().0)
            .collect();
        assert_eq!(combo, vec![CONTROL, OPTION, SHIFT, 0x01]);
        assert_eq!(of_key(&parse_combo("cmd").unwrap()[0]), Some((COMMAND, false)));
        assert_eq!(of_key(&parse_combo("F12").unwrap()[0]), Some((0x6f, false)));
        assert_eq!(of_key(&parse_combo("BackSpace").unwrap()[0]), Some((DELETE, false)));
        assert_eq!(of_key(&parse_combo("Menu").unwrap()[0]), None);
        assert_eq!(of_key(&parse_combo("F21").unwrap()[0]), None);
    }

    #[test]
    fn a_modifier_goes_down_and_up_by_its_own_flag() {
        const RIGHT_SHIFT: KeyCode = 0x3c;
        const FN: KeyCode = 0x3f;
        // Control, Option and Shift go down, then up the other way round.
        assert!(modifier_went_down(CONTROL, 0x4_0101));
        assert!(modifier_went_down(OPTION, 0xc_0121));
        assert!(modifier_went_down(SHIFT, 0xe_0123));
        assert!(!modifier_went_down(SHIFT, 0xc_0121));
        assert!(!modifier_went_down(OPTION, 0x4_0101));
        assert!(!modifier_went_down(CONTROL, 0x100));
        // The left Shift goes up while the right one is held, and the right one goes down while the left one is.
        assert!(!modifier_went_down(SHIFT, 0x2_0104));
        assert!(modifier_went_down(RIGHT_SHIFT, 0x2_0106));
        // The modifier's flag alone.
        assert!(modifier_went_down(SHIFT, 0x2_0000));
        assert!(!modifier_went_down(SHIFT, 0x4_0000));
        assert!(modifier_went_down(FN, 0x80_0100));
        assert!(!modifier_went_down(FN, 0x100));
        // Caps Lock is pressed to turn it off, too.
        assert!(modifier_went_down(CAPS_LOCK, 0x1_0100));
        assert!(modifier_went_down(CAPS_LOCK, 0x100));
    }

    #[test]
    fn a_key_has_flags_of_its_own_beside_the_modifiers_held() {
        const CTRL: u64 = 0x4_0000;
        let code = |key: &str| of_key(&parse_combo(key).unwrap()[0]).unwrap().0;
        for key in ["Left", "Right", "Up", "Down"] {
            assert_eq!(flags_of(code(key), 0), 0xa0_0000, "{key}");
            assert_eq!(flags_of(code(key), CTRL), 0xa4_0000, "{key}");
        }
        for key in [
            "F1", "F5", "F12", "Home", "End", "PageUp", "PageDown", "Delete", "Insert",
        ] {
            assert_eq!(flags_of(code(key), 0), 0x80_0000, "{key}");
            assert_eq!(flags_of(code(key), CTRL), 0x84_0000, "{key}");
        }
        for key in ["a", "1", "Return", "Tab", "Space", "Escape", "BackSpace"] {
            assert_eq!(flags_of(code(key), 0), 0, "{key}");
            assert_eq!(flags_of(code(key), CTRL), CTRL, "{key}");
        }
    }

    #[test]
    fn every_ascii_character_has_a_key() {
        for c in ' '..='~' {
            assert!(of_char(c).is_some(), "{c:?}");
        }
    }

    #[test]
    fn a_character_beyond_the_bmp_is_two_units() {
        assert_eq!(utf16_of('あ'), vec![0x3042]);
        assert_eq!(utf16_of('𠮷'), vec![0xd842, 0xdfb7]);
    }
}
