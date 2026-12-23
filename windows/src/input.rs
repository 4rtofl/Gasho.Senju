// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Input with SendInput, marked as gasho-senju's own (dwExtraInfo): the pointer in absolute coordinates of the virtual
//! desktop, the buttons as the person set them (left-handed too), the wheel, keys as virtual keys, and text as
//! KEYEVENTF_UNICODE (VK_PACKET), whatever the keyboard's layout or the IME. [`Input`] checks first the window it goes
//! to, through a [`Desk`]: the session's desktop, or a test's.
use std::collections::HashMap;
use std::sync::Mutex;
use std::thread::sleep;
use std::time::Duration;

use gasho_senju_core::keys::{Key, Modifier, Named};
use gasho_senju_core::platform::{Button, Failure, Result};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, HKL, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_APPS, VK_BACK, VK_CAPITAL, VK_DELETE,
    VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_NEXT,
    VK_PAUSE, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SNAPSHOT, VK_SPACE, VK_TAB, VK_UP, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_SWAPBUTTON, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos,
};

use crate::{OWN_INPUT, Shared, guard};

const WHEEL_DELTA: i32 = 120;

/// Where input goes: what is sent, what the windows it would go to are, and the keyboard's layout.
pub(crate) trait Desk {
    /// Sends the inputs in one go.
    fn send(&self, inputs: &[INPUT]) -> Result<()>;
    /// Why gasho-senju may not operate the window under the pointer, if it may not.
    fn window_at_cursor(&self) -> Option<String>;
    /// Why gasho-senju may not operate the window in front, if it may not.
    fn foreground(&self) -> Option<String>;
    /// The key of a character on the keyboard's layout of the window in front, and whether Shift is needed for it.
    fn char_key(&self, c: char) -> Result<(VIRTUAL_KEY, bool)>;
}

/// The session's desktop: SendInput, the windows as [`guard`] tells them, and the layout of the window in front.
pub(crate) struct Desktop;

impl Desk for Desktop {
    fn send(&self, inputs: &[INPUT]) -> Result<()> {
        send(inputs)
    }

    fn window_at_cursor(&self) -> Option<String> {
        guard::window_at_cursor()
    }

    fn foreground(&self) -> Option<String> {
        guard::foreground()
    }

    fn char_key(&self, c: char) -> Result<(VIRTUAL_KEY, bool)> {
        char_key(c, layout_in_front())
    }
}

fn send(inputs: &[INPUT]) -> Result<()> {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(Failure::Failed(format!(
            "入力を送れませんでした（SendInput: {}）。",
            windows::core::Error::from_thread()
        )))
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: OWN_INPUT,
            },
        },
    }
}

fn keyboard(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: OWN_INPUT,
            },
        },
    }
}

/// Where `v` of the virtual desktop (`origin`, `size`) is in SendInput's absolute coordinates (0 to 65535): the least
/// one that Windows turns back into `v`.
fn normalized(v: i32, origin: i32, size: i32) -> i32 {
    let size = i64::from(size.max(1));
    let n = (i64::from(v - origin) * 65536 + size - 1) / size;
    n.clamp(0, 65535) as i32
}

pub(crate) fn move_to(s: &Shared, x: i32, y: i32) -> Result<()> {
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    send(&[mouse(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        normalized(x, vx, vw),
        normalized(y, vy, vh),
        0,
    )])?;
    // Off by a pixel (the rounding of another Windows): put where it is to be.
    let mut at = POINT::default();
    if unsafe { GetCursorPos(&mut at) }.is_ok() && (at.x, at.y) != (x, y) {
        s.own_for_a_while();
        unsafe { SetCursorPos(x, y) }
            .map_err(|e| Failure::Failed(format!("ポインターを動かせませんでした（SetCursorPos: {e}）。")))?;
    }
    Ok(())
}

