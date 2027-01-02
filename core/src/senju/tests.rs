// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::sync::Mutex;

use base64::Engine;
use gasho_protocol::SenjuPlatform;
use serde_json::{Value, json};

use super::*;
use crate::keys::{Named, parse_combo};

#[derive(Clone, Debug, PartialEq)]
enum Input {
    Move(i32, i32),
    Button(Button, bool),
    Wheel(i32, i32),
    Key(Key, bool),
    Type(String),
}

/// A desktop of two screens: "0" (1440×900, the main one) and "1" (3840×2160, right of it).
#[derive(Default)]
struct Desk {
    frames: Mutex<HashMap<String, Frame>>,
    inputs: Mutex<Vec<Input>>,
    needs_human: Mutex<Option<String>>,
    events: Mutex<Option<Events>>,
    shown: Mutex<Vec<Shown>>,
    /// Calls of type_text wait this long a character.
    per_char: Mutex<Duration>,
    /// The screen changes with each capture.
    moving: std::sync::atomic::AtomicU8,
    /// Once input has been sent, captures fail with this.
    blind: Mutex<Option<String>>,
    /// The screens, when they are not `displays()`.
    screens: Mutex<Option<Vec<Display>>>,
    /// The person touches the mouse during the next capture.
    touch_at_capture: Mutex<bool>,
    /// The person touches the mouse once the wheel has been turned this many notches.
    touch_at_notch: Mutex<Option<u32>>,
}

struct Fake(Arc<Desk>);

fn displays() -> Vec<Display> {
    vec![
        Display {
            id: "0".into(),
            name: Some("Virtual-1".into()),
            primary: true,
            x: 0,
            y: 0,
            width: 1440,
            height: 900,
            scale: None,
        },
        Display {
            id: "1".into(),
            name: None,
            primary: false,
            x: 1440,
            y: 0,
            width: 3840,
            height: 2160,
            scale: Some(2.0),
        },
    ]
}

impl Platform for Fake {
    fn platform(&self) -> SenjuPlatform {
        SenjuPlatform::X11
    }
    fn displays(&self) -> crate::platform::Result<Vec<Display>> {
        Ok(self.0.screens.lock().unwrap().clone().unwrap_or_else(displays))
    }
    fn capture(&self, d: &Display) -> crate::platform::Result<Frame> {
        let touched = std::mem::take(&mut *self.0.touch_at_capture.lock().unwrap());
        if touched {
            emit(&self.0, Event::Touched);
        }
        if let Some(why) = self.0.blind.lock().unwrap().clone()
            && !self.0.inputs.lock().unwrap().is_empty()
        {
            return Err(Failure::Failed(why));
        }
        let mut f = self.0.frames.lock().unwrap()[&d.id].clone();
        let n = self.0.moving.load(std::sync::atomic::Ordering::SeqCst);
        if n > 0 {
            let v = self.0.moving.fetch_add(1, std::sync::atomic::Ordering::SeqCst).max(1);
            for y in 0..100 {
                for x in 0..100 {
                    f.set(x, y, [v, v, v]);
                }
            }
        }
        Ok(f)
    }
    fn move_to(&self, x: i32, y: i32) -> crate::platform::Result<()> {
        self.0.inputs.lock().unwrap().push(Input::Move(x, y));
        Ok(())
    }
    fn button(&self, b: Button, down: bool) -> crate::platform::Result<()> {
        self.0.inputs.lock().unwrap().push(Input::Button(b, down));
        Ok(())
    }
    fn wheel(&self, dx: i32, dy: i32) -> crate::platform::Result<()> {
        self.0.inputs.lock().unwrap().push(Input::Wheel(dx, dy));
        let turned: u32 = turns(&self.0).iter().map(|(x, y)| x.abs().max(y.abs()) as u32).sum();
        let touch_at = *self.0.touch_at_notch.lock().unwrap();
        if touch_at.is_some_and(|n| turned >= n) {
            emit(&self.0, Event::Touched);
        }
        Ok(())
    }
    fn key(&self, k: &Key, down: bool) -> crate::platform::Result<()> {
        self.0.inputs.lock().unwrap().push(Input::Key(*k, down));
        Ok(())
    }
    fn type_text(&self, text: &str, stopped: &dyn Fn() -> bool) -> crate::platform::Result<()> {
        let per = *self.0.per_char.lock().unwrap();
        let mut typed = String::new();
        for c in text.chars() {
            if stopped() {
                self.0.inputs.lock().unwrap().push(Input::Type(typed));
                return Err(Failure::Stopped);
            }
            typed.push(c);
            sleep(per);
        }
        self.0.inputs.lock().unwrap().push(Input::Type(typed));
        Ok(())
    }
    fn typing_time(&self, text: &str) -> Duration {
        Duration::from_millis(100) * text.chars().count() as u32
    }
    fn needs_human(&self) -> Option<String> {
        self.0.needs_human.lock().unwrap().clone()
    }
    fn stop_key(&self) -> Option<keys::Combo> {
        Some(parse_combo("ctrl+alt+shift+s").unwrap())
    }
    fn show(&self, shown: Shown) {
        self.0.shown.lock().unwrap().push(shown);
    }
}

