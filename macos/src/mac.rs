// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The part itself: screens from CoreGraphics (in points, the coordinates of input), captures with ScreenCaptureKit
//! (SCScreenshotManager, in the screen's pixels, as sRGB), input with CGEventPost, and the person's input told apart by
//! an event tap: an event gasho-senju posts carries [`MAGIC`] in its source's user data, any other is the person's.
//! The tap also takes the stop key away from the apps.
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::sleep;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, MainThreadBound};
use gasho_senju_core::image::Frame;
use gasho_senju_core::keys::{self, Combo, Key, Modifier};
use gasho_senju_core::platform::{Button, Display, Event, Events, Failure, Platform, Result, Shown};
use gasho_senju_core::protocol::SenjuPlatform;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem};
use objc2_core_foundation::{CFData, CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{
    CGDataProvider, CGDirectDisplayID, CGDisplayChangeSummaryFlags, CGDisplayMode, CGEvent, CGEventField, CGEventFlags,
    CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy,
    CGEventType, CGImage, CGMouseButton, CGScrollEventUnit, CGWindowListOption,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString, ns_string};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCStreamErrorCode,
};

use crate::clicks::Clicks;
use crate::keycode::{self, KeyCode};
use crate::pixels::{self, Layout};
use crate::prompts;

/// What can be set.
#[derive(Clone, Debug)]
pub struct Options {
    /// Stops gasho-senju, and starts it again pressed by the person.
    pub stop_key: Combo,
    /// Shows gasho-senju's state in the menu bar.
    pub mark: bool,
    /// Between characters typed.
    pub key_interval: Duration,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            stop_key: keys::parse_combo(DEFAULT_STOP_KEY).expect("the stop key reads"),
            mark: true,
            key_interval: Duration::from_millis(15),
        }
    }
}

pub const DEFAULT_STOP_KEY: &str = "ctrl+alt+shift+s";

/// The user data of the events gasho-senju posts ("gashosnj").
pub const MAGIC: i64 = 0x6761_7368_6f73_6e6a;
/// How long after gasho-senju's own input an event macOS made of it (no user data, not from the hardware) is taken as
/// its own.
const OWN_INPUT: Duration = Duration::from_millis(500);
/// How long a screenshot or the list of screens may take.
const CAPTURE_WAIT: Duration = Duration::from_secs(5);
/// ScreenCaptureKit's pixel format: kCVPixelFormatType_32BGRA.
const BGRA: u32 = u32::from_be_bytes(*b"BGRA");

fn failed(e: impl std::fmt::Display) -> Failure {
    Failure::Failed(format!("macOS: {e}"))
}

/// A thing of macOS's that may be used from any thread (CoreGraphics' event sources and ScreenCaptureKit's objects
/// are), but that its bindings do not mark so.
struct AnyThread<T>(T);
unsafe impl<T> Send for AnyThread<T> {}
unsafe impl<T> Sync for AnyThread<T> {}

/// What a screen is captured with, kept until the screens change.
struct Captor {
    filter: Retained<SCContentFilter>,
    config: Retained<SCStreamConfiguration>,
}

/// The mark in the menu bar: its item, and the menu's line of the state.
struct Mark {
    item: MainThreadBound<Retained<NSStatusItem>>,
    state: MainThreadBound<Retained<NSMenuItem>>,
}

#[derive(Default)]
struct Pointer {
    /// Where gasho-senju last put the pointer.
    at: Option<(i32, i32)>,
    /// The button it holds down, for a drag.
    held: Option<Button>,
    clicks: Clicks,
}

