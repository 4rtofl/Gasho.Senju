// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju's part for X11 (4rtofl/Gasho.Epic#782), with x11rb (no C library): screens from RandR, captures with
//! GetImage, input with XTest, the person's input told apart by XInput2's raw events, the stop key by a grab of the
//! root window, a small mark of gasho-senju's state in a corner, and the screen saver as a reason to wait for the
//! person.
//!
//! Characters are looked for on XTest's keyboard, which may have another layout than the person's: the X server's
//! settings (localectl set-x11-keymap) give one to the physical keyboards alone, and the master keyboard has the layout
//! of whichever was used last. Those it has in the layout in use (XKB's group) are typed as their keys. One it does not
//! have there (Japanese, or a Latin letter while a Russian layout is in use) is put on a spare key for a moment, as
//! xdotool does: at 15-40 ms apart, apps read some of them under the next one (characters dropped and doubled), so
//! these go at least 80 ms apart.
pub mod keysym;
mod pixels;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gasho_senju_core::image::Frame;
use gasho_senju_core::keys::{self, Combo, Key, Modifier};
use gasho_senju_core::platform::{Button, Display, Event, Events, Failure, Platform, Result, Shown};
use gasho_senju_core::protocol::SenjuPlatform;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::screensaver::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    self, ConnectionExt as _, CreateWindowAux, EventMask, GrabMode, ModMask, StackMode, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::keysym::Keysym;
use crate::pixels::PixelFormat;

/// What can be set.
#[derive(Clone, Debug)]
pub struct Options {
    /// The X display (":0"); $DISPLAY when None.
    pub display: Option<String>,
    /// Stops gasho-senju, and starts it again pressed by the person.
    pub stop_key: Combo,
    /// Shows gasho-senju's state in a corner of the main screen.
    pub mark: bool,
    /// Between characters put on a spare key: at least 80 ms.
    pub remapped_interval: Duration,
    /// Between characters the keyboard has.
    pub key_interval: Duration,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            display: None,
            stop_key: keys::parse_combo(DEFAULT_STOP_KEY).expect("the stop key reads"),
            mark: true,
            remapped_interval: Duration::from_millis(100),
            key_interval: Duration::from_millis(15),
        }
    }
}

pub const DEFAULT_STOP_KEY: &str = "ctrl+alt+shift+s";

/// How long after gasho-senju's own input the raw events of XTest are taken as its own.
const OWN_INPUT: Duration = Duration::from_millis(500);
const MARK_SIZE: u16 = 12;

fn x(e: impl std::fmt::Display) -> Failure {
    Failure::Failed(format!("X11: {e}"))
}

/// A key's keysyms in each of its groups: the one with no modifier, and the one Shift gives (none when Shift gives the
/// same level); and XKB's group info for it, which says what group it takes when the one in use is beyond its own.
struct KeyGroups {
    syms: Vec<[Keysym; 2]>,
    info: u8,
}

impl KeyGroups {
    /// Its keysyms in the keyboard's group `group`, brought into the key's own groups as XKB does.
    fn group(&self, group: u8) -> Option<&[Keysym; 2]> {
        let n = self.syms.len() as u8;
        if n == 0 {
            return None;
        }
        let g = if group < n {
            group
        } else if self.info & u8::from(xkb::GroupsWrap::CLAMP_INTO_RANGE) != 0 {
            n - 1
        } else if self.info & u8::from(xkb::GroupsWrap::REDIRECT_INTO_RANGE) != 0 {
            Some((self.info >> 4) & 3).filter(|to| *to < n).unwrap_or(0)
        } else {
            group % n
        };
        self.syms.get(usize::from(g))
    }
}

/// The level a key type gives with `mods` down.
fn level(t: &xkb::KeyType, mods: ModMask) -> usize {
    let mods = mods & t.mods_mask;
    t.map
        .iter()
        .find(|e| e.active && e.mods_mask == mods)
        .map_or(0, |e| usize::from(e.level))
}