fn options() -> Options {
    Options {
        settle_first: Duration::from_millis(5),
        settle_step: Duration::from_millis(5),
        settle_max: Duration::from_millis(100),
        ..Options::default()
    }
}

fn start_with(options: Options) -> (Arc<Senju>, Arc<Desk>, tempfile::TempDir) {
    let desk = Arc::new(Desk::default());
    {
        let mut f = desk.frames.lock().unwrap();
        let mut main = Frame::filled(1440, 900, [255, 255, 255]);
        for y in 100..180 {
            for x in 100..180 {
                main.set(x, y, [220, 0, 0]);
            }
        }
        f.insert("0".into(), main);
        f.insert("1".into(), Frame::filled(3840, 2160, [0, 0, 80]));
    }
    let dir = tempfile::tempdir().unwrap();
    let d = desk.clone();
    let senju = Senju::start(
        move |events| {
            *d.events.lock().unwrap() = Some(events);
            Ok(Fake(d))
        },
        options,
        Record::at(dir.path().join("senju.jsonl")),
    )
    .unwrap();
    senju.set_connected(true);
    (senju, desk, dir)
}

fn start() -> (Arc<Senju>, Arc<Desk>, tempfile::TempDir) {
    start_with(options())
}

fn session() -> ScreenSession {
    ScreenSession {
        machine: "m1".into(),
        session_id: "s1".into(),
        name: None,
    }
}

fn run(s: &Senju, command: Value) -> ScreenResult {
    run_after(s, command, Duration::ZERO)
}

/// Runs `command` as one that waited `waited` for the commands before it.
fn run_after(s: &Senju, command: Value, waited: Duration) -> ScreenResult {
    run_of(s, &session(), command, waited)
}

/// Runs `command` as one of the session `id` of the same machine.
fn run_as(s: &Senju, id: &str, command: Value) -> ScreenResult {
    let session = ScreenSession {
        session_id: id.into(),
        ..session()
    };
    run_of(s, &session, command, Duration::ZERO)
}

fn run_of(s: &Senju, session: &ScreenSession, command: Value, waited: Duration) -> ScreenResult {
    let c: ScreenCommand = serde_json::from_value(command).unwrap();
    let answer = s.run_waited("r", session, &c, waited);
    s.saw(answer.view);
    answer.result
}

fn picture(r: &ScreenResult) -> Frame {
    let image = r.image.as_ref().expect("an image");
    assert_eq!(image.mime, "image/png");
    let bytes = base64::engine::general_purpose::STANDARD.decode(&image.data).unwrap();
    let f = Frame::from_png(&bytes).unwrap();
    assert_eq!((i64::from(f.width), i64::from(f.height)), (*image.width, *image.height));
    f
}

fn kind(r: &ScreenResult) -> Option<ScreenRefusalKind> {
    r.refused.as_ref().map(|x| x.kind)
}

/// What was sent since last asked. The wheel's turns that followed each other are added up: `turns` has each.
fn inputs(d: &Desk) -> Vec<Input> {
    let sent = std::mem::take(&mut *d.inputs.lock().unwrap());
    let mut all: Vec<Input> = Vec::new();
    for i in sent {
        if let Input::Wheel(dx, dy) = i
            && let Some(Input::Wheel(x, y)) = all.last_mut()
        {
            *x += dx;
            *y += dy;
        } else {
            all.push(i);
        }
    }
    all
}

/// Each turn of the wheel as it was sent, since `inputs` was last asked.
fn turns(d: &Desk) -> Vec<(i32, i32)> {
    let sent = d.inputs.lock().unwrap();
    sent.iter()
        .filter_map(|i| match i {
            Input::Wheel(dx, dy) => Some((*dx, *dy)),
            _ => None,
        })
        .collect()
}

/// The screen `id` becomes all of one colour.
fn paint(d: &Desk, id: &str, rgb: [u8; 3]) {
    let mut frames = d.frames.lock().unwrap();
    let f = frames.get_mut(id).unwrap();
    *f = Frame::filled(f.width, f.height, rgb);
}