fn button_input(b: Button, down: bool) -> INPUT {
    // The buttons are sent as the mouse's: left-handed, the main one is the right.
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let b = match (b, swapped) {
        (Button::Left, true) => Button::Right,
        (Button::Right, true) => Button::Left,
        (b, _) => b,
    };
    let flags = match (b, down) {
        (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (Button::Left, false) => MOUSEEVENTF_LEFTUP,
        (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
        (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    };
    mouse(flags, 0, 0, 0)
}

/// Input to the windows. Where it would go to a window gasho-senju may not operate (Windows drops input to a window of
/// a higher integrity level without an error: UIPI), it is not sent and waits for the person: a button's press and
/// the wheel by the window under the pointer, a key's press and text by the window in front.
pub(crate) struct Input<D = Desktop> {
    desk: D,
    /// The keys down, as they went down: they come up so, whatever window is in front by then (ctrl+w changes it) and
    /// whatever its layout is.
    held: Mutex<HashMap<Key, Pressed>>,
}

impl Default for Input {
    fn default() -> Input {
        Input::on(Desktop)
    }
}

impl<D: Desk> Input<D> {
    pub fn on(desk: D) -> Input<D> {
        Input {
            desk,
            held: Mutex::default(),
        }
    }

    pub fn button(&self, b: Button, down: bool) -> Result<()> {
        if down && let Some(why) = self.desk.window_at_cursor() {
            return Err(Failure::NeedsHuman(why));
        }
        self.desk.send(&[button_input(b, down)])
    }

    pub fn wheel(&self, dx: i32, dy: i32) -> Result<()> {
        if let Some(why) = self.desk.window_at_cursor() {
            return Err(Failure::NeedsHuman(why));
        }
        // The wheel turned forward (up) is positive on Windows; down is positive in commands. Right is positive on both.
        for (n, flags, sign) in [(dy, MOUSEEVENTF_WHEEL, -1), (dx, MOUSEEVENTF_HWHEEL, 1)] {
            for _ in 0..n.unsigned_abs() {
                self.desk.send(&[mouse(flags, 0, 0, sign * n.signum() * WHEEL_DELTA)])?;
                sleep(Duration::from_millis(15));
            }
        }
        Ok(())
    }

    /// Presses or lets go a key: a character's with Shift when the layout needs it for it ("+" on a US keyboard).
    pub fn key(&self, k: &Key, down: bool) -> Result<()> {
        if !down {
            let held = self.held.lock().unwrap_or_else(|e| e.into_inner()).remove(k);
            let pressed = match held {
                Some(p) => p,
                // Not pressed by gasho-senju: let go as the layout has it now.
                None => self.pressed(k)?,
            };
            return self.desk.send(&pressed.inputs(false));
        }
        if let Some(why) = self.desk.foreground() {
            return Err(Failure::NeedsHuman(why));
        }
        let pressed = self.pressed(k)?;
        self.desk.send(&pressed.inputs(true))?;
        self.held.lock().unwrap_or_else(|e| e.into_inner()).insert(*k, pressed);
        Ok(())
    }

    fn pressed(&self, k: &Key) -> Result<Pressed> {
        let (vk, extended, shift) = virtual_key(k, |c| {
            let on_layout = self.desk.char_key(c);
            // Pressed alone, the letter's key would type another character.
            if self.in_shortcut() {
                on_layout.or_else(|e| latin_key(c).ok_or(e))
            } else {
                on_layout
            }
        })?;
        Ok(Pressed::new(vk, extended, shift))
    }

    /// Whether Ctrl, Alt or the Windows key is down: a key pressed now is a shortcut's.
    fn in_shortcut(&self) -> bool {
        let held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        [Modifier::Ctrl, Modifier::Alt, Modifier::Super]
            .iter()
            .any(|m| held.contains_key(&Key::Modifier(*m)))
    }

    pub fn type_text(&self, text: &str, interval: Duration, stopped: &dyn Fn() -> bool) -> Result<()> {
        if let Some(why) = self.desk.foreground() {
            return Err(Failure::NeedsHuman(why));
        }
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            if stopped() {
                return Err(Failure::Stopped);
            }
            match c {
                // As the keys, as the person types them: an edit box takes Enter as a new line.
                '\n' => self
                    .desk
                    .send(&[key_input(VK_RETURN, false, true), key_input(VK_RETURN, false, false)])?,
                '\t' => self
                    .desk
                    .send(&[key_input(VK_TAB, false, true), key_input(VK_TAB, false, false)])?,
                _ => {
                    let mut buf = [0u16; 2];
                    let units = c.encode_utf16(&mut buf);
                    // A character beyond the BMP goes as its two halves (a surrogate pair), each down and up.
                    let inputs: Vec<INPUT> = units
                        .iter()
                        .map(|u| unicode(*u, true))
                        .chain(units.iter().map(|u| unicode(*u, false)))
                        .collect();
                    self.desk.send(&inputs)?;
                }
            }
            sleep(interval);
        }
        Ok(())
    }
}

/// A key's virtual key, whether it is one of the extended keys (on the keyboard's own block, not the numeric pad's),
/// and whether Shift goes with it: a character's is where `char_key` finds it on the layout.
fn virtual_key(
    k: &Key,
    char_key: impl FnOnce(char) -> Result<(VIRTUAL_KEY, bool)>,
) -> Result<(VIRTUAL_KEY, bool, bool)> {
    let (vk, extended) = match k {
        Key::Modifier(Modifier::Shift) => (VK_LSHIFT, false),
        Key::Modifier(Modifier::Ctrl) => (VK_LCONTROL, false),
        Key::Modifier(Modifier::Alt) => (VK_LMENU, false),
        Key::Modifier(Modifier::Super) => (VK_LWIN, true),
        Key::Named(n) => match n {
            Named::Return => (VK_RETURN, false),
            Named::Tab => (VK_TAB, false),
            Named::Escape => (VK_ESCAPE, false),
            Named::BackSpace => (VK_BACK, false),
            Named::Delete => (VK_DELETE, true),
            Named::Insert => (VK_INSERT, true),
            Named::Home => (VK_HOME, true),
            Named::End => (VK_END, true),
            Named::PageUp => (VK_PRIOR, true),
            Named::PageDown => (VK_NEXT, true),
            Named::Left => (VK_LEFT, true),
            Named::Right => (VK_RIGHT, true),
            Named::Up => (VK_UP, true),
            Named::Down => (VK_DOWN, true),
            Named::Space => (VK_SPACE, false),
            Named::Menu => (VK_APPS, true),
            Named::CapsLock => (VK_CAPITAL, false),
            Named::Print => (VK_SNAPSHOT, true),
            Named::Pause => (VK_PAUSE, false),
            Named::F(n) => (VIRTUAL_KEY(VK_F1.0 + u16::from(*n) - 1), false),
        },
        Key::Char(c) => {
            let (vk, shift) = char_key(*c)?;
            return Ok((vk, false, shift));
        }
    };
    Ok((vk, extended, false))
}

/// The keyboard's layout of the window in front.
pub(crate) fn layout_in_front() -> HKL {
    unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        GetKeyboardLayout(thread)
    }
}

/// The key of a character on `layout`, and whether Shift is needed for it.
fn char_key(c: char, layout: HKL) -> Result<(VIRTUAL_KEY, bool)> {
    let mut units = [0u16; 2];
    let units = c.encode_utf16(&mut units);
    let scan = if units.len() == 1 {
        unsafe { VkKeyScanExW(units[0], layout) }
    } else {
        -1
    };
    if scan == -1 {
        return Err(Failure::Unsupported(format!(
            "キーボードに「{c}」のキーがありません。字は type_text で打ってください。"
        )));
    }
    let (vk, state) = ((scan as u16) & 0xff, ((scan as u16) >> 8) & 0xff);
    // Ctrl or Alt with it: a character of AltGr.
    if state & 0b110 != 0 {
        return Err(Failure::Unsupported(format!(
            "「{c}」は、このキーボードでは AltGr で打つ字なので、キーとしては押せません。type_text で打ってください。"
        )));
    }
    Ok((VIRTUAL_KEY(vk), state & 1 != 0))
}

/// The key of a letter or a digit on any layout, and whether Shift goes with it (a capital's). Programs read shortcuts
/// by the virtual key, which is the letter's own even where the layout has no Latin letters (Russian, Greek): the
/// person's Ctrl+C works there.
fn latin_key(c: char) -> Option<(VIRTUAL_KEY, bool)> {
    c.is_ascii_alphanumeric()
        .then(|| (VIRTUAL_KEY(c.to_ascii_uppercase() as u16), c.is_ascii_uppercase()))
}

/// A key as it is sent: its virtual key and scan code, whether it is one of the extended keys, and whether Shift goes
/// with it.
#[derive(Clone, Copy)]
struct Pressed {
    vk: VIRTUAL_KEY,
    scan: u16,
    extended: bool,
    shift: bool,
}

impl Pressed {
    fn new(vk: VIRTUAL_KEY, extended: bool, shift: bool) -> Pressed {
        let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) } as u16;
        Pressed {
            vk,
            scan,
            extended,
            shift,
        }
    }

    fn input(&self, down: bool) -> INPUT {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if self.extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !down {
            flags |= KEYEVENTF_KEYUP;
        }
        keyboard(self.vk, self.scan, flags)
    }

    /// The key going down after Shift, or coming up before it.
    fn inputs(&self, down: bool) -> Vec<INPUT> {
        let it = self.input(down);
        if !self.shift {
            return vec![it];
        }
        let sh = key_input(VK_LSHIFT, false, down);
        if down { vec![sh, it] } else { vec![it, sh] }
    }
}