/// A keyboard's mapping, from XKB: where each keysym is in the group (layout) in use, its key and whether Shift is
/// needed for it; and a key with none for characters it lacks.
struct Keyboard {
    keys: BTreeMap<u8, KeyGroups>,
    at: HashMap<Keysym, (u8, bool)>,
    spare: Option<u8>,
    /// What the spare key is put on now.
    bound: Option<Keysym>,
    /// When it was last pressed: it is put on another keysym only so long after.
    pressed: Option<Instant>,
}

struct Shared {
    conn: RustConnection,
    root: Window,
    root_size: (u16, u16),
    format: PixelFormat,
    keyboard: Mutex<Keyboard>,
    /// The keys `press` has down, by keysym: each key, and the Shift pressed for it.
    down: Mutex<HashMap<Keysym, (u8, Option<u8>)>>,
    /// Until when (ms since `epoch`) raw events of XTest are gasho-senju's own.
    own_until: AtomicU64,
    epoch: Instant,
    /// The XTest devices (by XInput2's ids): what gasho-senju sends input with.
    xtest: Mutex<HashSet<u16>>,
    /// The keyboard among them: `keyboard` is its mapping.
    xtest_keyboard: u16,
    options: Options,
    stop_keycode: Option<u8>,
    mark: Option<Window>,
    colors: HashMap<&'static str, u32>,
    saver: bool,
    events: Events,
}

/// The X11 part. Its thread reads the X server's events as long as it lives.
pub struct X11 {
    s: Arc<Shared>,
}

impl Keyboard {
    /// Where each keysym is in the group `group`.
    fn table(&self, group: u8) -> HashMap<Keysym, (u8, bool)> {
        let mut at = HashMap::new();
        // Without Shift first: a keysym the group has without it is typed so.
        for shift in [false, true] {
            for (kc, k) in &self.keys {
                if Some(*kc) == self.spare {
                    continue;
                }
                if let Some(syms) = k.group(group) {
                    let sym = syms[usize::from(shift)];
                    if sym != keysym::NO_SYMBOL {
                        at.entry(sym).or_insert((*kc, shift));
                    }
                }
            }
        }
        at
    }

    /// Takes the group `group` (XKB's state) as the one in use.
    fn use_group(&mut self, group: u8) {
        self.at = self.table(group);
    }

    /// Whether a key has no keysym.
    fn is_empty(&self, kc: u8) -> bool {
        self.keys
            .get(&kc)
            .is_some_and(|k| k.syms.iter().flatten().all(|s| *s == keysym::NO_SYMBOL))
    }

    /// The key of a keysym in the first group that has it: the stop key is grabbed by its key, the same one whatever
    /// group is in use, now or later.
    fn key_of(&self, sym: Keysym) -> Option<u8> {
        (0..4).find_map(|group| self.table(group).get(&sym).map(|(kc, _)| *kc))
    }
}

/// The mapping of the keyboard `device`, in the group in use (the master keyboard's: apps read every key in it).
fn load_keyboard(
    conn: &RustConnection,
    device: xkb::DeviceSpec,
    spare: Option<u8>,
) -> std::result::Result<Keyboard, String> {
    let m = conn
        .send_trait_request_with_reply(xkb::GetMapRequest {
            device_spec: device,
            full: xkb::MapPart::KEY_TYPES | xkb::MapPart::KEY_SYMS,
            ..Default::default()
        })
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    let group = conn
        .xkb_get_state(xkb::ID::USE_CORE_KBD.into())
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?
        .group;
    let types = m.map.types_rtrn.unwrap_or_default();
    let mut keys = BTreeMap::new();
    for (kc, k) in (m.first_key_sym..=u8::MAX).zip(m.map.syms_rtrn.unwrap_or_default()) {
        let width = usize::from(k.width);
        let syms = (0..usize::from(k.group_info & 0x0f).min(4))
            .map(|g| {
                let sym = |l: usize| {
                    if l < width {
                        k.syms.get(g * width + l).copied().unwrap_or(keysym::NO_SYMBOL)
                    } else {
                        keysym::NO_SYMBOL
                    }
                };
                let (plain, shifted) = types
                    .get(usize::from(k.kt_index[g]))
                    .map_or((0, 1), |t| (level(t, ModMask::from(0u16)), level(t, ModMask::SHIFT)));
                [
                    sym(plain),
                    if shifted == plain {
                        keysym::NO_SYMBOL
                    } else {
                        sym(shifted)
                    },
                ]
            })
            .collect();
        keys.insert(
            kc,
            KeyGroups {
                syms,
                info: k.group_info,
            },
        );
    }
    // What the spare key has now: gasho-senju's own, or nothing once a new keyboard (setxkbmap) took it off.
    let bound = spare
        .and_then(|kc| keys.get(&kc))
        .and_then(|k| k.group(0))
        .map(|s| s[0])
        .filter(|s| *s != keysym::NO_SYMBOL);
    let mut kb = Keyboard {
        keys,
        at: HashMap::new(),
        spare,
        bound,
        pressed: None,
    };
    kb.use_group(group.into());
    Ok(kb)
}