struct Shared {
    options: Options,
    events: Events,
    source: AnyThread<CFRetained<CGEventSource>>,
    /// The modifiers commands hold down.
    held: Mutex<CGEventFlags>,
    pointer: Mutex<Pointer>,
    /// Until when (ms since `epoch`) events macOS made are gasho-senju's own.
    own_until: AtomicU64,
    epoch: Instant,
    /// The stop key: its key and modifiers.
    stop_code: KeyCode,
    stop_flags: CGEventFlags,
    /// The stop key went down: its going up is taken away too.
    swallow_up: AtomicBool,
    /// The event tap, once macOS let gasho-senju make it (accessibility).
    tap: Mutex<Option<AnyThread<CFRetained<CFMachPort>>>>,
    captors: Mutex<HashMap<CGDirectDisplayID, AnyThread<Captor>>>,
    mark: Option<Mark>,
}

/// The macOS part. Make it on the main thread, which then runs the app ([`crate::app::run`]).
pub struct Macos {
    s: Arc<Shared>,
}

const FLAGS: [(Modifier, CGEventFlags); 4] = [
    (Modifier::Shift, CGEventFlags::MaskShift),
    (Modifier::Ctrl, CGEventFlags::MaskControl),
    (Modifier::Alt, CGEventFlags::MaskAlternate),
    (Modifier::Super, CGEventFlags::MaskCommand),
];

fn flag_of(m: Modifier) -> CGEventFlags {
    FLAGS
        .iter()
        .find(|(f, _)| *f == m)
        .map(|(_, x)| *x)
        .unwrap_or(CGEventFlags::empty())
}

fn modifiers_of(flags: CGEventFlags) -> CGEventFlags {
    flags
        & (CGEventFlags::MaskShift
            | CGEventFlags::MaskControl
            | CGEventFlags::MaskAlternate
            | CGEventFlags::MaskCommand)
}

/// The stop key, as the person sees it on a Mac (⌃⌥⇧S).
pub fn stop_key_label(combo: &[Key]) -> String {
    combo
        .iter()
        .map(|k| match k {
            Key::Modifier(Modifier::Ctrl) => "⌃".to_string(),
            Key::Modifier(Modifier::Alt) => "⌥".to_string(),
            Key::Modifier(Modifier::Shift) => "⇧".to_string(),
            Key::Modifier(Modifier::Super) => "⌘".to_string(),
            Key::Char(c) => c.to_ascii_uppercase().to_string(),
            Key::Named(n) => format!("{n:?}"),
        })
        .collect()
}

/// An `NSDictionary` of a `CFDictionary` (they are the same object).
fn ns_dictionary(d: &objc2_core_foundation::CFDictionary) -> &NSDictionary<NSString, AnyObject> {
    unsafe { &*(d as *const objc2_core_foundation::CFDictionary).cast::<NSDictionary<NSString, AnyObject>>() }
}

fn bool_of(d: &NSDictionary<NSString, AnyObject>, key: &NSString) -> Option<bool> {
    let v = d.objectForKey(key)?;
    v.downcast_ref::<NSNumber>().map(|n| n.boolValue())
}

/// Whether the screen is locked (`Some(true)`), shown to someone else or not logged in (`None`).
fn session_locked() -> Option<bool> {
    let d = objc2_core_graphics::CGSessionCopyCurrentDictionary()?;
    let d = ns_dictionary(&d);
    if bool_of(d, ns_string!("kCGSSessionOnConsoleKey")) == Some(false) {
        return None;
    }
    Some(bool_of(d, ns_string!("CGSSessionScreenIsLocked")).unwrap_or(false))
}

/// The owners of the windows on the screen, from the front.
fn window_owners() -> Vec<String> {
    let Some(list) = objc2_core_graphics::CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        0,
    ) else {
        return Vec::new();
    };
    let list = unsafe { &*(&*list as *const objc2_core_foundation::CFArray).cast::<NSArray<AnyObject>>() };
    list.iter()
        .filter_map(|w| {
            let d = w.downcast_ref::<NSDictionary>()?;
            let d = unsafe { &*(d as *const NSDictionary).cast::<NSDictionary<NSString, AnyObject>>() };
            let o = d.objectForKey(ns_string!("kCGWindowOwnerName"))?;
            o.downcast_ref::<NSString>().map(|s| s.to_string())
        })
        .collect()
}