/// Asserts that a click at (140, 140), where the screen is `rgb` now, was not made and was answered with the screen.
fn assert_not_clicked(d: &Desk, r: &ScreenResult, rgb: [u8; 3]) {
    assert_eq!(kind(r), Some(ScreenRefusalKind::Failed), "{r:?}");
    assert_eq!(picture(r).pixel(140, 140), rgb);
    assert_eq!(inputs(d), vec![]);
}

fn emit(d: &Desk, e: Event) {
    let events = d.events.lock().unwrap().clone().unwrap();
    events(e);
}

#[test]
fn a_screenshot_is_the_screen_as_it_is_and_says_its_size() {
    let (s, _, _dir) = start();
    let r = run(&s, json!({ "type": "screenshot" }));
    assert_eq!(r.refused, None);
    let f = picture(&r);
    assert_eq!((f.width, f.height), (1440, 900));
    assert_eq!(f.pixel(140, 140), [220, 0, 0]);
    assert_eq!(f.pixel(10, 10), [255, 255, 255]);
    assert_eq!(r.image.as_ref().unwrap().screen.as_deref(), Some("0"));
    assert!(r.text.as_ref().unwrap().contains("1440×900"), "{:?}", r.text);
}

#[test]
fn a_large_screen_is_sent_smaller_and_its_coordinates_are_turned_into_the_systems() {
    let (s, d, _dir) = start();
    let SenjuToHub::Status { screens, stopped, .. } = s.status() else {
        panic!()
    };
    assert!(!stopped);
    assert_eq!(screens[0].primary, Some(true));
    assert_eq!((*screens[1].width, *screens[1].height), (1568, 882));
    assert_eq!(screens[1].scale, Some(2.0));

    let r = run(&s, json!({ "type": "screenshot", "screen": "1" }));
    let f = picture(&r);
    assert_eq!((f.width, f.height), (1568, 882));

    let r = run(
        &s,
        json!({ "type": "click", "screen": "1", "x": 784, "y": 441, "screenshot": false }),
    );
    assert_eq!(r.refused, None, "{r:?}");
    assert_eq!(r.image, None);
    // 784.5 × 3840 / 1568 = 1921.2, from x = 1440 of the system; 441.5 × 2160 / 882 = 1081.2.
    assert_eq!(
        inputs(&d),
        vec![
            Input::Move(1440 + 1921, 1081),
            Input::Button(Button::Left, true),
            Input::Button(Button::Left, false)
        ]
    );
    // On a screen of the same size, a pixel is the system's.
    run(&s, json!({ "type": "move", "x": 1439, "y": 0, "screenshot": false }));
    assert_eq!(inputs(&d), vec![Input::Move(1439, 0)]);
    // Outside the screenshot: nothing is done.
    let r = run(&s, json!({ "type": "click", "screen": "1", "x": 1568, "y": 0 }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed));
    assert_eq!(inputs(&d), vec![]);
    let r = run(&s, json!({ "type": "screenshot", "screen": "9" }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed));
}

#[test]
fn a_zoom_is_part_of_the_screen_larger_and_says_how_to_point_back() {
    let (s, _, _dir) = start();
    let r = run(
        &s,
        json!({ "type": "zoom", "x": 90, "y": 90, "width": 40, "height": 20 }),
    );
    assert_eq!(r.refused, None, "{r:?}");
    let f = picture(&r);
    assert_eq!((f.width, f.height), (1568, 784));
    // x = 90..100 of the screen is white, 100.. red: a quarter of the way along.
    assert_eq!(f.pixel(10, 10), [255, 255, 255]);
    assert_eq!(f.pixel(1000, 500), [220, 0, 0]);
    assert!(
        r.text.as_ref().unwrap().contains("(90 + px × 40 / 1568"),
        "{:?}",
        r.text
    );
    let r = run(
        &s,
        json!({ "type": "zoom", "x": 1400, "y": 0, "width": 41, "height": 10 }),
    );
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed));
}

#[test]
fn after_an_operation_it_answers_with_the_screen_as_it_settled() {
    let (s, d, _dir) = start();
    let r = run(&s, json!({ "type": "click", "x": 140, "y": 140 }));
    assert_eq!(r.refused, None, "{r:?}");
    assert!(r.text.as_ref().unwrap().contains("落ち着く"), "{:?}", r.text);
    picture(&r);
    // A screen that keeps changing is sent as it is once settle_max has gone.
    d.moving.store(1, std::sync::atomic::Ordering::SeqCst);
    let r = run(&s, json!({ "type": "move", "x": 1, "y": 1 }));
    assert!(r.text.as_ref().unwrap().contains("動き続けて"), "{:?}", r.text);
    picture(&r);
}