/// The XTest devices, by XInput2's ids, and the keyboard among them.
fn xtest_devices(conn: &RustConnection) -> (HashSet<u16>, Option<u16>) {
    let Ok(Ok(r)) = conn.xinput_xi_query_device(xinput::Device::ALL).map(|c| c.reply()) else {
        return Default::default();
    };
    let xtest = || {
        r.infos
            .iter()
            .filter(|d| String::from_utf8_lossy(&d.name).contains("XTEST"))
    };
    // The first: a second pointer and keyboard (MPX) bring devices of their own, which come after it.
    let keyboard = xtest().find(|d| d.type_ == xinput::DeviceType::SLAVE_KEYBOARD);
    (xtest().map(|d| d.deviceid).collect(), keyboard.map(|d| d.deviceid))
}

fn mod_mask(m: Modifier) -> ModMask {
    match m {
        Modifier::Shift => ModMask::SHIFT,
        Modifier::Ctrl => ModMask::CONTROL,
        Modifier::Alt => ModMask::M1,
        Modifier::Super => ModMask::M4,
    }
}

impl X11 {
    /// Connects to the X display and starts reading its events.
    pub fn open(options: Options, events: Events) -> std::result::Result<X11, String> {
        let (conn, screen) = x11rb::connect(options.display.as_deref()).map_err(|e| {
            format!(
                "cannot open the X display {}: {e}",
                options
                    .display
                    .clone()
                    .or_else(|| std::env::var("DISPLAY").ok())
                    .unwrap_or_default()
            )
        })?;
        let setup = conn.setup();
        let sc = &setup.roots[screen];
        let root = sc.root;
        let root_size = (sc.width_in_pixels, sc.height_in_pixels);
        let format = PixelFormat::of(setup, sc)?;
        let need = |name: &str, present: bool| {
            if present {
                Ok(())
            } else {
                Err(format!("the X server has no {name} extension"))
            }
        };
        need(
            "XTEST",
            conn.extension_information(x11rb::protocol::xtest::X11_EXTENSION_NAME)
                .map_err(|e| e.to_string())?
                .is_some(),
        )?;
        need(
            "XKEYBOARD",
            conn.extension_information(xkb::X11_EXTENSION_NAME)
                .map_err(|e| e.to_string())?
                .is_some(),
        )?;
        if !conn
            .xkb_use_extension(1, 0)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .supported
        {
            return Err("the X server's XKEYBOARD is older than 1.0".into());
        }
        let xi = conn
            .xinput_xi_query_version(2, 2)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| format!("the X server has no XInput2: {e}"))?;
        if (xi.major_version, xi.minor_version) < (2, 0) {
            return Err("the X server's XInput is older than 2.0".into());
        }
        let saver = conn
            .extension_information(screensaver::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some();
        let randr = conn
            .extension_information(randr::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some();

        let kbd = xkb::ID::USE_CORE_KBD.into();
        // Held down, the stop key repeats its press: asked so, the X server sends no release between the repeats.
        let repeats = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        let _ = conn
            .xkb_per_client_flags(kbd, repeats, repeats, 0u16.into(), 0u16.into(), 0u16.into())
            .map(|c| c.reply());
        // The keyboard's changes: its mapping (gasho-senju's spare key too), a new one (setxkbmap), and the group in
        // use. Once XKB is used, the core MappingNotify comes only for the parts selected here.
        let parts = xkb::MapPart::KEY_TYPES | xkb::MapPart::KEY_SYMS;
        let group = xkb::StatePart::GROUP_STATE;
        conn.xkb_select_events(
            kbd,
            0u16.into(),
            xkb::EventType::NEW_KEYBOARD_NOTIFY | xkb::EventType::MAP_NOTIFY,
            parts,
            parts,
            &xkb::SelectEventsAux::new().state_notify(xkb::SelectEventsAuxStateNotify {
                affect_state: group,
                state_details: group,
            }),
        )
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| format!("cannot follow the keyboard's changes: {e}"))?;
        let (xtest, Some(xtest_keyboard)) = xtest_devices(&conn) else {
            return Err(
                "the X server shows no XTEST device: the person's input could not be told from gasho-senju's".into(),
            );
        };
        let mut keyboard = load_keyboard(&conn, xtest_keyboard, None)?;
        let persons = load_keyboard(&conn, kbd, None)?;
        // The highest key with no keysym on both (what is put on it goes on every keyboard), chosen once: later
        // mappings have gasho-senju's own on it.
        keyboard.spare = (0..=u8::MAX)
            .rev()
            .find(|kc| keyboard.is_empty(*kc) && persons.is_empty(*kc));
        // The person's input, from every device, and the devices coming and going.
        conn.xinput_xi_select_events(
            root,
            &[xinput::EventMask {
                deviceid: xinput::Device::ALL_MASTER.into(),
                mask: vec![
                    xinput::XIEventMask::RAW_KEY_PRESS
                        | xinput::XIEventMask::RAW_BUTTON_PRESS
                        | xinput::XIEventMask::RAW_MOTION,
                ],
            }],
        )
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| format!("cannot read the input's raw events: {e}"))?;
        conn.xinput_xi_select_events(
            root,
            &[xinput::EventMask {
                deviceid: xinput::Device::ALL.into(),
                mask: vec![xinput::XIEventMask::HIERARCHY],
            }],
        )
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| e.to_string())?;
        if randr {
            let _ = conn.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE);
        }

        // The stop key, on the person's keyboard, whatever Caps Lock and Num Lock are.
        let mut mods = ModMask::from(0u16);
        let mut main_key = None;
        for k in &options.stop_key {
            match k {
                Key::Modifier(m) => mods |= mod_mask(*m),
                other => main_key = Some(keysym::of_key(other)),
            }
        }
        let stop_keycode = if let Some(sym) = main_key
            && let Some(kc) = persons.key_of(sym)
        {
            let mut grabbed = true;
            for extra in [
                0u16,
                u16::from(ModMask::LOCK),
                u16::from(ModMask::M2),
                u16::from(ModMask::LOCK | ModMask::M2),
            ] {
                let ok = conn
                    .grab_key(
                        false,
                        root,
                        mods | ModMask::from(extra),
                        kc,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                    )
                    .map_err(|e| e.to_string())?
                    .check();
                grabbed &= ok.is_ok();
            }
            if !grabbed {
                return Err("another program holds the stop key: choose another one (--stop-key)".into());
            }
            Some(kc)
        } else {
            return Err("the keyboard has no key for the stop key: choose another one (--stop-key)".into());
        };

        let colors = pixels::colors(&format);
        let mark = if options.mark {
            Some(Self::make_mark(&conn, root, sc, &colors)?)
        } else {
            None
        };
        conn.flush().map_err(|e| e.to_string())?;

        let s = Arc::new(Shared {
            conn,
            root,
            root_size,
            format,
            keyboard: Mutex::new(keyboard),
            down: Mutex::new(HashMap::new()),
            own_until: AtomicU64::new(0),
            epoch: Instant::now(),
            xtest: Mutex::new(xtest),
            xtest_keyboard,
            options,
            stop_keycode,
            mark,
            colors,
            saver,
            events,
        });
        let reader = s.clone();
        std::thread::Builder::new()
            .name("x11-events".into())
            .spawn(move || reader.read_events())
            .map_err(|e| e.to_string())?;
        let me = X11 { s };
        if let Some(w) = mark {
            // At the top right of the main screen.
            if let Ok(ds) = me.displays()
                && let Some(d) = ds.iter().find(|d| d.primary).or(ds.first())
            {
                let at = xproto::ConfigureWindowAux::new()
                    .x(d.x + d.width as i32 - i32::from(MARK_SIZE) - 4)
                    .y(d.y + 4)
                    .stack_mode(StackMode::ABOVE);
                let _ = me.s.conn.configure_window(w, &at);
                let _ = me.s.conn.flush();
            }
        }
        Ok(me)
    }

    fn make_mark(
        conn: &RustConnection,
        root: Window,
        sc: &xproto::Screen,
        colors: &HashMap<&'static str, u32>,
    ) -> std::result::Result<Window, String> {
        let w = conn.generate_id().map_err(|e| e.to_string())?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            w,
            root,
            (sc.width_in_pixels as i16) - MARK_SIZE as i16 - 4,
            4,
            MARK_SIZE,
            MARK_SIZE,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixel(colors["offline"])
                .event_mask(EventMask::NO_EVENT),
        )
        .map_err(|e| e.to_string())?;
        let _ = conn.change_property8(
            xproto::PropMode::REPLACE,
            w,
            xproto::AtomEnum::WM_NAME,
            xproto::AtomEnum::STRING,
            b"gasho-senju",
        );
        // Clicks go through it, to whatever is under it.
        if conn
            .extension_information(shape::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some()
        {
            let _ = conn.shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                xproto::ClipOrdering::UNSORTED,
                w,
                0,
                0,
                &[],
            );
        }
        conn.map_window(w).map_err(|e| e.to_string())?;
        Ok(w)
    }

    /// The X server's connection, for whoever needs more of it (the tests).
    pub fn connection(&self) -> &RustConnection {
        &self.s.conn
    }
}