/// Waits for what a completion handler sends.
fn wait<T>(rx: mpsc::Receiver<T>, what: &str) -> Result<T> {
    rx.recv_timeout(CAPTURE_WAIT).map_err(|_| {
        // A question of macOS's holds ScreenCaptureKit back.
        match prompts::asking_owner(window_owners().iter().map(String::as_str)) {
            Some(o) => Failure::NeedsHuman(prompts::asking(o)),
            None => failed(format!("{what} did not come in {} s", CAPTURE_WAIT.as_secs())),
        }
    })
}

/// A failure of ScreenCaptureKit's: the person's to answer when it is about permission.
fn sck_failure(e: &NSError, what: &str) -> Failure {
    let code = e.code();
    if code == SCStreamErrorCode::UserDeclined.0 {
        return Failure::NeedsHuman(prompts::NO_SCREEN_RECORDING.into());
    }
    failed(format!("{what}: {} ({code})", e.localizedDescription()))
}

fn rgb_of(image: &CGImage) -> std::result::Result<Frame, String> {
    let (w, h) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    if CGImage::bits_per_pixel(Some(image)) != 32 || CGImage::bits_per_component(Some(image)) != 8 {
        return Err(format!(
            "an image of {} bits a pixel, {} a component",
            CGImage::bits_per_pixel(Some(image)),
            CGImage::bits_per_component(Some(image))
        ));
    }
    let info = CGImage::bitmap_info(Some(image)).0;
    let layout = Layout {
        alpha_info: info & 0x1f,
        byte_order: info & 0x7000,
    };
    let provider = CGImage::data_provider(Some(image)).ok_or("the image has no data")?;
    let data: CFRetained<CFData> = CGDataProvider::data(Some(&provider)).ok_or("the image's data cannot be read")?;
    let bytes = unsafe { data.as_bytes_unchecked() };
    let rgb = pixels::to_rgb(bytes, w, h, CGImage::bytes_per_row(Some(image)), layout)?;
    Ok(Frame::new(w as u32, h as u32, rgb))
}

impl Macos {
    /// Starts the part: asks macOS for its permissions when it lacks them (macOS asks the person), starts the event
    /// tap, and puts the mark in the menu bar.
    pub fn open(options: Options, events: Events) -> std::result::Result<Macos, String> {
        let mtm = MainThreadMarker::new().ok_or("gasho-senju's macOS part is made on the main thread")?;
        let mut stop_code = None;
        let mut stop_flags = CGEventFlags::empty();
        for k in &options.stop_key {
            match k {
                Key::Modifier(m) => stop_flags |= flag_of(*m),
                other => stop_code = keycode::of_key(other).map(|(c, _)| c),
            }
        }
        let stop_code = stop_code.ok_or("the keyboard has no key for the stop key: choose another one (--stop-key)")?;
        let source =
            CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok_or("macOS made no source of events")?;
        CGEventSource::set_user_data(Some(&source), MAGIC);
        // macOS keeps the hardware's input back for a moment after an event is posted (0.25 s): the person's touch is
        // to come through at once.
        CGEventSource::set_local_events_suppression_interval(Some(&source), 0.0);

        // The person is asked once at the start (the person started gasho-senju): macOS shows its own questions.
        if !objc2_core_graphics::CGPreflightScreenCaptureAccess() {
            objc2_core_graphics::CGRequestScreenCaptureAccess();
        }
        if !objc2_core_graphics::CGPreflightPostEventAccess() {
            objc2_core_graphics::CGRequestPostEventAccess();
        }

        let app = NSApplication::sharedApplication(mtm);
        let mark = options
            .mark
            .then(|| Self::make_mark(mtm, &app, &stop_key_label(&options.stop_key)));
        let s = Arc::new(Shared {
            options,
            events,
            source: AnyThread(source),
            held: Mutex::new(CGEventFlags::empty()),
            pointer: Mutex::default(),
            own_until: AtomicU64::new(0),
            epoch: Instant::now(),
            stop_code,
            stop_flags,
            swallow_up: AtomicBool::new(false),
            tap: Mutex::new(None),
            captors: Mutex::default(),
            mark,
        });
        // The screens changing (called on the main thread's run loop): the Shared lives as long as the program.
        let raw = Arc::into_raw(s.clone()) as *mut c_void;
        unsafe { objc2_core_graphics::CGDisplayRegisterReconfigurationCallback(Some(on_screens), raw) };
        let tapper = s.clone();
        std::thread::Builder::new()
            .name("macos-events".into())
            .spawn(move || tapper.tap_loop())
            .map_err(|e| e.to_string())?;
        Ok(Macos { s })
    }