#[test]
fn the_stop_switch_refuses_every_command_until_the_person_starts_it_again() {
    let (s, d, _dir) = start();
    s.stop("試験");
    let SenjuToHub::Status { stopped, .. } = s.status() else {
        panic!()
    };
    assert!(stopped);
    for c in [
        json!({ "type": "screenshot" }),
        json!({ "type": "click", "x": 1, "y": 1 }),
        json!({ "type": "type_text", "text": "a" }),
        json!({ "type": "key", "keys": "Return" }),
    ] {
        let r = run(&s, c);
        assert_eq!(kind(&r), Some(ScreenRefusalKind::Stopped), "{r:?}");
        assert!(r.refused.unwrap().reason.contains("Ctrl+Alt+Shift+S"));
    }
    assert_eq!(inputs(&d), vec![]);
    assert_eq!(d.shown.lock().unwrap().last(), Some(&Shown::Stopped));

    // The stop key sent while gasho-senju sends input too does not start it again; the person's does, once the touch
    // of pressing it has passed.
    emit(&d, Event::StopKey { person: false });
    assert!(s.is_stopped());
    emit(&d, Event::StopKey { person: true });
    assert!(s.is_stopped());
    sleep(RESUME_AFTER);
    emit(&d, Event::StopKey { person: true });
    assert!(!s.is_stopped());
    assert_eq!(run(&s, json!({ "type": "screenshot" })).refused, None);
    assert_eq!(d.shown.lock().unwrap().last(), Some(&Shown::Ready));

    // The stop key stops it; so does the person's touch.
    emit(&d, Event::StopKey { person: false });
    assert!(s.is_stopped());
    sleep(RESUME_AFTER);
    emit(&d, Event::StopKey { person: true });
    emit(&d, Event::Touched);
    assert!(s.is_stopped());
}

#[test]
fn the_desktop_tells_that_the_person_stopped_it() {
    let (s, d, _dir) = start();
    // On Wayland: the person ended the desktop's sharing.
    emit(&d, Event::Stop("人が画面の共有を止めました".into()));
    assert!(s.is_stopped());
    let r = run(&s, json!({ "type": "screenshot" }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Stopped), "{r:?}");
    assert!(r.refused.unwrap().reason.contains("人が画面の共有を止めました"));
    assert_eq!(d.shown.lock().unwrap().last(), Some(&Shown::Stopped));
}

#[test]
fn what_the_desktop_says_for_the_record_is_recorded() {
    let (s, d, dir) = start();
    emit(
        &d,
        Event::Note("the stop key is Ctrl+Alt+Shift+G (the desktop's)".into()),
    );
    assert!(!s.is_stopped());
    let text = std::fs::read_to_string(dir.path().join("senju.jsonl")).unwrap();
    let line: serde_json::Value = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .find(|l: &serde_json::Value| l["event"] == "desktop")
        .expect("the note is recorded");
    assert_eq!(line["detail"], "the stop key is Ctrl+Alt+Shift+G (the desktop's)");
}

#[test]
fn the_persons_touch_stops_a_command_on_its_way() {
    let (s, d, _dir) = start();
    *d.per_char.lock().unwrap() = Duration::from_millis(10);
    let toucher = d.clone();
    let t = std::thread::spawn(move || {
        sleep(Duration::from_millis(50));
        emit(&toucher, Event::Touched);
    });
    let r = run(
        &s,
        json!({ "type": "type_text", "text": "あいうえおかきくけこさしすせそ" }),
    );
    t.join().unwrap();
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Stopped), "{r:?}");
    let Some(Input::Type(typed)) = inputs(&d).pop() else {
        panic!()
    };
    assert!(typed.chars().count() < 15, "{typed}");
    assert!(s.is_stopped());
}

#[test]
fn while_the_desktop_waits_for_the_person_commands_are_refused() {
    let (s, d, _dir) = start();
    *d.needs_human.lock().unwrap() = Some("画面がロックされています。".into());
    let r = run(&s, json!({ "type": "screenshot" }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::NeedsHuman));
    let SenjuToHub::Status { needs_human, .. } = s.status() else {
        panic!()
    };
    assert_eq!(needs_human.as_deref(), Some("画面がロックされています。"));
    *d.needs_human.lock().unwrap() = None;
    assert_eq!(run(&s, json!({ "type": "screenshot" })).refused, None);
    let SenjuToHub::Status { needs_human, .. } = s.status() else {
        panic!()
    };
    assert_eq!(needs_human, None);
    // As the desktop tells it, too.
    emit(&d, Event::NeedsHuman(Some("許可を待っています。".into())));
    assert_eq!(
        kind(&run(&s, json!({ "type": "screenshot" }))),
        Some(ScreenRefusalKind::NeedsHuman)
    );
    emit(&d, Event::NeedsHuman(None));
    assert_eq!(run(&s, json!({ "type": "screenshot" })).refused, None);
}