impl Shared {
    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn own(&self) {
        self.own_until
            .store(self.now_ms() + OWN_INPUT.as_millis() as u64, Ordering::SeqCst);
    }

    fn is_own(&self) -> bool {
        self.now_ms() < self.own_until.load(Ordering::SeqCst)
    }

    fn read_events(&self) {
        // Whether the stop key is down, and when it was let go.
        let mut held = false;
        let mut released_at = None;
        loop {
            let e = match self.conn.wait_for_event() {
                Ok(e) => e,
                Err(e) => {
                    gasho_senju_core::log_warn!("the X server's connection ended: {e}");
                    (self.events)(Event::NeedsHuman(Some(
                        "X サーバーとのつながりが切れました。gasho-senju を起動し直してください。".into(),
                    )));
                    return;
                }
            };
            match e {
                XEvent::XinputRawMotion(r) => self.raw(r.sourceid),
                XEvent::XinputRawKeyPress(r) => self.raw(r.sourceid),
                XEvent::XinputRawButtonPress(r) => self.raw(r.sourceid),
                XEvent::XinputHierarchy(_) => *self.xtest.lock().unwrap() = xtest_devices(&self.conn).0,
                XEvent::KeyPress(k) if Some(k.detail) == self.stop_keycode => {
                    // Held down, the X server repeats the press: one press, however long. A repeat comes without a
                    // release before it (detectable autorepeat), or right after one of the same time from a server
                    // that does not do that.
                    let repeat = held || released_at == Some(k.time);
                    held = true;
                    if !repeat {
                        (self.events)(Event::StopKey { person: !self.is_own() })
                    }
                }
                XEvent::KeyRelease(k) if Some(k.detail) == self.stop_keycode => {
                    held = false;
                    released_at = Some(k.time);
                }
                XEvent::XkbStateNotify(e) => self.keyboard.lock().unwrap().use_group(e.group.into()),
                // Of any keyboard, XTest's too: the X server tells these whatever device was asked about.
                XEvent::XkbMapNotify(_) | XEvent::XkbNewKeyboardNotify(_) => {
                    let mut kb = self.keyboard.lock().unwrap();
                    if let Ok(mut fresh) = load_keyboard(&self.conn, self.xtest_keyboard, kb.spare) {
                        fresh.pressed = kb.pressed;
                        *kb = fresh;
                    }
                }
                XEvent::RandrScreenChangeNotify(_) => (self.events)(Event::ScreensChanged),
                _ => {}
            }
        }
    }