fn key_input(vk: VIRTUAL_KEY, extended: bool, down: bool) -> INPUT {
    Pressed::new(vk, extended, false).input(down)
}

/// The key of the stop key's combo on `layout`, for RegisterHotKey.
pub(crate) fn hot_key(k: &Key, layout: HKL) -> Result<VIRTUAL_KEY> {
    virtual_key(k, |c| char_key(c, layout).or_else(|e| latin_key(c).ok_or(e))).map(|(vk, _, _)| vk)
}

fn unicode(unit: u16, down: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    keyboard(VIRTUAL_KEY(0), unit, flags)
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        KLF_NOTELLSHELL, LoadKeyboardLayoutW, UnloadKeyboardLayout, VK_1, VK_7, VK_A, VK_C, VK_OEM_PLUS, VK_S, VK_W,
        VK_Z,
    };
    use windows::core::{PCWSTR, w};

    use super::*;

    type Layout = [(char, (VIRTUAL_KEY, bool))];
    /// The keys sent: each one's virtual key, and whether it went down.
    type Sent = [(VIRTUAL_KEY, bool)];

    /// A desktop of the test's: it keeps what is sent, and has the window under the pointer and the layout it is told.
    #[derive(Default)]
    struct TestDesk {
        sent: Mutex<Vec<INPUT>>,
        at_cursor: Option<String>,
        layout: Mutex<HashMap<char, (VIRTUAL_KEY, bool)>>,
    }

    impl TestDesk {
        fn with_layout(layout: &Layout) -> TestDesk {
            let desk = TestDesk::default();
            desk.set_layout(layout);
            desk
        }

        /// The window in front changes to one with `layout`.
        fn set_layout(&self, layout: &Layout) {
            *self.layout.lock().unwrap() = layout.iter().copied().collect();
        }

        fn sent(&self) -> usize {
            self.sent.lock().unwrap().len()
        }

        /// The keys sent: each one's virtual key, and whether it went down.
        fn keys(&self) -> Vec<(VIRTUAL_KEY, bool)> {
            let sent = self.sent.lock().unwrap();
            sent.iter()
                .map(|i| {
                    let ki = unsafe { i.Anonymous.ki };
                    (ki.wVk, !ki.dwFlags.contains(KEYEVENTF_KEYUP))
                })
                .collect()
        }
    }

    impl Desk for TestDesk {
        fn send(&self, inputs: &[INPUT]) -> Result<()> {
            self.sent.lock().unwrap().extend_from_slice(inputs);
            Ok(())
        }

        fn window_at_cursor(&self) -> Option<String> {
            self.at_cursor.clone()
        }

        fn foreground(&self) -> Option<String> {
            None
        }

        fn char_key(&self, c: char) -> Result<(VIRTUAL_KEY, bool)> {
            self.layout
                .lock()
                .unwrap()
                .get(&c)
                .copied()
                .ok_or_else(|| Failure::Unsupported(format!("キーボードに「{c}」のキーがありません。")))
        }
    }

    /// One of Windows' own keyboard layouts, by its name (KLID).
    struct Loaded(HKL);

    impl Loaded {
        fn new(name: PCWSTR) -> Loaded {
            Loaded(unsafe { LoadKeyboardLayoutW(name, KLF_NOTELLSHELL) }.unwrap())
        }

        /// A desktop whose window in front has this layout, as far as `chars` go.
        fn desk(&self, chars: &str) -> TestDesk {
            let keys: Vec<_> = chars
                .chars()
                .filter_map(|c| char_key(c, self.0).ok().map(|key| (c, key)))
                .collect();
            TestDesk::with_layout(&keys)
        }
    }

    impl Drop for Loaded {
        fn drop(&mut self) {
            // The desktop's own layout stays.
            if self.0 != unsafe { GetKeyboardLayout(0) } {
                let _ = unsafe { UnloadKeyboardLayout(self.0) };
            }
        }
    }

    #[test]
    fn on_a_layout_without_latin_letters_shortcuts_and_the_stop_key_have_the_keys_the_person_presses() {
        let russian = Loaded::new(w!("00000419"));
        // The key of "c" has the Cyrillic "с" there, and no key has "c".
        assert_eq!(char_key('с', russian.0), Ok((VK_C, false)));
        assert!(char_key('c', russian.0).is_err());
        let c = Key::Char('c');
        for m in [Modifier::Ctrl, Modifier::Alt, Modifier::Super] {
            let input = Input::on(russian.desk("c"));
            input.key(&Key::Modifier(m), true).unwrap();
            input.key(&c, true).unwrap();
            input.key(&c, false).unwrap();
            assert_eq!(input.desk.keys()[1..], [(VK_C, true), (VK_C, false)], "{m:?}");
        }
        assert_eq!(hot_key(&Key::Char('s'), russian.0), Ok(VK_S));
        assert_eq!(hot_key(&Key::Char('1'), russian.0), Ok(VK_1));

        // Alone, or with Shift only, that key would type "с" for "c": it is not pressed.
        let input = Input::on(russian.desk("c"));
        assert!(matches!(input.key(&c, true), Err(Failure::Unsupported(_))));
        input.key(&Key::Modifier(Modifier::Shift), true).unwrap();
        assert!(matches!(input.key(&c, true), Err(Failure::Unsupported(_))));
        assert_eq!(input.desk.keys(), [(VK_LSHIFT, true)]);
        // Other characters' keys differ between layouts.
        let input = Input::on(russian.desk("["));
        input.key(&Key::Modifier(Modifier::Ctrl), true).unwrap();
        assert!(matches!(input.key(&Key::Char('['), true), Err(Failure::Unsupported(_))));
        assert!(hot_key(&Key::Char('['), russian.0).is_err());
    }

    #[test]
    fn on_a_layout_with_latin_letters_a_characters_key_and_its_shift_are_the_layouts() {
        let cases = [
            // US, German (QWERTZ) and French (AZERTY: the digits need Shift).
            (
                w!("00000409"),
                [('c', VK_C, false), ('1', VK_1, false), ('+', VK_OEM_PLUS, true)],
            ),
            (
                w!("00000407"),
                [('z', VK_Z, false), ('/', VK_7, true), ('+', VK_OEM_PLUS, false)],
            ),
            (
                w!("0000040c"),
                [('a', VK_A, false), ('1', VK_1, true), ('+', VK_OEM_PLUS, true)],
            ),
        ];
        for (name, keys) in cases {
            let layout = Loaded::new(name);
            for (c, vk, shift) in keys {
                let input = Input::on(layout.desk(&c.to_string()));
                input.key(&Key::Modifier(Modifier::Ctrl), true).unwrap();
                input.key(&Key::Char(c), true).unwrap();
                let mut sent = vec![(VK_LCONTROL, true), (vk, true)];
                if shift {
                    sent.insert(1, (VK_LSHIFT, true));
                }
                assert_eq!(input.desk.keys(), sent, "{c:?} on {:?}", layout.0);
                assert_eq!(hot_key(&Key::Char(c), layout.0), Ok(vk), "{c:?} on {:?}", layout.0);
            }
        }
    }

    #[test]
    fn the_wheel_over_a_window_it_may_not_operate_is_not_turned_and_waits_for_the_person() {
        // An administrator's window under the pointer, not in front (in front, no command goes at all).
        let why = "管理者の権限で動く窓（notepad.exe）が操作の先にあります。";
        let admin = Input::on(TestDesk {
            at_cursor: Some(why.into()),
            ..TestDesk::default()
        });
        assert_eq!(admin.wheel(1, 3), Err(Failure::NeedsHuman(why.into())));
        assert_eq!(admin.desk.sent(), 0);
        // Over a window it may operate, the wheel turns.
        let other = Input::on(TestDesk::default());
        other.wheel(1, 3).unwrap();
        assert_eq!(other.desk.sent(), 4);
    }

    #[test]
    fn a_key_comes_up_as_it_went_down_though_the_window_in_front_and_its_layout_changed() {
        // Pressed on a US keyboard's layout; ctrl+w closes the window in front, and the next has a layout of its own.
        let us: &Layout = &[('w', (VK_W, false)), ('+', (VK_OEM_PLUS, true))];
        let plus = [
            (VK_LSHIFT, true),
            (VK_OEM_PLUS, true),
            (VK_OEM_PLUS, false),
            (VK_LSHIFT, false),
        ];
        let cases: [(char, &Layout, &Sent); 3] = [
            // A Russian keyboard's has no "w".
            ('w', &[], &[(VK_W, true), (VK_W, false)]),
            // A German keyboard's has "+" on the same key without Shift; a Czech keyboard's, on "1" without Shift.
            ('+', &[('+', (VK_OEM_PLUS, false))], &plus),
            ('+', &[('+', (VK_1, false))], &plus),
        ];
        for (c, then, keys) in cases {
            let input = Input::on(TestDesk::with_layout(us));
            input.key(&Key::Char(c), true).unwrap();
            input.desk.set_layout(then);
            input.key(&Key::Char(c), false).unwrap();
            assert_eq!(input.desk.keys(), keys, "{c:?}, then {then:?}");
        }
    }

    #[test]
    fn absolute_coordinates_come_back_as_the_same_pixel() {
        for (origin, size) in [(0, 1024), (0, 1440), (-1920, 4480), (0, 3840), (-1080, 2160)] {
            for v in [origin, origin + 1, origin + 250, origin + size / 2, origin + size - 1] {
                let n = i64::from(normalized(v, origin, size));
                // As Windows turns them back: n × size / 65536 from the origin.
                assert_eq!(
                    i64::from(origin) + n * i64::from(size) / 65536,
                    i64::from(v),
                    "{v} in {origin}+{size}"
                );
            }
        }
    }
}