#[test]
fn what_a_command_was_refused_for_is_over_when_the_desktop_waits_no_more() {
    let (s, d, _dir) = start();
    let waits_for = || {
        let SenjuToHub::Status { needs_human, .. } = s.status() else {
            panic!()
        };
        needs_human
    };
    *d.needs_human.lock().unwrap() = Some("画面がロックされています。".into());
    emit(&d, Event::NeedsHuman(Some("画面がロックされています。".into())));
    let r = run(&s, json!({ "type": "screenshot" }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::NeedsHuman));
    assert!(waits_for().is_some());
    // The Gasho server sends no command while the status says so: the status changes without one.
    *d.needs_human.lock().unwrap() = None;
    emit(&d, Event::NeedsHuman(None));
    assert_eq!(waits_for(), None);
}

#[test]
fn a_click_where_the_screen_changed_since_the_last_screenshot_is_not_made() {
    let (s, d, _dir) = start();
    run(&s, json!({ "type": "screenshot" }));
    // The list moved: the red square is now somewhere else.
    d.frames
        .lock()
        .unwrap()
        .insert("0".into(), Frame::filled(1440, 900, [255, 255, 255]));
    let r = run(&s, json!({ "type": "click", "x": 140, "y": 140 }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed), "{r:?}");
    assert_eq!(picture(&r).pixel(140, 140), [255, 255, 255]);
    assert_eq!(inputs(&d), vec![]);
    // Having seen it, the click goes.
    let r = run(&s, json!({ "type": "click", "x": 140, "y": 140, "screenshot": false }));
    assert_eq!(r.refused, None);
    assert_eq!(inputs(&d).len(), 3);
    // A change elsewhere does not keep it from clicking.
    run(&s, json!({ "type": "screenshot" }));
    d.frames.lock().unwrap().get_mut("0").unwrap().set(1000, 800, [0, 0, 0]);
    let r = run(&s, json!({ "type": "click", "x": 140, "y": 140, "screenshot": false }));
    assert_eq!(r.refused, None);

    let (s, d, _dir) = start_with(Options {
        guard: false,
        ..options()
    });
    run(&s, json!({ "type": "screenshot" }));
    d.frames
        .lock()
        .unwrap()
        .insert("0".into(), Frame::filled(1440, 900, [255, 255, 255]));
    assert_eq!(
        run(&s, json!({ "type": "click", "x": 140, "y": 140, "screenshot": false })).refused,
        None
    );
}

#[test]
fn after_a_stop_a_click_or_a_drag_where_the_screen_changed_is_not_made() {
    let (s, d, _dir) = start();
    let red = d.frames.lock().unwrap()["0"].clone();
    let white = Frame::filled(1440, 900, [255, 255, 255]);
    for (command, then) in [
        (json!({ "type": "click", "x": 140, "y": 140 }), white),
        (
            json!({ "type": "drag", "x": 140, "y": 140, "toX": 400, "toY": 400 }),
            red,
        ),
    ] {
        run(&s, json!({ "type": "screenshot" }));
        s.stop("試験");
        // Meanwhile the person moved the window: what the agent saw at (140, 140) is not there.
        d.frames.lock().unwrap().insert("0".into(), then.clone());
        s.resume();
        let r = run(&s, command);
        assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed), "{r:?}");
        assert_eq!(picture(&r).pixel(140, 140), then.pixel(140, 140));
        assert_eq!(inputs(&d), vec![]);
    }
}

#[test]
fn after_a_stop_a_click_where_the_screen_did_not_change_goes_without_a_new_screenshot() {
    let (s, d, _dir) = start();
    run(&s, json!({ "type": "screenshot" }));
    s.stop("試験");
    s.resume();
    let r = run(&s, json!({ "type": "click", "x": 140, "y": 140, "screenshot": false }));
    assert_eq!(r.refused, None, "{r:?}");
    assert_eq!(
        inputs(&d),
        vec![
            Input::Move(140, 140),
            Input::Button(Button::Left, true),
            Input::Button(Button::Left, false)
        ]
    );
}

const WHITE: [u8; 3] = [255, 255, 255];
const RED: [u8; 3] = [220, 0, 0];

#[test]
fn what_changed_is_not_clicked_after_a_zoom_elsewhere() {
    let (s, d, _dir) = start();
    run(&s, json!({ "type": "screenshot" }));
    paint(&d, "0", WHITE);
    let r = run(
        &s,
        json!({ "type": "zoom", "x": 1000, "y": 600, "width": 200, "height": 100 }),
    );
    assert_eq!(r.refused, None, "{r:?}");
    let click = json!({ "type": "click", "x": 140, "y": 140 });
    assert_not_clicked(&d, &run(&s, click.clone()), WHITE);
    // Having seen it, the click goes.
    assert_eq!(run(&s, click).refused, None);
}