    /// A raw event of the input: the person's, unless it came from XTest while gasho-senju sends input itself.
    fn raw(&self, source: u16) {
        if self.xtest.lock().unwrap().contains(&source) && self.is_own() {
            return;
        }
        (self.events)(Event::Touched);
    }

    fn saver_is_on(&self) -> bool {
        self.saver
            && self
                .conn
                .screensaver_query_info(self.root)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|r| r.state == u8::from(screensaver::State::ON))
    }

    fn sync(&self) -> Result<()> {
        self.conn.get_input_focus().map_err(x)?.reply().map_err(x)?;
        Ok(())
    }

    fn fake(&self, kind: u8, detail: u8, x_: i16, y_: i16) -> Result<()> {
        self.own();
        self.conn
            .xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, self.root, x_, y_, 0)
            .map_err(x)?;
        Ok(())
    }

    fn key_code(&self, kc: u8, down: bool) -> Result<()> {
        self.fake(
            if down {
                xproto::KEY_PRESS_EVENT
            } else {
                xproto::KEY_RELEASE_EVENT
            },
            kc,
            0,
            0,
        )
    }

    /// Where a keysym is in the group in use: its key, and whether Shift is needed for it.
    fn find(&self, sym: Keysym) -> Option<(u8, bool)> {
        self.keyboard.lock().unwrap().at.get(&sym).copied()
    }

    /// Puts the spare key on `sym` (waiting until the last press on it has had time to be read).
    fn bind(&self, sym: Keysym) -> Result<u8> {
        let (spare, wait) = {
            let kb = self.keyboard.lock().unwrap();
            let Some(spare) = kb.spare else {
                return Err(Failure::Unsupported(
                    "キーボードに空いたキーが無いので、この文字は打てません。".into(),
                ));
            };
            if kb.bound == Some(sym) {
                return Ok(spare);
            }
            let wait = kb
                .pressed
                .map(|t| self.options.remapped_interval.saturating_sub(t.elapsed()))
                .unwrap_or_default();
            (spare, wait)
        };
        sleep(wait);
        self.conn.change_keyboard_mapping(1, spare, 2, &[sym, sym]).map_err(x)?;
        self.sync()?;
        let mut kb = self.keyboard.lock().unwrap();
        kb.bound = Some(sym);
        Ok(spare)
    }

    /// Takes the spare key off what it was put on, once its last press has had time to be read.
    fn unbind(&self) {
        let (wait, bound) = {
            let kb = self.keyboard.lock().unwrap();
            (
                kb.pressed
                    .map(|t| self.options.remapped_interval.saturating_sub(t.elapsed()))
                    .unwrap_or_default(),
                kb.bound.is_some(),
            )
        };
        if !bound {
            return;
        }
        sleep(wait);
        let spare = self.keyboard.lock().unwrap().spare;
        if let Some(spare) = spare {
            let _ = self.conn.change_keyboard_mapping(1, spare, 2, &[0, 0]);
            let _ = self.sync();
        }
        self.keyboard.lock().unwrap().bound = None;
    }

    /// The key to press for a keysym, and the Shift to press for it: the spare key when the group in use lacks it.
    fn place(&self, sym: Keysym) -> Result<(u8, Option<u8>)> {
        Ok(match self.find(sym) {
            Some((kc, true)) => (kc, self.find(keysym::SHIFT_L).map(|(k, _)| k)),
            Some((kc, false)) => (kc, None),
            None => (self.bind(sym)?, None),
        })
    }

    /// Presses or lets go a keysym, with Shift when it needs it, or on the spare key when the keyboard lacks it.
    fn press(&self, sym: Keysym, down: bool) -> Result<()> {
        // Let go, it is the key that was pressed, even when the group in use has changed since.
        let pressed = self.down.lock().unwrap().remove(&sym);
        let (kc, shift) = match pressed {
            Some(key) if !down => key,
            _ => self.place(sym)?,
        };
        if down {
            if let Some(s) = shift {
                self.key_code(s, true)?;
            }
            self.key_code(kc, true)?;
            self.down.lock().unwrap().insert(sym, (kc, shift));
        } else {
            self.key_code(kc, false)?;
            if let Some(s) = shift {
                self.key_code(s, false)?;
            }
        }
        {
            let mut kb = self.keyboard.lock().unwrap();
            if kb.spare == Some(kc) {
                kb.pressed = Some(Instant::now());
            }
        }
        self.sync()
    }
}

