// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Virtual pointer and keyboard input for Hyprland using `zwlr_virtual_pointer_manager_v1` and
//! `zwp_virtual_keyboard_manager_v1`. The virtual keyboard installs a self-contained US XKB keymap via `memfd` so
//! `gasho-senju` does not need to link against `libxkbcommon`.
use std::collections::HashSet;
use std::io::Write;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use gasho_senju_core::keys::{Key, Modifier, Named};
use gasho_senju_core::platform::Button;
use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::protocol::wl_keyboard::KeymapFormat;
use wayland_client::protocol::wl_pointer::{Axis as PointerAxis, AxisSource, ButtonState};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Proxy};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;

// Evdev modifier keycodes.
const KEY_LEFTCTRL: u32 = 29;
const KEY_LEFTSHIFT: u32 = 42;
const KEY_LEFTALT: u32 = 56;
const KEY_CAPSLOCK: u32 = 58;
const KEY_LEFTMETA: u32 = 125;

// XKB modifier bits matching `modifier_map` in `US_KEYMAP`.
const MOD_SHIFT: u32 = 1 << 0;
const MOD_LOCK: u32 = 1 << 1;
const MOD_CTRL: u32 = 1 << 2;
const MOD_ALT: u32 = 1 << 3;
const MOD_SUPER: u32 = 1 << 6;