#[test]
fn what_a_zoom_showed_is_clicked_though_it_changed_since_the_screenshot() {
    // "1" is sent smaller than it is: the part is where the zoom's coordinates say, in the screenshot's pixels.
    for screen in ["0", "1"] {
        let (s, d, _dir) = start();
        run(&s, json!({ "type": "screenshot", "screen": screen }));
        paint(&d, screen, [0, 120, 0]);
        run(
            &s,
            json!({ "type": "zoom", "screen": screen, "x": 700, "y": 400, "width": 100, "height": 100 }),
        );
        let click = |x: i32, y: i32| json!({ "type": "click", "screen": screen, "x": x, "y": y, "screenshot": false });
        let r = run(&s, click(750, 450));
        assert_eq!(r.refused, None, "{r:?}");
        assert_eq!(inputs(&d).len(), 3);
        // Beside it nothing was shown.
        assert_not_clicked(&d, &run(&s, click(140, 140)), [0, 120, 0]);
    }
}

#[test]
fn what_changed_is_not_clicked_after_another_session_saw_it() {
    let (s, d, _dir) = start();
    let click = json!({ "type": "click", "x": 140, "y": 140, "screenshot": false });
    run_as(&s, "s1", json!({ "type": "screenshot" }));
    paint(&d, "0", WHITE);
    run_as(&s, "s2", json!({ "type": "screenshot" }));
    assert_not_clicked(&d, &run_as(&s, "s1", click.clone()), WHITE);
    // The one that saw it clicks.
    assert_eq!(run_as(&s, "s2", click).refused, None);
}

#[test]
fn what_changed_is_not_clicked_when_a_stop_kept_its_image_from_being_sent() {
    let (s, d, _dir) = start();
    run(&s, json!({ "type": "screenshot" }));
    paint(&d, "0", WHITE);
    *d.touch_at_capture.lock().unwrap() = true;
    let r = run(&s, json!({ "type": "screenshot" }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Stopped), "{r:?}");
    assert_eq!(r.image, None);
    s.resume();
    let r = run(&s, json!({ "type": "click", "x": 140, "y": 140 }));
    assert_not_clicked(&d, &r, WHITE);
}

#[test]
fn what_changed_while_the_screen_was_away_is_not_clicked() {
    let (s, d, _dir) = start();
    let show = |screens: Vec<Display>| {
        *d.screens.lock().unwrap() = Some(screens);
        emit(&d, Event::ScreensChanged);
    };
    let click = json!({ "type": "click", "x": 140, "y": 140 });
    run(&s, json!({ "type": "screenshot" }));
    show(displays()[1..].to_vec());
    paint(&d, "0", WHITE);
    show(displays());
    assert_not_clicked(&d, &run(&s, click.clone()), WHITE);

    // Back in another size, it is another screen, whatever is on it.
    show(displays()[1..].to_vec());
    let mut smaller = displays();
    (smaller[0].width, smaller[0].height) = (1280, 800);
    d.frames
        .lock()
        .unwrap()
        .insert("0".into(), Frame::filled(1280, 800, WHITE));
    show(smaller);
    // A zoom shows a part of it: the rest is not seen yet.
    let r = run(
        &s,
        json!({ "type": "zoom", "x": 1000, "y": 600, "width": 200, "height": 100 }),
    );
    assert_eq!(r.refused, None, "{r:?}");
    assert_not_clicked(&d, &run(&s, click.clone()), WHITE);
    assert_eq!(run(&s, click).refused, None);
}

#[test]
fn a_session_whose_screenshot_is_kept_no_more_is_shown_the_screen_before_it_clicks() {
    let (s, d, _dir) = start();
    let click = json!({ "type": "click", "x": 140, "y": 140, "screenshot": false });
    run_as(&s, "s1", json!({ "type": "screenshot" }));
    // 16 are kept.
    for i in 0..16 {
        run_as(&s, &format!("other{i}"), json!({ "type": "screenshot" }));
    }
    // Whether the screen changed since cannot be told; a zoom elsewhere does not tell either.
    run_as(
        &s,
        "s1",
        json!({ "type": "zoom", "x": 1000, "y": 600, "width": 200, "height": 100 }),
    );
    assert_not_clicked(&d, &run_as(&s, "s1", click.clone()), RED);
    for id in ["s1", "other15"] {
        let r = run_as(&s, id, click.clone());
        assert_eq!(r.refused, None, "{id}: {r:?}");
    }
}