impl Platform for X11 {
    fn platform(&self) -> SenjuPlatform {
        SenjuPlatform::X11
    }

    fn displays(&self) -> Result<Vec<Display>> {
        let s = &self.s;
        let whole = || Display {
            id: "0".into(),
            name: None,
            primary: true,
            x: 0,
            y: 0,
            width: u32::from(s.root_size.0),
            height: u32::from(s.root_size.1),
            scale: None,
        };
        let Ok(Ok(m)) = s.conn.randr_get_monitors(s.root, true).map(|c| c.reply()) else {
            return Ok(vec![whole()]);
        };
        if m.monitors.is_empty() {
            return Ok(vec![whole()]);
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (i, mon) in m.monitors.iter().enumerate() {
            let name = s
                .conn
                .get_atom_name(mon.name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                .filter(|n| !n.is_empty());
            // Its name names it while it is there; the place in the list when names are not told apart.
            let id = match &name {
                Some(n) if seen.insert(n.clone()) => n.clone(),
                _ => i.to_string(),
            };
            out.push(Display {
                id,
                name,
                primary: mon.primary,
                x: i32::from(mon.x),
                y: i32::from(mon.y),
                width: u32::from(mon.width),
                height: u32::from(mon.height),
                scale: None,
            });
        }
        if !out.iter().any(|d| d.primary) {
            out[0].primary = true;
        }
        Ok(out)
    }

    fn capture(&self, d: &Display) -> Result<Frame> {
        let s = &self.s;
        let (w, h) = (d.width as u16, d.height as u16);
        let mut rgb = Vec::with_capacity(usize::from(w) * usize::from(h) * 3);
        // In strips, so that no reply is very large.
        let rows = (4 * 1024 * 1024 / (usize::from(w).max(1) * 4)).clamp(1, usize::from(h).max(1)) as u16;
        let mut y = 0u16;
        while y < h {
            let n = rows.min(h - y);
            let r = s
                .conn
                .get_image(
                    xproto::ImageFormat::Z_PIXMAP,
                    s.root,
                    d.x as i16,
                    (d.y + i32::from(y)) as i16,
                    w,
                    n,
                    !0,
                )
                .map_err(x)?
                .reply()
                .map_err(x)?;
            s.format
                .to_rgb(&r.data, w, n, r.depth, &mut rgb)
                .map_err(Failure::Failed)?;
            y += n;
        }
        Ok(Frame::new(u32::from(w), u32::from(h), rgb))
    }

    fn move_to(&self, x_: i32, y_: i32) -> Result<()> {
        self.s.fake(xproto::MOTION_NOTIFY_EVENT, 0, x_ as i16, y_ as i16)?;
        self.s.sync()
    }

    fn button(&self, b: Button, down: bool) -> Result<()> {
        let detail = match b {
            Button::Left => 1,
            Button::Middle => 2,
            Button::Right => 3,
        };
        let kind = if down {
            xproto::BUTTON_PRESS_EVENT
        } else {
            xproto::BUTTON_RELEASE_EVENT
        };
        self.s.fake(kind, detail, 0, 0)?;
        self.s.sync()
    }

    fn wheel(&self, dx: i32, dy: i32) -> Result<()> {
        // Buttons 4 and 5 turn it up and down, 6 and 7 left and right.
        for (n, back, forth) in [(dy, 4u8, 5u8), (dx, 6, 7)] {
            let b = if n < 0 { back } else { forth };
            for _ in 0..n.unsigned_abs() {
                self.s.fake(xproto::BUTTON_PRESS_EVENT, b, 0, 0)?;
                self.s.fake(xproto::BUTTON_RELEASE_EVENT, b, 0, 0)?;
                self.s.sync()?;
                sleep(Duration::from_millis(15));
            }
        }
        Ok(())
    }

    fn key(&self, k: &Key, down: bool) -> Result<()> {
        let sym = keysym::of_key(k);
        // A modifier is pressed as it is: Shift is not added to it.
        if let Key::Modifier(_) = k {
            let Some((kc, _)) = self.s.find(sym) else {
                return Err(Failure::Unsupported(format!("キーボードに {k:?} がありません。")));
            };
            self.s.key_code(kc, down)?;
            return self.s.sync();
        }
        self.s.press(sym, down)?;
        if !down && self.s.find(sym).is_none() {
            self.s.unbind();
        }
        Ok(())
    }

    fn type_text(&self, text: &str, stopped: &dyn Fn() -> bool) -> Result<()> {
        let s = &self.s;
        let out = (|| {
            for c in text.chars() {
                if c == '\r' {
                    continue;
                }
                if stopped() {
                    return Err(Failure::Stopped);
                }
                let sym = keysym::of_char(c);
                s.press(sym, true)?;
                s.press(sym, false)?;
                if s.find(sym).is_some() {
                    sleep(s.options.key_interval);
                }
            }
            Ok(())
        })();
        s.unbind();
        out
    }

    fn typing_time(&self, text: &str) -> Duration {
        let s = &self.s;
        text.chars()
            .map(|c| {
                if s.find(keysym::of_char(c)).is_some() {
                    s.options.key_interval + Duration::from_millis(5)
                } else {
                    s.options.remapped_interval + Duration::from_millis(10)
                }
            })
            .sum()
    }

    fn needs_human(&self) -> Option<String> {
        let s = &self.s;
        if !s.saver_is_on() {
            return None;
        }
        // The screen saver of the X server goes off as it does for any input; a lock screen keeps it on.
        let _ = s.conn.force_screen_saver(xproto::ScreenSaver::RESET);
        let _ = s.sync();
        sleep(Duration::from_millis(300));
        self.still_needs_human()
    }

    fn still_needs_human(&self) -> Option<String> {
        self.s
            .saver_is_on()
            .then(|| "画面が消えているか、ロックされています。人が画面を戻してください。".to_string())
    }

    fn stop_key(&self) -> Option<Combo> {
        Some(self.s.options.stop_key.clone())
    }

    fn show(&self, shown: Shown) {
        let s = &self.s;
        let Some(w) = s.mark else { return };
        let color = s.colors[match shown {
            Shown::Ready => "ready",
            Shown::Working => "working",
            Shown::Stopped => "stopped",
            Shown::NeedsHuman => "needsHuman",
            Shown::Offline => "offline",
        }];
        let _ = s
            .conn
            .change_window_attributes(w, &xproto::ChangeWindowAttributesAux::new().background_pixel(color));
        let _ = s.conn.clear_area(false, w, 0, 0, 0, 0);
        let _ = s
            .conn
            .configure_window(w, &xproto::ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = s.sync();
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        self.s.unbind();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keyboard of keys with their keysyms in each group, `group` in use.
    fn keyboard(keys: &[(u8, [[Keysym; 2]; 2])], group: u8) -> Keyboard {
        let mut kb = Keyboard {
            keys: keys
                .iter()
                .map(|(kc, syms)| {
                    let syms = syms.to_vec();
                    (*kc, KeyGroups { syms, info: 2 })
                })
                .collect(),
            at: HashMap::new(),
            spare: None,
            bound: None,
            pressed: None,
        };
        kb.use_group(group);
        kb
    }

    #[test]
    fn the_stop_key_is_the_same_key_whatever_layout_is_in_use() {
        const S: Keysym = 0x73;
        for group in [0, 1] {
            // "us,dvorak": both have it, on other keys.
            let both = [(39, [[S, 0x53], [0x6f, 0x4f]]), (47, [[0x3b, 0x3a], [S, 0x53]])];
            assert_eq!(keyboard(&both, group).key_of(S), Some(39));
            // "ru,us": the first has none.
            let second = [(39, [[0x6d9, 0x6f9], [S, 0x53]])];
            assert_eq!(keyboard(&second, group).key_of(S), Some(39));
        }
    }
}