    fn make_mark(mtm: MainThreadMarker, app: &NSApplication, stop: &str) -> Mark {
        let bar = NSStatusBar::systemStatusBar();
        // NSVariableStatusItemLength
        let item = bar.statusItemWithLength(-1.0);
        if let Some(b) = item.button(mtm) {
            b.setTitle(ns_string!("⚪"));
            b.setToolTip(Some(&NSString::from_str("gasho-senju")));
        }
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let line = |title: &str| {
            let i = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc(),
                    &NSString::from_str(title),
                    None,
                    ns_string!(""),
                )
            };
            i.setEnabled(false);
            menu.addItem(&i);
            i
        };
        let state = line("gasho-senju：Gasho サーバーにつながっていません");
        line(&format!("止めるキー {stop}：止める・人が押すと戻る"));
        line("人がマウスかキーボードに触れても止まります");
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let quit = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str("gasho-senju を終わる"),
                Some(sel!(terminate:)),
                ns_string!("q"),
            )
        };
        unsafe { quit.setTarget(Some(app)) };
        menu.addItem(&quit);
        item.setMenu(Some(&menu));
        Mark {
            item: MainThreadBound::new(item, mtm),
            state: MainThreadBound::new(state, mtm),
        }
    }
}

unsafe extern "C-unwind" fn on_screens(_: CGDirectDisplayID, flags: CGDisplayChangeSummaryFlags, info: *mut c_void) {
    // Once before a change (BeginConfiguration) and once for each screen after it.
    if flags.contains(CGDisplayChangeSummaryFlags::BeginConfigurationFlag) {
        return;
    }
    let s = unsafe { &*(info as *const Shared) };
    s.captors.lock().unwrap().clear();
    (s.events)(Event::ScreensChanged);
}

unsafe extern "C-unwind" fn on_tap(
    _: CGEventTapProxy,
    ty: CGEventType,
    event: NonNull<CGEvent>,
    info: *mut c_void,
) -> *mut CGEvent {
    let s = unsafe { &*(info as *const Shared) };
    if ty == CGEventType::TapDisabledByTimeout || ty == CGEventType::TapDisabledByUserInput {
        if let Some(t) = &*s.tap.lock().unwrap() {
            CGEvent::tap_enable(&t.0, true);
        }
        return event.as_ptr();
    }
    if s.on_input(ty, unsafe { event.as_ref() }) {
        event.as_ptr()
    } else {
        std::ptr::null_mut()
    }
}