#[test]
fn a_scroll_goes_no_further_than_the_notch_where_the_person_touched() {
    let (s, d, _dir) = start();
    *d.touch_at_notch.lock().unwrap() = Some(3);
    let r = run(
        &s,
        json!({ "type": "scroll", "x": 3, "y": 4, "dx": 0, "dy": 50, "modifiers": "ctrl" }),
    );
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Stopped), "{r:?}");
    let ctrl = Key::Modifier(Modifier::Ctrl);
    assert_eq!(
        inputs(&d),
        vec![
            Input::Move(3, 4),
            Input::Key(ctrl, true),
            Input::Wheel(0, 3),
            Input::Key(ctrl, false),
        ]
    );
}

#[test]
fn a_scroll_turns_the_wheel_notch_by_notch_as_far_as_it_was_told() {
    let (s, d, _dir) = start();
    for (dx, dy) in [(0_i32, 5_i32), (0, -5), (4, 0), (-2, 5)] {
        let r = run(
            &s,
            json!({ "type": "scroll", "x": 3, "y": 4, "dx": dx, "dy": dy, "screenshot": false }),
        );
        assert_eq!(r.refused, None, "{r:?}");
        let turns = turns(&d);
        assert_eq!(turns.len() as i32, dx.abs().max(dy.abs()), "{turns:?}");
        assert!(turns.iter().all(|(x, y)| x.abs() <= 1 && y.abs() <= 1), "{turns:?}");
        assert_eq!(inputs(&d), vec![Input::Move(3, 4), Input::Wheel(dx, dy)]);
    }
}

#[test]
fn when_the_screen_cannot_be_captured_after_a_click_the_answer_says_it_clicked_and_why() {
    let (s, d, _dir) = start();
    run(&s, json!({ "type": "screenshot" }));
    *d.blind.lock().unwrap() = Some("画面を撮る部品が答えません。".into());
    let r = run(&s, json!({ "type": "click", "x": 140, "y": 140 }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed), "{r:?}");
    let reason = r.refused.unwrap().reason;
    assert!(
        reason.starts_with("左ボタンで (140, 140) を 1 回押しました。"),
        "{reason}"
    );
    assert!(reason.contains("画面を撮る部品が答えません。"), "{reason}");
    assert_eq!(
        inputs(&d),
        vec![
            Input::Move(140, 140),
            Input::Button(Button::Left, true),
            Input::Button(Button::Left, false)
        ]
    );
}

#[test]
fn keys_go_down_in_order_and_up_the_other_way_round_but_not_the_stop_key() {
    let (s, d, _dir) = start();
    let r = run(
        &s,
        json!({ "type": "key", "keys": "ctrl+s", "count": 2, "screenshot": false }),
    );
    assert_eq!(r.refused, None);
    let ctrl = Key::Modifier(Modifier::Ctrl);
    let once = [
        Input::Key(ctrl, true),
        Input::Key(Key::Char('s'), true),
        Input::Key(Key::Char('s'), false),
        Input::Key(ctrl, false),
    ];
    assert_eq!(inputs(&d), [once.clone(), once].concat());

    let r = run(
        &s,
        json!({ "type": "click", "x": 5, "y": 5, "modifiers": "shift", "button": "right", "count": 2, "screenshot": false }),
    );
    assert_eq!(r.refused, None);
    let shift = Key::Modifier(Modifier::Shift);
    assert_eq!(
        inputs(&d),
        vec![
            Input::Move(5, 5),
            Input::Key(shift, true),
            Input::Button(Button::Right, true),
            Input::Button(Button::Right, false),
            Input::Button(Button::Right, true),
            Input::Button(Button::Right, false),
            Input::Key(shift, false),
        ]
    );

    let r = run(&s, json!({ "type": "key", "keys": "shift+ctrl+alt+s" }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed));
    let r = run(&s, json!({ "type": "key", "keys": "ctrl+nothing" }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed));
    let r = run(&s, json!({ "type": "click", "x": 1, "y": 1, "modifiers": "ctrl+a" }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed));
    assert_eq!(inputs(&d), vec![]);

    run(
        &s,
        json!({ "type": "scroll", "x": 3, "y": 4, "dx": 0, "dy": 5, "screenshot": false }),
    );
    assert_eq!(inputs(&d), vec![Input::Move(3, 4), Input::Wheel(0, 5)]);
    run(
        &s,
        json!({ "type": "drag", "x": 0, "y": 0, "toX": 100, "toY": 50, "screenshot": false }),
    );
    let drag = inputs(&d);
    assert_eq!(drag[0], Input::Move(0, 0));
    assert_eq!(drag[1], Input::Button(Button::Left, true));
    assert_eq!(drag[drag.len() - 2], Input::Move(100, 50));
    assert_eq!(drag[drag.len() - 1], Input::Button(Button::Left, false));
    run(&s, json!({ "type": "key", "keys": "Return", "screenshot": false }));
    assert_eq!(
        inputs(&d),
        vec![
            Input::Key(Key::Named(Named::Return), true),
            Input::Key(Key::Named(Named::Return), false)
        ]
    );
}

