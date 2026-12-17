// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Keys as commands name them: `key`'s "ctrl+s", "Return" or "alt+Tab", and `modifiers`' "shift" or "ctrl+alt". Names
//! are those of X11's keysyms (as xdotool takes them), with a few other spellings; case does not matter. A single
//! letter is the key, not the character: "ctrl+S" is "ctrl+s", and "shift+s" types "S".

/// A key held down while another is pressed or the mouse is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Modifier {
    Shift,
    Ctrl,
    Alt,
    /// The Windows key, Command on macOS.
    Super,
}

/// A key that is no character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Named {
    Return,
    Tab,
    Escape,
    BackSpace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Right,
    Up,
    Down,
    Space,
    Menu,
    CapsLock,
    Print,
    Pause,
    /// F1 to F24.
    F(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Modifier(Modifier),
    Named(Named),
    /// The key of a character ("a", "1", "/"), as the keyboard has it.
    Char(char),
}

/// Keys pressed together, in the order they go down (and come up the other way round).
pub type Combo = Vec<Key>;

fn named(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    let m = |m| Some(Key::Modifier(m));
    let n = |n| Some(Key::Named(n));
    match lower.as_str() {
        "shift" | "shift_l" | "shift_r" => m(Modifier::Shift),
        "ctrl" | "control" | "control_l" | "control_r" | "ctrl_l" | "ctrl_r" => m(Modifier::Ctrl),
        "alt" | "alt_l" | "alt_r" | "option" => m(Modifier::Alt),
        "super" | "super_l" | "super_r" | "win" | "windows" | "meta" | "cmd" | "command" => m(Modifier::Super),
        "return" | "enter" | "kp_enter" => n(Named::Return),
        "tab" => n(Named::Tab),
        "escape" | "esc" => n(Named::Escape),
        "backspace" => n(Named::BackSpace),
        "delete" | "del" => n(Named::Delete),
        "insert" | "ins" => n(Named::Insert),
        "home" => n(Named::Home),
        "end" => n(Named::End),
        "page_up" | "pageup" | "prior" | "pgup" => n(Named::PageUp),
        "page_down" | "pagedown" | "next" | "pgdn" => n(Named::PageDown),
        "left" => n(Named::Left),
        "right" => n(Named::Right),
        "up" => n(Named::Up),
        "down" => n(Named::Down),
        "space" => n(Named::Space),
        "menu" => n(Named::Menu),
        "caps_lock" | "capslock" => n(Named::CapsLock),
        "print" | "printscreen" => n(Named::Print),
        "pause" => n(Named::Pause),
        "plus" => Some(Key::Char('+')),
        "minus" => Some(Key::Char('-')),
        "comma" => Some(Key::Char(',')),
        "period" => Some(Key::Char('.')),
        "slash" => Some(Key::Char('/')),
        "backslash" => Some(Key::Char('\\')),
        "semicolon" => Some(Key::Char(';')),
        "apostrophe" => Some(Key::Char('\'')),
        "grave" => Some(Key::Char('`')),
        "bracketleft" => Some(Key::Char('[')),
        "bracketright" => Some(Key::Char(']')),
        "equal" => Some(Key::Char('=')),
        _ => {
            let f = lower.strip_prefix('f')?.parse::<u8>().ok()?;
            (1..=24).contains(&f).then_some(Key::Named(Named::F(f)))
        }
    }
}

/// One key's name.
pub fn parse_key(name: &str) -> Result<Key, String> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() && c != ' ' => Ok(Key::Char(c.to_ascii_lowercase())),
        (Some(_), Some(_)) => named(name).ok_or_else(|| format!("no key is named \"{name}\"")),
        _ => Err(format!("no key is named \"{name}\"")),
    }
}

/// Keys joined by "+": "ctrl+alt+Tab". A "+" at the end is the key "+" ("ctrl++").
pub fn parse_combo(keys: &str) -> Result<Combo, String> {
    let keys = keys.trim();
    if keys.is_empty() {
        return Err("no keys".into());
    }
    let (body, plus) = match keys.strip_suffix("++") {
        Some(rest) => (rest, true),
        None if keys == "+" => ("", true),
        None => (keys, false),
    };
    let mut combo = Vec::new();
    if !body.is_empty() {
        for part in body.split('+') {
            combo.push(parse_key(part.trim())?);
        }
    }
    if plus {
        combo.push(Key::Char('+'));
    }
    Ok(combo)
}

/// The keys `modifiers` names ("shift", "ctrl+alt"): modifiers only.
pub fn parse_modifiers(modifiers: Option<&str>) -> Result<Vec<Modifier>, String> {
    let Some(text) = modifiers.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(Vec::new());
    };
    parse_combo(text)?
        .into_iter()
        .map(|k| match k {
            Key::Modifier(m) => Ok(m),
            other => Err(format!("{other:?} is not a modifier (shift, ctrl, alt or super)")),
        })
        .collect()
}

/// Whether two combos press the same keys, in whatever order: a command may not press the stop key.
pub fn same_keys(a: &[Key], b: &[Key]) -> bool {
    a.len() == b.len() && a.iter().all(|k| b.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos_are_read_as_x11_names_them() {
        assert_eq!(
            parse_combo("ctrl+s").unwrap(),
            vec![Key::Modifier(Modifier::Ctrl), Key::Char('s')]
        );
        assert_eq!(
            parse_combo("alt+Tab").unwrap(),
            vec![Key::Modifier(Modifier::Alt), Key::Named(Named::Tab)]
        );
        assert_eq!(parse_combo("Return").unwrap(), vec![Key::Named(Named::Return)]);
        assert_eq!(parse_combo("ctrl+S").unwrap(), parse_combo("Control_L+s").unwrap());
        assert_eq!(parse_combo("F12").unwrap(), vec![Key::Named(Named::F(12))]);
        assert_eq!(
            parse_combo("ctrl++").unwrap(),
            vec![Key::Modifier(Modifier::Ctrl), Key::Char('+')]
        );
        assert_eq!(parse_combo("+").unwrap(), vec![Key::Char('+')]);
        assert!(parse_combo("ctrl+nothing").is_err());
        assert!(parse_combo("").is_err());
        assert!(parse_combo("F25").is_err());
    }

    #[test]
    fn modifiers_are_modifiers_only() {
        assert_eq!(
            parse_modifiers(Some("ctrl+alt")).unwrap(),
            vec![Modifier::Ctrl, Modifier::Alt]
        );
        assert_eq!(parse_modifiers(None).unwrap(), vec![]);
        assert_eq!(parse_modifiers(Some(" ")).unwrap(), vec![]);
        assert!(parse_modifiers(Some("ctrl+a")).is_err());
    }

    #[test]
    fn the_same_keys_in_another_order_are_the_same() {
        let stop = parse_combo("ctrl+alt+shift+s").unwrap();
        assert!(same_keys(&stop, &parse_combo("shift+ctrl+alt+S").unwrap()));
        assert!(!same_keys(&stop, &parse_combo("ctrl+alt+s").unwrap()));
    }
}