fn mask_of(types: &[CGEventType]) -> u64 {
    types.iter().fold(0, |m, t| m | (1u64 << t.0))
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

    /// Makes the event tap (once macOS lets it: accessibility) and reads the input on this thread's run loop.
    fn tap_loop(self: Arc<Self>) {
        let mask = mask_of(&[
            CGEventType::MouseMoved,
            CGEventType::LeftMouseDown,
            CGEventType::RightMouseDown,
            CGEventType::OtherMouseDown,
            CGEventType::LeftMouseDragged,
            CGEventType::RightMouseDragged,
            CGEventType::OtherMouseDragged,
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
            CGEventType::ScrollWheel,
        ]);
        let info = Arc::as_ptr(&self) as *mut c_void;
        loop {
            // Not listening only: it takes the stop key away from the apps.
            let port = unsafe {
                CGEvent::tap_create(
                    CGEventTapLocation::SessionEventTap,
                    CGEventTapPlacement::HeadInsertEventTap,
                    CGEventTapOptions::Default,
                    mask,
                    Some(on_tap),
                    info,
                )
            };
            let Some(port) = port else {
                // Until the person allows it, the person's touch could not stop gasho-senju: it waits for them.
                (self.events)(Event::NeedsHuman(Some(prompts::NO_ACCESSIBILITY.into())));
                sleep(Duration::from_secs(1));
                continue;
            };
            let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else {
                sleep(Duration::from_secs(1));
                continue;
            };
            let Some(rl) = CFRunLoop::current() else { return };
            rl.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
            CGEvent::tap_enable(&port, true);
            *self.tap.lock().unwrap() = Some(AnyThread(port));
            (self.events)(Event::NeedsHuman(None));
            CFRunLoop::run();
            return;
        }
    }

    /// An event of the input: whether it goes on to the apps.
    fn on_input(&self, ty: CGEventType, e: &CGEvent) -> bool {
        let field = |f| CGEvent::integer_value_field(Some(e), f);
        let own = field(CGEventField::EventSourceUserData) == MAGIC
            || (self.is_own()
                && field(CGEventField::EventSourceStateID) != i64::from(CGEventSourceStateID::HIDSystemState.0));
        if own {
            return true;
        }
        if (ty == CGEventType::KeyDown || ty == CGEventType::KeyUp)
            && field(CGEventField::KeyboardEventKeycode) == i64::from(self.stop_code)
        {
            if ty == CGEventType::KeyDown && modifiers_of(CGEvent::flags(Some(e))) == self.stop_flags {
                self.swallow_up.store(true, Ordering::SeqCst);
                if field(CGEventField::KeyboardEventAutorepeat) == 0 {
                    (self.events)(Event::StopKey { person: true });
                }
                return false;
            }
            if ty == CGEventType::KeyUp && self.swallow_up.swap(false, Ordering::SeqCst) {
                return false;
            }
        }
        // What the person lets go of was a touch when it went down. The stop key's own keys are let go after it started
        // gasho-senju again.
        let let_go = ty == CGEventType::KeyUp
            || (ty == CGEventType::FlagsChanged
                && !keycode::modifier_went_down(
                    field(CGEventField::KeyboardEventKeycode) as KeyCode,
                    CGEvent::flags(Some(e)).0,
                ));
        if !let_go {
            (self.events)(Event::Touched);
        }
        true
    }

    fn post(&self, e: &CGEvent) {
        CGEvent::set_integer_value_field(Some(e), CGEventField::EventSourceUserData, MAGIC);
        self.own();
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(e));
    }

    fn held(&self) -> CGEventFlags {
        *self.held.lock().unwrap()
    }

    /// Where the pointer is: where gasho-senju put it, or where the person left it.
    fn pointer_at(&self) -> (f64, f64) {
        if let Some((x, y)) = self.pointer.lock().unwrap().at {
            return (f64::from(x), f64::from(y));
        }
        let p = CGEvent::new(None).map(|e| CGEvent::location(Some(&e)));
        p.map(|p| (p.x, p.y)).unwrap_or_default()
    }

    fn mouse(&self, ty: CGEventType, at: (f64, f64), button: CGMouseButton, clicks: Option<i64>) -> Result<()> {
        let e = CGEvent::new_mouse_event(
            Some(&self.source.0),
            ty,
            objc2_core_foundation::CGPoint::new(at.0, at.1),
            button,
        )
        .ok_or_else(|| failed("no mouse event was made"))?;
        CGEvent::set_flags(Some(&e), self.held());
        if let Some(n) = clicks {
            CGEvent::set_integer_value_field(Some(&e), CGEventField::MouseEventClickState, n);
        }
        self.post(&e);
        Ok(())
    }

    fn keyboard(&self, code: KeyCode, down: bool, flags: CGEventFlags, modifier: bool) -> Result<CFRetained<CGEvent>> {
        let e = CGEvent::new_keyboard_event(Some(&self.source.0), code, down)
            .ok_or_else(|| failed("no key event was made"))?;
        if modifier {
            // A modifier's key changes the flags: apps read it as such, not as a key going down.
            CGEvent::set_type(Some(&e), CGEventType::FlagsChanged);
        }
        CGEvent::set_flags(Some(&e), flags);
        Ok(e)
    }

    fn key_code(&self, code: KeyCode, down: bool) -> Result<()> {
        let flags = CGEventFlags(keycode::flags_of(code, self.held().0));
        let e = self.keyboard(code, down, flags, false)?;
        self.post(&e);
        Ok(())
    }

    fn captor(
        &self,
        id: CGDirectDisplayID,
        d: &Display,
    ) -> Result<(Retained<SCContentFilter>, Retained<SCStreamConfiguration>)> {
        if let Some(c) = self.captors.lock().unwrap().get(&id) {
            return Ok((c.0.filter.clone(), c.0.config.clone()));
        }
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
            let out = match (unsafe { content.as_ref() }, unsafe { error.as_ref() }) {
                (Some(c), _) => {
                    let displays = unsafe { c.displays() };
                    Ok(displays.iter().find(|s| unsafe { s.displayID() } == id).map(AnyThread))
                }
                (None, Some(e)) => Err(sck_failure(e, "the list of screens")),
                (None, None) => Err(failed("no list of screens came")),
            };
            let _ = tx.send(out);
        });
        unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&block) };
        let display: Retained<SCDisplay> = wait(rx, "the list of screens")??
            .ok_or_else(|| failed(format!("ScreenCaptureKit has no screen {id}")))?
            .0;
        let filter = unsafe {
            SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &display, &NSArray::new())
        };
        let config = unsafe { SCStreamConfiguration::new() };
        let scale = d.scale.unwrap_or(1.0);
        unsafe {
            config.setWidth((f64::from(d.width) * scale).round() as usize);
            config.setHeight((f64::from(d.height) * scale).round() as usize);
            config.setShowsCursor(false);
            config.setPixelFormat(BGRA);
            config.setColorSpaceName(objc2_core_graphics::kCGColorSpaceSRGB);
        }
        self.captors.lock().unwrap().insert(
            id,
            AnyThread(Captor {
                filter: filter.clone(),
                config: config.clone(),
            }),
        );
        Ok((filter, config))
    }
}