#[test]
fn text_too_long_to_type_in_time_is_refused_with_how_much_fits() {
    let (s, d, _dir) = start();
    let r = run(&s, json!({ "type": "type_text", "text": "あ".repeat(300) }));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed));
    assert!(r.refused.unwrap().reason.contains("229 字ほど"));
    assert_eq!(inputs(&d), vec![]);
    let r = run(
        &s,
        json!({ "type": "type_text", "text": "日本語", "screenshot": false }),
    );
    assert_eq!(r.refused, None);
    assert_eq!(inputs(&d), vec![Input::Type("日本語".into())]);
}

#[test]
fn text_that_no_longer_fits_in_what_the_wait_left_is_not_typed() {
    let (s, d, _dir) = start();
    // 140 characters take 14 seconds: in time for a command that did not wait.
    let text = "あ".repeat(140);
    let late = json!({ "type": "type_text", "text": text, "screenshot": false });
    // 25 s - 10.05 s waited - 0.1 s to settle - 2 s = 12.85 s, 128 characters.
    let r = run_after(&s, late.clone(), Duration::from_millis(10_050));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed), "{r:?}");
    let reason = r.refused.unwrap().reason;
    assert!(reason.contains("128 字ほど"), "{reason}");
    // Waited so long that no character fits: it is not done, as one past the budget.
    let r = run_after(&s, late.clone(), Duration::from_secs(23));
    let reason = r.refused.unwrap().reason;
    assert!(reason.contains("行っていません"), "{reason}");
    assert_eq!(inputs(&d), vec![]);
    assert_eq!(run(&s, late).refused, None);
    assert_eq!(inputs(&d), vec![Input::Type(text)]);
}

#[test]
fn a_command_that_waited_past_the_budget_is_not_done_and_is_recorded_so() {
    let (s, d, dir) = start();
    let budget = options().budget;
    let click = json!({ "type": "click", "x": 140, "y": 140, "screenshot": false });
    let r = run_after(&s, click.clone(), budget + Duration::from_millis(10));
    assert_eq!(kind(&r), Some(ScreenRefusalKind::Failed), "{r:?}");
    assert!(r.refused.unwrap().reason.contains("行っていません"));
    assert_eq!(inputs(&d), vec![]);
    let text = std::fs::read_to_string(dir.path().join("senju.jsonl")).unwrap();
    let recorded: Value = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .find(|l: &Value| l["kind"] == "command")
        .expect("the command is recorded");
    assert_eq!(recorded["result"]["refused"]["kind"], "failed", "{recorded}");
    // One that waited less is done as before.
    assert_eq!(run_after(&s, click, budget / 2).refused, None);
    assert_eq!(inputs(&d).len(), 3);
}

#[test]
fn what_it_cannot_read_or_do_is_refused_as_unsupported() {
    let (s, _, _dir) = start();
    assert_eq!(
        kind(&run(&s, json!({ "type": "something.new", "x": 1 }))),
        Some(ScreenRefusalKind::Unsupported)
    );
    assert_eq!(
        kind(&run(&s, json!({ "type": "click", "x": 1, "y": 1, "button": "side" }))),
        Some(ScreenRefusalKind::Unsupported)
    );
}

#[test]
fn commands_and_answers_are_recorded_without_images_or_what_was_typed() {
    let (s, _, dir) = start();
    run(&s, json!({ "type": "screenshot" }));
    s.stop("試験");
    run(&s, json!({ "type": "type_text", "text": "秘密" }));
    let text = std::fs::read_to_string(dir.path().join("senju.jsonl")).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let commands: Vec<_> = lines.iter().filter(|l| l["kind"] == "command").collect();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0]["result"]["image"]["width"], 1440);
    assert!(commands[0]["result"]["image"].get("data").is_none());
    assert_eq!(commands[1]["command"], json!({ "type": "type_text", "textChars": 2 }));
    assert!(!text.contains("秘密"), "{text}");
    assert_eq!(commands[1]["result"]["refused"]["kind"], "stopped");
    assert!(lines.iter().any(|l| l["event"] == "stopped"));
    assert!(text.len() < 4096, "no image in it");
}