/// Minimal self-contained US QWERTY XKB keymap (XKB keycode = evdev keycode + 8).
/// The trailing NUL byte is required by xkbcommon when given an fd and byte size.
const US_KEYMAP: &str = "\
xkb_keymap {
  xkb_keycodes \"(unnamed)\" {
    minimum = 8;
    maximum = 255;
    <ESC> = 9;
    <AE01> = 10; <AE02> = 11; <AE03> = 12; <AE04> = 13; <AE05> = 14;
    <AE06> = 15; <AE07> = 16; <AE08> = 17; <AE09> = 18; <AE10> = 19;
    <AE11> = 20; <AE12> = 21; <BKSP> = 22;
    <TAB> = 23;
    <AD01> = 24; <AD02> = 25; <AD03> = 26; <AD04> = 27; <AD05> = 28;
    <AD06> = 29; <AD07> = 30; <AD08> = 31; <AD09> = 32; <AD10> = 33;
    <AD11> = 34; <AD12> = 35; <RTRN> = 36;
    <LCTL> = 37;
    <AC01> = 38; <AC02> = 39; <AC03> = 40; <AC04> = 41; <AC05> = 42;
    <AC06> = 43; <AC07> = 44; <AC08> = 45; <AC09> = 46; <AC10> = 47;
    <AC11> = 48; <TLDE> = 49; <LFSH> = 50; <BKSL> = 51;
    <AB01> = 52; <AB02> = 53; <AB03> = 54; <AB04> = 55; <AB05> = 56;
    <AB06> = 57; <AB07> = 58; <AB08> = 59; <AB09> = 60; <AB10> = 61;
    <LALT> = 64; <SPCE> = 65; <CAPS> = 66;
    <FK01> = 67; <FK02> = 68; <FK03> = 69; <FK04> = 70; <FK05> = 71; <FK06> = 72;
    <FK07> = 73; <FK08> = 74; <FK09> = 75; <FK10> = 76; <FK11> = 95; <FK12> = 96;
    <PRSC> = 107; <HOME> = 110; <UP> = 111; <PGUP> = 112; <LEFT> = 113; <RGHT> = 114;
    <END> = 115; <DOWN> = 116; <PGDN> = 117; <INS> = 118; <DELE> = 119;
    <PAUS> = 127; <LWIN> = 133; <MENU> = 135;
    <FK13> = 191; <FK14> = 192; <FK15> = 193; <FK16> = 194; <FK17> = 195; <FK18> = 196;
    <FK19> = 197; <FK20> = 198; <FK21> = 199; <FK22> = 200; <FK23> = 201; <FK24> = 202;
  };
  xkb_types \"(unnamed)\" {
    type \"ONE_LEVEL\" {
      modifiers = none;
      level_name[Level1] = \"Any\";
    };
    type \"TWO_LEVEL\" {
      modifiers = Shift;
      map[Shift] = Level2;
      level_name[Level1] = \"Base\";
      level_name[Level2] = \"Shift\";
    };
    type \"ALPHABETIC\" {
      modifiers = Shift+Lock;
      map[Shift] = Level2;
      map[Lock] = Level2;
      map[Shift+Lock] = Level1;
      level_name[Level1] = \"Base\";
      level_name[Level2] = \"Caps\";
    };
  };
  xkb_compatibility \"(unnamed)\" {
    interpret Shift_L+AnyOf(all) { action = SetMods(modifiers=Shift,clearLocks); };
    interpret Control_L+AnyOf(all) { action = SetMods(modifiers=Control,clearLocks); };
    interpret Alt_L+AnyOf(all) { action = SetMods(modifiers=Mod1,clearLocks); };
    interpret Super_L+AnyOf(all) { action = SetMods(modifiers=Mod4,clearLocks); };
    interpret Caps_Lock+AnyOf(all) { action = LockMods(modifiers=Lock); };
    interpret Any+AnyOf(all) { action = SetMods(modifiers=modMapMods,clearLocks); };
  };
  xkb_symbols \"(unnamed)\" {
    key <ESC> { [ Escape ] };
    key <AE01> { [ 1, exclam ] };
    key <AE02> { [ 2, at ] };
    key <AE03> { [ 3, numbersign ] };
    key <AE04> { [ 4, dollar ] };
    key <AE05> { [ 5, percent ] };
    key <AE06> { [ 6, asciicircum ] };
    key <AE07> { [ 7, ampersand ] };
    key <AE08> { [ 8, asterisk ] };
    key <AE09> { [ 9, parenleft ] };
    key <AE10> { [ 0, parenright ] };
    key <AE11> { [ minus, underscore ] };
    key <AE12> { [ equal, plus ] };
    key <BKSP> { [ BackSpace ] };
    key <TAB> { [ Tab ] };
    key <AD01> { type[Group1] = \"ALPHABETIC\", [ q, Q ] };
    key <AD02> { type[Group1] = \"ALPHABETIC\", [ w, W ] };
    key <AD03> { type[Group1] = \"ALPHABETIC\", [ e, E ] };
    key <AD04> { type[Group1] = \"ALPHABETIC\", [ r, R ] };
    key <AD05> { type[Group1] = \"ALPHABETIC\", [ t, T ] };
    key <AD06> { type[Group1] = \"ALPHABETIC\", [ y, Y ] };
    key <AD07> { type[Group1] = \"ALPHABETIC\", [ u, U ] };
    key <AD08> { type[Group1] = \"ALPHABETIC\", [ i, I ] };
    key <AD09> { type[Group1] = \"ALPHABETIC\", [ o, O ] };
    key <AD10> { type[Group1] = \"ALPHABETIC\", [ p, P ] };
    key <AD11> { [ bracketleft, braceleft ] };
    key <AD12> { [ bracketright, braceright ] };
    key <RTRN> { [ Return ] };
    key <LCTL> { [ Control_L ] };
    key <AC01> { type[Group1] = \"ALPHABETIC\", [ a, A ] };
    key <AC02> { type[Group1] = \"ALPHABETIC\", [ s, S ] };
    key <AC03> { type[Group1] = \"ALPHABETIC\", [ d, D ] };
    key <AC04> { type[Group1] = \"ALPHABETIC\", [ f, F ] };
    key <AC05> { type[Group1] = \"ALPHABETIC\", [ g, G ] };
    key <AC06> { type[Group1] = \"ALPHABETIC\", [ h, H ] };
    key <AC07> { type[Group1] = \"ALPHABETIC\", [ j, J ] };
    key <AC08> { type[Group1] = \"ALPHABETIC\", [ k, K ] };
    key <AC09> { type[Group1] = \"ALPHABETIC\", [ l, L ] };
    key <AC10> { [ semicolon, colon ] };
    key <AC11> { [ apostrophe, quotedbl ] };
    key <TLDE> { [ grave, asciitilde ] };
    key <LFSH> { [ Shift_L ] };
    key <BKSL> { [ backslash, bar ] };
    key <AB01> { type[Group1] = \"ALPHABETIC\", [ z, Z ] };
    key <AB02> { type[Group1] = \"ALPHABETIC\", [ x, X ] };
    key <AB03> { type[Group1] = \"ALPHABETIC\", [ c, C ] };
    key <AB04> { type[Group1] = \"ALPHABETIC\", [ v, V ] };
    key <AB05> { type[Group1] = \"ALPHABETIC\", [ b, B ] };
    key <AB06> { type[Group1] = \"ALPHABETIC\", [ n, N ] };
    key <AB07> { type[Group1] = \"ALPHABETIC\", [ m, M ] };
    key <AB08> { [ comma, less ] };
    key <AB09> { [ period, greater ] };
    key <AB10> { [ slash, question ] };
    key <LALT> { [ Alt_L ] };
    key <SPCE> { [ space ] };
    key <CAPS> { [ Caps_Lock ] };
    key <FK01> { [ F1 ] };
    key <FK02> { [ F2 ] };
    key <FK03> { [ F3 ] };
    key <FK04> { [ F4 ] };
    key <FK05> { [ F5 ] };
    key <FK06> { [ F6 ] };
    key <FK07> { [ F7 ] };
    key <FK08> { [ F8 ] };
    key <FK09> { [ F9 ] };
    key <FK10> { [ F10 ] };
    key <FK11> { [ F11 ] };
    key <FK12> { [ F12 ] };
    key <FK13> { [ F13 ] };
    key <FK14> { [ F14 ] };
    key <FK15> { [ F15 ] };
    key <FK16> { [ F16 ] };
    key <FK17> { [ F17 ] };
    key <FK18> { [ F18 ] };
    key <FK19> { [ F19 ] };
    key <FK20> { [ F20 ] };
    key <FK21> { [ F21 ] };
    key <FK22> { [ F22 ] };
    key <FK23> { [ F23 ] };
    key <FK24> { [ F24 ] };
    key <PRSC> { [ Print ] };
    key <HOME> { [ Home ] };
    key <UP> { [ Up ] };
    key <PGUP> { [ Page_Up ] };
    key <LEFT> { [ Left ] };
    key <RGHT> { [ Right ] };
    key <END> { [ End ] };
    key <DOWN> { [ Down ] };
    key <PGDN> { [ Page_Down ] };
    key <INS> { [ Insert ] };
    key <DELE> { [ Delete ] };
    key <PAUS> { [ Pause ] };
    key <LWIN> { [ Super_L ] };
    key <MENU> { [ Menu ] };
    modifier_map Shift { <LFSH> };
    modifier_map Lock { <CAPS> };
    modifier_map Control { <LCTL> };
    modifier_map Mod1 { <LALT> };
    modifier_map Mod4 { <LWIN> };
  };
};\0";

/// Maps a printable ASCII character (plus newline/tab) to `(evdev_keycode, needs_shift)`.
pub fn evdev_of_char(c: char) -> Option<(u32, bool)> {
    let pair = match c {
        'a' => (30, false),
        'b' => (48, false),
        'c' => (46, false),
        'd' => (32, false),
        'e' => (18, false),
        'f' => (33, false),
        'g' => (34, false),
        'h' => (35, false),
        'i' => (23, false),
        'j' => (36, false),
        'k' => (37, false),
        'l' => (38, false),
        'm' => (50, false),
        'n' => (49, false),
        'o' => (24, false),
        'p' => (25, false),
        'q' => (16, false),
        'r' => (19, false),
        's' => (31, false),
        't' => (20, false),
        'u' => (22, false),
        'v' => (47, false),
        'w' => (17, false),
        'x' => (45, false),
        'y' => (21, false),
        'z' => (44, false),
        'A'..='Z' => {
            let (code, _) = evdev_of_char(c.to_ascii_lowercase())?;
            (code, true)
        }
        '1' => (2, false),
        '!' => (2, true),
        '2' => (3, false),
        '@' => (3, true),
        '3' => (4, false),
        '#' => (4, true),
        '4' => (5, false),
        '$' => (5, true),
        '5' => (6, false),
        '%' => (6, true),
        '6' => (7, false),
        '^' => (7, true),
        '7' => (8, false),
        '&' => (8, true),
        '8' => (9, false),
        '*' => (9, true),
        '9' => (10, false),
        '(' => (10, true),
        '0' => (11, false),
        ')' => (11, true),
        '-' => (12, false),
        '_' => (12, true),
        '=' => (13, false),
        '+' => (13, true),
        '\t' => (15, false),
        '[' => (26, false),
        '{' => (26, true),
        ']' => (27, false),
        '}' => (27, true),
        '\n' | '\r' => (28, false),
        ';' => (39, false),
        ':' => (39, true),
        '\'' => (40, false),
        '"' => (40, true),
        '`' => (41, false),
        '~' => (41, true),
        '\\' => (43, false),
        '|' => (43, true),
        ',' => (51, false),
        '<' => (51, true),
        '.' => (52, false),
        '>' => (52, true),
        '/' => (53, false),
        '?' => (53, true),
        ' ' => (57, false),
        _ => return None,
    };
    Some(pair)
}

pub fn evdev_of_key(key: &Key) -> Option<(u32, bool)> {
    match key {
        Key::Modifier(Modifier::Shift) => Some((KEY_LEFTSHIFT, false)),
        Key::Modifier(Modifier::Ctrl) => Some((KEY_LEFTCTRL, false)),
        Key::Modifier(Modifier::Alt) => Some((KEY_LEFTALT, false)),
        Key::Modifier(Modifier::Super) => Some((KEY_LEFTMETA, false)),
        Key::Char(c) => evdev_of_char(*c),
        Key::Named(n) => Some((
            match n {
                Named::Return => 28,
                Named::Tab => 15,
                Named::Escape => 1,
                Named::BackSpace => 14,
                Named::Delete => 111,
                Named::Insert => 110,
                Named::Home => 102,
                Named::End => 107,
                Named::PageUp => 104,
                Named::PageDown => 109,
                Named::Left => 105,
                Named::Right => 106,
                Named::Up => 103,
                Named::Down => 108,
                Named::Space => 57,
                Named::Menu => 127,
                Named::CapsLock => 58,
                Named::Print => 99,
                Named::Pause => 119,
                Named::F(1) => 59,
                Named::F(2) => 60,
                Named::F(3) => 61,
                Named::F(4) => 62,
                Named::F(5) => 63,
                Named::F(6) => 64,
                Named::F(7) => 65,
                Named::F(8) => 66,
                Named::F(9) => 67,
                Named::F(10) => 68,
                Named::F(11) => 87,
                Named::F(12) => 88,
                Named::F(13) => 183,
                Named::F(14) => 184,
                Named::F(15) => 185,
                Named::F(16) => 186,
                Named::F(17) => 187,
                Named::F(18) => 188,
                Named::F(19) => 189,
                Named::F(20) => 190,
                Named::F(21) => 191,
                Named::F(22) => 192,
                Named::F(23) => 193,
                Named::F(24) => 194,
                Named::F(_) => return None,
            },
            false,
        )),
    }
}

fn modifier_bit(keycode: u32) -> u32 {
    match keycode {
        KEY_LEFTSHIFT => MOD_SHIFT,
        KEY_LEFTCTRL => MOD_CTRL,
        KEY_LEFTALT => MOD_ALT,
        KEY_LEFTMETA => MOD_SUPER,
        _ => 0,
    }
}

pub struct Input {
    pointer: ZwlrVirtualPointerV1,
    keyboard: ZwpVirtualKeyboardV1,
    started: Instant,
    depressed: HashSet<u32>,
    auto_shifted: HashSet<u32>,
    locked_mods: u32,
}

impl Input {
    pub fn new<D>(
        conn: &Connection,
        pointer_manager: &ZwlrVirtualPointerManagerV1,
        keyboard_manager: &ZwpVirtualKeyboardManagerV1,
        seat: &WlSeat,
        qh: &wayland_client::QueueHandle<D>,
    ) -> Result<Input, String>
    where
        D: wayland_client::Dispatch<ZwlrVirtualPointerV1, ()>
            + wayland_client::Dispatch<ZwpVirtualKeyboardV1, ()>
            + 'static,
    {
        let pointer = pointer_manager.create_virtual_pointer(Some(seat), qh, ());
        let keyboard = keyboard_manager.create_virtual_keyboard(seat, qh, ());

        let fd = memfd_create("gasho-senju-keymap", MemfdFlags::CLOEXEC)
            .map_err(|e| format!("memfd_create for keymap failed: {e}"))?;
        let mut file = std::fs::File::from(fd);
        file.write_all(US_KEYMAP.as_bytes())
            .map_err(|e| format!("failed to write keymap: {e}"))?;
        let size = u32::try_from(US_KEYMAP.len()).map_err(|_| "keymap too large".to_string())?;
        keyboard.keymap(KeymapFormat::XkbV1 as u32, file.as_fd(), size);
        conn.flush().map_err(|e| e.to_string())?;

        Ok(Input {
            pointer,
            keyboard,
            started: Instant::now(),
            depressed: HashSet::new(),
            auto_shifted: HashSet::new(),
            locked_mods: 0,
        })
    }

    fn time_ms(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }

    pub fn move_absolute(&self, conn: &Connection, x: u32, y: u32, x_extent: u32, y_extent: u32) -> Result<(), String> {
        self.pointer
            .motion_absolute(self.time_ms(), x, y, x_extent.max(1), y_extent.max(1));
        self.pointer.frame();
        conn.flush().map_err(|e| e.to_string())
    }

    pub fn button(&self, conn: &Connection, button: Button, down: bool) -> Result<(), String> {
        // Linux input-event-codes: BTN_LEFT, BTN_RIGHT, BTN_MIDDLE.
        let code = match button {
            Button::Left => 0x110,
            Button::Right => 0x111,
            Button::Middle => 0x112,
        };
        let state = if down {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        self.pointer.button(self.time_ms(), code, state);
        self.pointer.frame();
        conn.flush().map_err(|e| e.to_string())
    }

    pub fn wheel(&self, conn: &Connection, dx: i32, dy: i32) -> Result<(), String> {
        let time = self.time_ms();
        let mut sent = false;
        if dy != 0 {
            self.pointer.axis_source(AxisSource::Wheel);
            self.pointer
                .axis_discrete(time, PointerAxis::VerticalScroll, f64::from(dy) * 15.0, dy);
            sent = true;
        }
        if dx != 0 {
            self.pointer.axis_source(AxisSource::Wheel);
            self.pointer
                .axis_discrete(time, PointerAxis::HorizontalScroll, f64::from(dx) * 15.0, dx);
            sent = true;
        }
        if sent {
            self.pointer.frame();
            conn.flush().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn modifier_mask(&self) -> u32 {
        self.depressed.iter().fold(0, |acc, code| acc | modifier_bit(*code))
    }

    fn send_key(&mut self, conn: &Connection, keycode: u32, down: bool) -> Result<(), String> {
        let state = if down { 1 } else { 0 };
        self.keyboard.key(self.time_ms(), keycode, state);
        if keycode == KEY_CAPSLOCK && down {
            self.locked_mods ^= MOD_LOCK;
            self.keyboard.modifiers(self.modifier_mask(), 0, self.locked_mods, 0);
        } else if modifier_bit(keycode) != 0 {
            if down {
                self.depressed.insert(keycode);
            } else {
                self.depressed.remove(&keycode);
            }
            self.keyboard.modifiers(self.modifier_mask(), 0, self.locked_mods, 0);
        }
        conn.flush().map_err(|e| e.to_string())
    }

    pub fn key(&mut self, conn: &Connection, key: &Key, down: bool) -> Result<(), String> {
        let (keycode, needs_shift) = evdev_of_key(key).ok_or_else(|| format!("unsupported key: {key:?}"))?;
        if down {
            if needs_shift && !self.depressed.contains(&KEY_LEFTSHIFT) {
                self.send_key(conn, KEY_LEFTSHIFT, true)?;
                self.auto_shifted.insert(keycode);
            }
            self.send_key(conn, keycode, true)
        } else {
            let res = self.send_key(conn, keycode, false);
            if self.auto_shifted.remove(&keycode) && self.auto_shifted.is_empty() {
                let _ = self.send_key(conn, KEY_LEFTSHIFT, false);
            }
            res
        }
    }

    pub fn type_char(&mut self, conn: &Connection, c: char, interval: Duration) -> Result<(), String> {
        let (keycode, needs_shift) = evdev_of_char(c).ok_or_else(|| format!("unsupported character: {c}"))?;
        let shift_already_down = self.depressed.contains(&KEY_LEFTSHIFT);
        if needs_shift && !shift_already_down {
            self.send_key(conn, KEY_LEFTSHIFT, true)?;
        }
        let press = self.send_key(conn, keycode, true);
        let release = self.send_key(conn, keycode, false);
        if needs_shift && !shift_already_down {
            let _ = self.send_key(conn, KEY_LEFTSHIFT, false);
        }
        press?;
        release?;
        if !interval.is_zero() {
            std::thread::sleep(interval);
        }
        Ok(())
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        if self.pointer.is_alive() {
            self.pointer.destroy();
        }
        if self.keyboard.is_alive() {
            self.keyboard.destroy();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_is_nul_terminated_and_maps_expected_evdev_codes() {
        assert!(US_KEYMAP.ends_with('\0'));
        assert_eq!(evdev_of_char('a'), Some((30, false)));
        assert_eq!(evdev_of_char('A'), Some((30, true)));
        assert_eq!(evdev_of_char('!'), Some((2, true)));
        assert_eq!(evdev_of_char(' '), Some((57, false)));
        assert_eq!(evdev_of_char('\n'), Some((28, false)));
        assert_eq!(evdev_of_char('あ'), None);
        assert_eq!(
            evdev_of_key(&Key::Modifier(Modifier::Ctrl)),
            Some((KEY_LEFTCTRL, false))
        );
        assert_eq!(evdev_of_key(&Key::Named(Named::BackSpace)), Some((14, false)));
        assert_eq!(evdev_of_key(&Key::Named(Named::F(12))), Some((88, false)));
        assert_eq!(modifier_bit(KEY_LEFTCTRL), MOD_CTRL);
        assert_eq!(modifier_bit(KEY_LEFTSHIFT), MOD_SHIFT);
    }
}