fn button_parts(b: Button) -> (CGMouseButton, CGEventType, CGEventType, CGEventType, u8) {
    match b {
        Button::Left => (
            CGMouseButton::Left,
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGEventType::LeftMouseDragged,
            0,
        ),
        Button::Right => (
            CGMouseButton::Right,
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGEventType::RightMouseDragged,
            1,
        ),
        Button::Middle => (
            CGMouseButton::Center,
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGEventType::OtherMouseDragged,
            2,
        ),
    }
}

impl Platform for Macos {
    fn platform(&self) -> SenjuPlatform {
        SenjuPlatform::Macos
    }

    fn displays(&self) -> Result<Vec<Display>> {
        let mut ids = [0 as CGDirectDisplayID; 32];
        let mut n = 0u32;
        let err = unsafe { objc2_core_graphics::CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n) };
        if err.0 != 0 {
            return Err(failed(format!("the screens cannot be listed ({})", err.0)));
        }
        let main = objc2_core_graphics::CGMainDisplayID();
        let mut out: Vec<Display> = ids[..n as usize]
            .iter()
            .map(|&id| {
                let b = objc2_core_graphics::CGDisplayBounds(id);
                let mode = objc2_core_graphics::CGDisplayCopyDisplayMode(id);
                let points = CGDisplayMode::width(mode.as_deref()) as f64;
                let pixels = CGDisplayMode::pixel_width(mode.as_deref()) as f64;
                Display {
                    // Stays while the screen is connected.
                    id: id.to_string(),
                    name: None,
                    primary: id == main,
                    x: b.origin.x.round() as i32,
                    y: b.origin.y.round() as i32,
                    width: b.size.width.round() as u32,
                    height: b.size.height.round() as u32,
                    scale: (points > 0.0 && pixels > 0.0).then(|| pixels / points),
                }
            })
            .collect();
        if !out.is_empty() && !out.iter().any(|d| d.primary) {
            out[0].primary = true;
        }
        Ok(out)
    }

    fn capture(&self, d: &Display) -> Result<Frame> {
        let id: CGDirectDisplayID = d.id.parse().map_err(|_| failed(format!("no screen {}", d.id)))?;
        let (filter, config) = self.s.captor(id, d)?;
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
            let out = match (unsafe { image.as_ref() }, unsafe { error.as_ref() }) {
                (Some(i), _) => rgb_of(i).map_err(failed),
                (None, Some(e)) => Err(sck_failure(e, "the screenshot")),
                (None, None) => Err(failed("no screenshot came")),
            };
            let _ = tx.send(out);
        });
        unsafe {
            SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(&filter, &config, Some(&block))
        };
        let out = wait(rx, "the screenshot")?;
        if out.is_err() {
            // The screen may have changed meanwhile.
            self.s.captors.lock().unwrap().remove(&id);
        }
        out
    }

    fn move_to(&self, x: i32, y: i32) -> Result<()> {
        let held = {
            let mut p = self.s.pointer.lock().unwrap();
            p.at = Some((x, y));
            p.held
        };
        let (button, ty) = match held {
            Some(b) => {
                let (button, _, _, dragged, _) = button_parts(b);
                (button, dragged)
            }
            None => (CGMouseButton::Left, CGEventType::MouseMoved),
        };
        self.s.mouse(ty, (f64::from(x), f64::from(y)), button, None)
    }

    fn button(&self, b: Button, down: bool) -> Result<()> {
        let at = self.s.pointer_at();
        let (button, press, release, _, number) = button_parts(b);
        let clicks = {
            let mut p = self.s.pointer.lock().unwrap();
            if down {
                p.held = Some(b);
                p.clicks.press(number, (at.0 as i32, at.1 as i32), Instant::now())
            } else {
                p.held = None;
                p.clicks.count()
            }
        };
        self.s
            .mouse(if down { press } else { release }, at, button, Some(clicks))
    }

    fn wheel(&self, dx: i32, dy: i32) -> Result<()> {
        let at = self.s.pointer_at();
        // One notch at a time; macOS's wheel turns up and left by positive values.
        let steps = dx.unsigned_abs().max(dy.unsigned_abs());
        for i in 0..steps {
            let notch = |n: i32| if (i as i32) < n.abs() { -n.signum() } else { 0 };
            let e = CGEvent::new_scroll_wheel_event2(
                Some(&self.s.source.0),
                CGScrollEventUnit::Line,
                2,
                notch(dy),
                notch(dx),
                0,
            )
            .ok_or_else(|| failed("no wheel event was made"))?;
            CGEvent::set_location(Some(&e), objc2_core_foundation::CGPoint::new(at.0, at.1));
            CGEvent::set_flags(Some(&e), self.s.held());
            self.s.post(&e);
            sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    fn key(&self, k: &Key, down: bool) -> Result<()> {
        let s = &self.s;
        let Some((code, shift)) = keycode::of_key(k) else {
            return Err(Failure::Unsupported(format!("Mac のキーボードに {k:?} がありません。")));
        };
        if let Key::Modifier(m) = k {
            let flags = {
                let mut held = s.held.lock().unwrap();
                held.set(flag_of(*m), down);
                *held
            };
            let e = s.keyboard(code, down, flags, true)?;
            s.post(&e);
            return Ok(());
        }
        let needs_shift = shift && !s.held().contains(CGEventFlags::MaskShift);
        if needs_shift && down {
            self.key(&Key::Modifier(Modifier::Shift), true)?;
        }
        let out = s.key_code(code, down);
        if needs_shift && !down {
            self.key(&Key::Modifier(Modifier::Shift), false)?;
        }
        out
    }

    fn type_text(&self, text: &str, stopped: &dyn Fn() -> bool) -> Result<()> {
        let s = &self.s;
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            if stopped() {
                return Err(Failure::Stopped);
            }
            if let Some(code) = keycode::typed_as_key(c) {
                s.key_code(code, true)?;
                s.key_code(code, false)?;
            } else {
                // The character itself, whatever the keyboard and its layout (Japanese too).
                let units = keycode::utf16_of(c);
                for down in [true, false] {
                    let e = s.keyboard(0, down, CGEventFlags::empty(), false)?;
                    unsafe { CGEvent::keyboard_set_unicode_string(Some(&e), units.len() as _, units.as_ptr()) };
                    s.post(&e);
                }
            }
            sleep(s.options.key_interval);
        }
        Ok(())
    }

    fn typing_time(&self, text: &str) -> Duration {
        (self.s.options.key_interval + Duration::from_millis(3)) * text.chars().count() as u32
    }

    fn needs_human(&self) -> Option<String> {
        match session_locked() {
            None => return Some(prompts::NO_SESSION.into()),
            Some(true) => return Some(prompts::LOCKED.into()),
            Some(false) => {}
        }
        if !objc2_core_graphics::CGPreflightScreenCaptureAccess() {
            return Some(prompts::NO_SCREEN_RECORDING.into());
        }
        if !objc2_core_graphics::CGPreflightPostEventAccess() || self.s.tap.lock().unwrap().is_none() {
            return Some(prompts::NO_ACCESSIBILITY.into());
        }
        prompts::asking_owner(window_owners().iter().map(String::as_str)).map(prompts::asking)
    }

    fn stop_key(&self) -> Option<Combo> {
        Some(self.s.options.stop_key.clone())
    }

    fn show(&self, shown: Shown) {
        if self.s.mark.is_none() {
            return;
        }
        let s = self.s.clone();
        DispatchQueue::main().exec_async(move || {
            let (Some(mark), Some(mtm)) = (&s.mark, MainThreadMarker::new()) else {
                return;
            };
            let (dot, what) = match shown {
                Shown::Ready => ("🟢", "命令を待っています"),
                Shown::Working => ("🔵", "命令をこなしています"),
                Shown::Stopped => ("🔴", "止まっています（止めるキーで戻す）"),
                Shown::NeedsHuman => ("🟠", "人の操作を待っています"),
                Shown::Offline => ("⚪", "Gasho サーバーにつながっていません"),
            };
            let item = mark.item.get(mtm);
            if let Some(b) = item.button(mtm) {
                b.setTitle(&NSString::from_str(dot));
                b.setToolTip(Some(&NSString::from_str(&format!("gasho-senju：{what}"))));
            }
            mark.state
                .get(mtm)
                .setTitle(&NSString::from_str(&format!("gasho-senju：{what}")));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keys_own_flags_are_those_macos_gives_it() {
        // A source with a state of its own: no key held on this Mac counts. The event is made, not posted.
        let source = CGEventSource::new(CGEventSourceStateID::Private).unwrap();
        let named = "Left Right Up Down Home End PageUp PageDown Delete Insert Return Tab Space Escape BackSpace";
        let keys = named
            .split(' ')
            .map(str::to_string)
            .chain((1..=19).map(|n| format!("F{n}")))
            .map(|k| keys::parse_key(&k).unwrap())
            .chain(('!'..='~').map(Key::Char));
        for key in keys {
            let (code, _) = keycode::of_key(&key).unwrap();
            let e = CGEvent::new_keyboard_event(Some(&source), code, true).unwrap();
            let own = CGEvent::flags(Some(&e)) & (CGEventFlags::MaskSecondaryFn | CGEventFlags::MaskNumericPad);
            assert_eq!(keycode::flags_of(code, 0), own.0, "{key:?}");
        }
    }
}
