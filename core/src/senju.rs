// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! What gasho-senju does with a command (ScreenCommand), the same on every desktop: refuses it while the stop switch is
//! on or the desktop waits for the person, turns its coordinates (pixels of a screenshot) into the system's, has the
//! desktop's part do it, waits until the screen settles, and answers with a new screenshot (ScreenResult).
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread::sleep;
use std::time::{Duration, Instant};

use base64::Engine;
use gasho_protocol::{
    Int, MouseButton, ScreenAction, ScreenCommand, ScreenImage, ScreenRefusal, ScreenRefusalKind, ScreenResult,
    ScreenSession, SenjuScreen, SenjuToHub, SenjuUpdateInfo,
};
use tokio::sync::watch;

use crate::image::{self, Frame, Rect};
use crate::keys::{self, Key, Modifier};
use crate::platform::{Button, Display, Event, Events, Failure, Platform, Shown};
use crate::record::Record;
use crate::seen::{Last, Seen, View};

#[derive(Clone, Debug)]
pub struct Options {
    /// The longest side of a screenshot, in pixels: a larger screen is sent smaller (the models read images up to
    /// about this size as they are, and resize larger ones, which would move what they point at).
    pub max_image: u32,
    /// After an operation, the first screenshot is taken this long after it, then one each `settle_step`, until two
    /// in a row are the same (but for a blinking caret) or `settle_max` has gone.
    pub settle_first: Duration,
    pub settle_step: Duration,
    pub settle_max: Duration,
    /// A command must be done in this from when it came, waiting for the ones before it included: the Gasho server
    /// waits 30 seconds for an answer, and one done later is one it told the agent had failed.
    pub budget: Duration,
    /// A click (or the start of a drag) is not made where the screen changed since the last screenshot the session was
    /// sent (a list that moved would have the click land on something else): it answers with the screen as it is.
    pub guard: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            max_image: 1568,
            settle_first: Duration::from_millis(100),
            settle_step: Duration::from_millis(100),
            settle_max: Duration::from_secs(3),
            budget: Duration::from_secs(25),
            guard: true,
        }
    }
}

/// How long a stop by the person's touch keeps the stop key from starting gasho-senju again: pressing the key touches
/// the keyboard too.
const RESUME_AFTER: Duration = Duration::from_millis(1000);
/// The guard's square around a click, in pixels of the screenshot, and how much of it may change.
const GUARD_SIDE: u32 = 48;
const GUARD_SHARE: f64 = 0.10;

struct Stop {
    at: Instant,
    why: String,
}

#[derive(Default)]
struct State {
    stopped: Option<Stop>,
    /// What the desktop said it waits for: by Event::NeedsHuman, and when asked before the last command or since.
    told_needs_human: Option<String>,
    asked_needs_human: Option<String>,
    displays: Vec<Display>,
    /// Kept through a stop and while a screen is away, so that what changed meanwhile is not clicked afterwards.
    seen: Seen,
    connected: bool,
    working: bool,
    shown: Option<Shown>,
}

impl State {
    fn needs_human(&self) -> Option<String> {
        self.told_needs_human.clone().or_else(|| self.asked_needs_human.clone())
    }
}

pub struct Senju {
    platform: Arc<dyn Platform>,
    options: Options,
    record: Record,
    state: Mutex<State>,
    /// Bumped whenever what `status` says changes.
    changed: watch::Sender<u64>,
}

/// The answer to a command, and what its image shows the session: for `Senju::saw`, once the answer has been sent.
pub struct Answer {
    pub result: ScreenResult,
    pub view: Option<View>,
}

/// An answer without an image.
impl From<ScreenResult> for Answer {
    fn from(result: ScreenResult) -> Answer {
        Answer { result, view: None }
    }
}

fn refused(kind: ScreenRefusalKind, reason: impl Into<String>) -> ScreenResult {
    ScreenResult {
        image: None,
        text: None,
        refused: Some(ScreenRefusal {
            kind,
            reason: reason.into(),
        }),
    }
}

fn failed(reason: impl Into<String>) -> ScreenResult {
    refused(ScreenRefusalKind::Failed, reason)
}

/// The answer to a command that waited for the ones before it too long to be done in time.
fn too_late(waited: Duration) -> ScreenResult {
    failed(format!(
        "前の命令に時間がかかり、届いてから {} 秒たって答えが間に合わないので、この命令は行っていません。画面を撮り直してから、もう一度送ってください。",
        waited.as_secs()
    ))
}

fn action(c: &ScreenCommand) -> Option<ScreenAction> {
    Some(match c {
        ScreenCommand::Screenshot { .. } => ScreenAction::Screenshot,
        ScreenCommand::Zoom { .. } => ScreenAction::Zoom,
        ScreenCommand::Click { .. } => ScreenAction::Click,
        ScreenCommand::TypeText { .. } => ScreenAction::TypeText,
        ScreenCommand::Key { .. } => ScreenAction::Key,
        ScreenCommand::Scroll { .. } => ScreenAction::Scroll,
        ScreenCommand::Move { .. } => ScreenAction::Move,
        ScreenCommand::Drag { .. } => ScreenAction::Drag,
        ScreenCommand::Unrecognized => return None,
    })
}

fn button(b: Option<MouseButton>) -> Result<Button, ScreenResult> {
    match b {
        None | Some(MouseButton::Left) => Ok(Button::Left),
        Some(MouseButton::Right) => Ok(Button::Right),
        Some(MouseButton::Middle) => Ok(Button::Middle),
        Some(MouseButton::Unrecognized) => Err(refused(
            ScreenRefusalKind::Unsupported,
            "このボタンは知りません（left・right・middle）。",
        )),
    }
}

fn button_name(b: Button) -> &'static str {
    match b {
        Button::Left => "左",
        Button::Right => "右",
        Button::Middle => "中",
    }
}

fn from_failure(f: Failure) -> ScreenResult {
    match f {
        Failure::NeedsHuman(what) => refused(
            ScreenRefusalKind::NeedsHuman,
            format!("{what} 人の操作が要ります。人に知らせて、済むまで待ってください。"),
        ),
        Failure::Stopped => refused(
            ScreenRefusalKind::Stopped,
            "途中で gasho-senju の止めるスイッチが入りました（人が触れたか、止めるキーが押されました）。命令は途中までしか済んでいないかもしれません。自分でやり直さず、人に知らせてください。",
        ),
        Failure::Unsupported(why) => refused(ScreenRefusalKind::Unsupported, why),
        Failure::Failed(why) => failed(why),
    }
}

/// A screen with the size of its screenshots.
#[derive(Clone, Debug)]
struct Target {
    display: Display,
    width: u32,
    height: u32,
}

impl Target {
    /// A pixel of the screenshot, in the system's coordinates.
    fn to_system(&self, x: i64, y: i64) -> (i32, i32) {
        let map = |v: i64, shot: u32, size: u32, origin: i32| {
            origin + ((v as f64 + 0.5) * f64::from(size) / f64::from(shot)).floor() as i32
        };
        (
            map(x, self.width, self.display.width, self.display.x),
            map(y, self.height, self.display.height, self.display.y),
        )
    }

    fn check(&self, x: i64, y: i64) -> Result<(), ScreenResult> {
        if (0..i64::from(self.width)).contains(&x) && (0..i64::from(self.height)).contains(&y) {
            Ok(())
        } else {
            Err(failed(format!(
                "({x}, {y}) は画面 {} の外です。座標は、その画面のスクリーンショットの画素（{}×{}）で指してください。",
                self.display.id, self.width, self.height
            )))
        }
    }
}

impl Senju {
    /// Makes the desktop's part with where it tells what happens, and gasho-senju around it.
    pub fn start<P: Platform>(
        make: impl FnOnce(Events) -> Result<P, String>,
        options: Options,
        record: Record,
    ) -> Result<Arc<Senju>, String> {
        let slot: Arc<OnceLock<Weak<Senju>>> = Arc::default();
        let to = slot.clone();
        let events: Events = Arc::new(move |e| {
            if let Some(s) = to.get().and_then(Weak::upgrade) {
                s.on_event(e);
            }
        });
        let platform = make(events)?;
        let senju = Arc::new(Senju {
            platform: Arc::new(platform),
            options,
            record,
            state: Mutex::default(),
            changed: watch::Sender::new(0),
        });
        let _ = slot.set(Arc::downgrade(&senju));
        senju.refresh_displays();
        senju.show();
        Ok(senju)
    }

    pub fn platform(&self) -> &dyn Platform {
        self.platform.as_ref()
    }

    pub fn record(&self) -> &Record {
        &self.record
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Told whenever `status` changes.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
        self.show();
    }

    fn show(&self) {
        let shown = {
            let s = self.state();
            if s.stopped.is_some() {
                Shown::Stopped
            } else if s.needs_human().is_some() {
                Shown::NeedsHuman
            } else if !s.connected {
                Shown::Offline
            } else if s.working {
                Shown::Working
            } else {
                Shown::Ready
            }
        };
        let mut s = self.state();
        if s.shown != Some(shown) {
            s.shown = Some(shown);
            drop(s);
            self.platform.show(shown);
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.state().stopped.is_some()
    }

    /// Why the stop switch is on, for people, when it is.
    pub fn stop_reason(&self) -> Option<String> {
        self.state().stopped.as_ref().map(|s| s.why.clone())
    }

    /// Connected to the Gasho server (welcomed) now.
    pub fn is_connected(&self) -> bool {
        self.state().connected
    }

    /// What the desktop waits for the person for, as last told or asked.
    pub fn waits_for_person(&self) -> Option<String> {
        self.state().needs_human()
    }

    /// Turns the stop switch on: every command is refused until the person starts gasho-senju again.
    pub fn stop(&self, why: &str) {
        {
            let mut s = self.state();
            if s.stopped.is_some() {
                return;
            }
            s.stopped = Some(Stop {
                at: Instant::now(),
                why: why.to_string(),
            });
        }
        self.record.event("stopped", Some(why));
        crate::log_info!("stopped ({why})");
        self.bump();
    }

    /// Turns the stop switch off.
    pub fn resume(&self) {
        if self.state().stopped.take().is_none() {
            return;
        }
        self.record.event("resumed", None);
        crate::log_info!("started again");
        self.bump();
    }

    /// Connected to the Gasho server (welcome came), or not.
    pub fn set_connected(&self, connected: bool) {
        self.state().connected = connected;
        self.show();
    }

    /// What the desktop waits for, as it told (`told`) or answered when asked.
    fn set_needs_human(&self, told: bool, what: Option<String>) {
        let mut s = self.state();
        let before = s.needs_human();
        if told {
            // The desktop waits no more: nor does what the last command was refused for, and the next one asks again.
            // The Gasho server sends none while the status says that the person is waited for.
            if what.is_none() {
                s.asked_needs_human = None;
            }
            s.told_needs_human = what;
        } else {
            s.asked_needs_human = what;
        }
        let now = s.needs_human();
        drop(s);
        if now != before {
            self.record.event("needsHuman", now.as_deref());
            self.bump();
        }
    }

    /// The desktop waited for the person when it was last asked.
    pub(crate) fn found_waiting(&self) -> bool {
        self.state().asked_needs_human.is_some()
    }

    /// Asks the desktop whether it still waits for the person: once they are done, `status` changes without a command.
    pub(crate) fn ask_again(&self) {
        self.set_needs_human(false, self.platform.still_needs_human());
    }

    fn stop_key_name(&self) -> String {
        self.platform
            .stop_key()
            .map(|k| {
                k.iter()
                    .map(|k| match k {
                        Key::Modifier(Modifier::Shift) => "Shift".to_string(),
                        Key::Modifier(Modifier::Ctrl) => "Ctrl".to_string(),
                        Key::Modifier(Modifier::Alt) => "Alt".to_string(),
                        Key::Modifier(Modifier::Super) => "Super".to_string(),
                        Key::Char(c) => c.to_ascii_uppercase().to_string(),
                        Key::Named(n) => format!("{n:?}"),
                    })
                    .collect::<Vec<_>>()
                    .join("+")
            })
            .unwrap_or_else(|| "止めるキー".into())
    }

    pub fn on_event(&self, e: Event) {
        match e {
            Event::Touched => self.stop("人がマウスかキーボードに触れました"),
            Event::StopKey { person } => {
                let since = self.state().stopped.as_ref().map(|s| s.at.elapsed());
                match since {
                    None => self.stop("止めるキーが押されました"),
                    Some(t) if person && t >= RESUME_AFTER => self.resume(),
                    Some(_) => {}
                }
            }
            Event::ScreensChanged => {
                if self.refresh_displays() {
                    self.bump();
                }
            }
            Event::NeedsHuman(what) => self.set_needs_human(true, what),
            Event::Stop(why) => self.stop(&why),
            Event::Note(what) => self.record.event("desktop", Some(&what)),
        }
    }

    /// Reads the screens again; whether they changed.
    fn refresh_displays(&self) -> bool {
        let Ok(displays) = self.platform.displays() else {
            return false;
        };
        let mut s = self.state();
        if s.displays == displays {
            return false;
        }
        s.displays = displays;
        true
    }

    fn shot_size(&self, d: &Display) -> (u32, u32) {
        image::fit(d.width, d.height, self.options.max_image)
    }

    /// The screens as the Gasho server is told them: the size of their screenshots.
    pub fn screens(&self) -> Vec<SenjuScreen> {
        let displays = self.state().displays.clone();
        displays
            .iter()
            .map(|d| {
                let (w, h) = self.shot_size(d);
                SenjuScreen {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    primary: d.primary.then_some(true),
                    width: Int::from(i64::from(w)),
                    height: Int::from(i64::from(h)),
                    scale: d.scale,
                }
            })
            .collect()
    }

    /// The `status` the Gasho server is sent, without the updates.
    pub fn status(&self) -> SenjuToHub {
        self.status_with(None)
    }

    /// The `status` the Gasho server is sent, with what the updates are like (`update`), where gasho-senju takes them.
    pub fn status_with(&self, update: Option<SenjuUpdateInfo>) -> SenjuToHub {
        let (stopped, needs_human) = {
            let s = self.state();
            (s.stopped.is_some(), s.needs_human())
        };
        SenjuToHub::Status {
            stopped,
            needs_human,
            screens: self.screens(),
            commands: self.platform.commands(),
            update,
            can_read_logs: Some(true),
        }
    }

    /// Why no command may go now.
    fn refusal(&self) -> Option<ScreenResult> {
        if let Some(stop) = &self.state().stopped {
            return Some(refused(
                ScreenRefusalKind::Stopped,
                match self.platform.stop_key() {
                    Some(_) => format!(
                        "gasho-senju の止めるスイッチが入っています（{}）。人が {} で戻すまで、命令はすべて断られます。自分でやり直さず、人に知らせてください。",
                        stop.why,
                        self.stop_key_name()
                    ),
                    None => format!(
                        "gasho-senju の止めるスイッチが入っています（{}）。人が戻すまで、命令はすべて断られます。自分でやり直さず、人に知らせてください。",
                        stop.why
                    ),
                },
            ));
        }
        self.set_needs_human(false, self.platform.needs_human());
        let now = self.state().needs_human();
        now.map(|what| from_failure(Failure::NeedsHuman(what)))
    }

    /// Does a command and records it with its answer, which is taken to be sent.
    pub fn run(&self, request_id: &str, session: &ScreenSession, command: &ScreenCommand) -> ScreenResult {
        let answer = self.run_waited(request_id, session, command, Duration::ZERO);
        self.saw(answer.view);
        answer.result
    }

    /// Does a command that waited `waited` since it came, and records it with its answer. Whoever sends the answer
    /// tells `saw`: an image that was not sent (the connection dropped) is not what the agent clicks on.
    pub fn run_waited(
        &self,
        request_id: &str,
        session: &ScreenSession,
        command: &ScreenCommand,
        waited: Duration,
    ) -> Answer {
        let answer = self.answer(session, command, waited);
        self.record.command(request_id, session, command, &answer.result);
        answer
    }

    /// The answer with `view` was sent.
    pub fn saw(&self, view: Option<View>) {
        if let Some(view) = view {
            self.state().seen.add(view);
        }
    }

    fn answer(&self, session: &ScreenSession, command: &ScreenCommand, waited: Duration) -> Answer {
        // Before the desktop is asked anything: whatever it did, the answer would come too late.
        if waited >= self.options.budget {
            return too_late(waited).into();
        }
        if let Some(r) = self.refusal() {
            return r.into();
        }
        let Some(act) = action(command) else {
            return refused(
                ScreenRefusalKind::Unsupported,
                "この命令は、この版の gasho-senju には分かりません。",
            )
            .into();
        };
        if let Some(can) = self.platform.commands()
            && !can.contains(&act)
        {
            return refused(
                ScreenRefusalKind::Unsupported,
                format!("この画面（{:?}）では {act:?} ができません。", self.platform.platform()),
            )
            .into();
        }
        if self.refresh_displays() {
            self.bump();
        }
        self.state().working = true;
        self.show();
        let answer = self.dispatch(session, command, waited).unwrap_or_else(|a| a);
        self.state().working = false;
        self.show();
        // The person touched meanwhile: whatever was done, the answer says it stopped.
        if self.is_stopped() && answer.result.refused.is_none() {
            return from_failure(Failure::Stopped).into();
        }
        answer
    }

    fn target(&self, screen: Option<&str>) -> Result<Target, ScreenResult> {
        let displays = self.state().displays.clone();
        let d = match screen {
            Some(id) => displays.iter().find(|d| d.id == id),
            None => displays.iter().find(|d| d.primary).or(displays.first()),
        };
        let Some(d) = d else {
            let ids: Vec<_> = displays.iter().map(|d| d.id.as_str()).collect();
            return Err(failed(match screen {
                Some(id) => format!("画面 {id} はありません（あるのは {}）。", ids.join("・")),
                None => "画面が見つかりません。".to_string(),
            }));
        };
        let (width, height) = self.shot_size(d);
        Ok(Target {
            display: d.clone(),
            width,
            height,
        })
    }

    /// Fails when the stop switch went on.
    fn go(&self) -> Result<(), ScreenResult> {
        if self.is_stopped() {
            Err(from_failure(Failure::Stopped))
        } else {
            Ok(())
        }
    }

    fn capture(&self, t: &Target) -> Result<Frame, ScreenResult> {
        self.platform.capture(&t.display).map_err(from_failure)
    }

    fn image(&self, t: &Target, f: &Frame) -> ScreenImage {
        ScreenImage {
            mime: "image/png".into(),
            data: base64::engine::general_purpose::STANDARD.encode(f.png()),
            width: Int::from(i64::from(f.width)),
            height: Int::from(i64::from(f.height)),
            screen: Some(t.display.id.clone()),
        }
    }

    fn screen_name(t: &Target) -> String {
        match &t.display.name {
            Some(n) => format!("画面 {}（{n}）", t.display.id),
            None => format!("画面 {}", t.display.id),
        }
    }

    /// Waits until the screen settles: the last frame, and whether it settled.
    fn settle(&self, t: &Target) -> Result<(Frame, bool, Duration), ScreenResult> {
        let start = Instant::now();
        sleep(self.options.settle_first);
        let mut prev = self.capture(t)?;
        let tolerance = (prev.width as usize * prev.height as usize / 20_000).max(32);
        while start.elapsed() < self.options.settle_max {
            sleep(self.options.settle_step);
            self.go()?;
            let cur = self.capture(t)?;
            if cur.changed(&prev) <= tolerance {
                return Ok((cur, true, start.elapsed()));
            }
            prev = cur;
        }
        Ok((prev, false, start.elapsed()))
    }

    /// The answer to an operation: what was done, and the screen once it settled (unless `screenshot` is false).
    fn after(
        &self,
        session: &ScreenSession,
        t: &Target,
        screenshot: Option<bool>,
        done: String,
    ) -> Result<Answer, Answer> {
        if screenshot == Some(false) {
            return Ok(ScreenResult {
                image: None,
                text: Some(done),
                refused: None,
            }
            .into());
        }
        let (frame, settled, waited) = self.settle(t).map_err(|mut r| {
            // Said, so that the agent does not do it again. A stop is answered as a stop, whatever was done.
            if let Some(x) = r.refused.as_mut().filter(|x| x.kind != ScreenRefusalKind::Stopped) {
                x.reason = format!("{done}そのあと画面を撮れませんでした。{}", x.reason);
            }
            r
        })?;
        let shot = frame.resized(t.width, t.height);
        let wait = if settled {
            format!("画面が落ち着くまで {} ms 待って撮った", waited.as_millis())
        } else {
            format!(
                "{:.1} 秒待っても画面が動き続けていたので、そのときに撮った",
                waited.as_secs_f32()
            )
        };
        Ok(Answer {
            result: ScreenResult {
                text: Some(format!(
                    "{done}{wait}{}（{}×{} px）を付けます。",
                    Self::screen_name(t),
                    shot.width,
                    shot.height
                )),
                image: Some(self.image(t, &shot)),
                refused: None,
            },
            view: Some(View::new(session, &t.display.id, shot, None)),
        })
    }

    /// Refuses a click at `x`, `y` when the screen there changed since what the session last saw of it, or when that is
    /// kept no more.
    fn guard(&self, session: &ScreenSession, t: &Target, x: i64, y: i64) -> Result<(), Answer> {
        if !self.options.guard {
            return Ok(());
        }
        let last = self.state().seen.last(session, &t.display.id);
        let seen = match last {
            Last::Never => return Ok(()),
            Last::Dropped => None,
            Last::Shot(shot) => Some(shot),
        };
        let now = self.capture(t)?.resized(t.width, t.height);
        let half = i64::from(GUARD_SIDE / 2);
        let (x0, y0) = ((x - half).max(0) as u32, (y - half).max(0) as u32);
        let r = Rect {
            x: x0,
            y: y0,
            width: (x0 + GUARD_SIDE).min(t.width) - x0,
            height: (y0 + GUARD_SIDE).min(t.height) - y0,
        };
        let why = if let Some(seen) = seen {
            let changed = seen.changed_in(&now, r);
            if (changed as f64) <= GUARD_SHARE * f64::from(r.width * r.height) {
                return Ok(());
            }
            format!("前のスクリーンショットのあとで、({x}, {y}) のまわりの画面が変わっていたので、押していません。")
        } else {
            format!(
                "前のスクリーンショットがもう残っていないので、({x}, {y}) のまわりの画面が変わったかを確かめられず、押していません。"
            )
        };
        let mut result = failed(format!(
            "{why}今の画面を付けます。見直してから、もう一度指してください。"
        ));
        result.image = Some(self.image(t, &now));
        Err(Answer {
            result,
            view: Some(View::new(session, &t.display.id, now, None)),
        })
    }

    fn modifiers(&self, text: Option<&str>) -> Result<Vec<Key>, ScreenResult> {
        keys::parse_modifiers(text)
            .map(|m| m.into_iter().map(Key::Modifier).collect())
            .map_err(|e| failed(format!("modifiers: {e}")))
    }

    /// Presses `keys` in order, does `f`, and lets them go the other way round (also when `f` fails).
    fn holding<T>(&self, keys: &[Key], f: impl FnOnce() -> Result<T, ScreenResult>) -> Result<T, ScreenResult> {
        let mut down = Vec::new();
        let mut result = Ok(());
        for k in keys {
            if let Err(e) = self.platform.key(k, true) {
                result = Err(from_failure(e));
                break;
            }
            down.push(*k);
        }
        let out = result.and_then(|_| f());
        for k in down.iter().rev() {
            let _ = self.platform.key(k, false);
        }
        out
    }

    fn input(&self, r: crate::platform::Result<()>) -> Result<(), ScreenResult> {
        r.map_err(from_failure)?;
        self.go()
    }

    fn dispatch(&self, session: &ScreenSession, command: &ScreenCommand, waited: Duration) -> Result<Answer, Answer> {
        let p = &self.platform;
        match command {
            ScreenCommand::Screenshot { screen } => {
                let t = self.target(screen.as_deref())?;
                let shot = self.capture(&t)?.resized(t.width, t.height);
                Ok(Answer {
                    result: ScreenResult {
                        text: Some(format!(
                            "{}の全体（{}×{} px）です。座標は、この画像の画素のまま（左上が原点）命令に渡してください。",
                            Self::screen_name(&t),
                            shot.width,
                            shot.height
                        )),
                        image: Some(self.image(&t, &shot)),
                        refused: None,
                    },
                    view: Some(View::new(session, &t.display.id, shot, None)),
                })
            }
            ScreenCommand::Zoom {
                screen,
                x,
                y,
                width,
                height,
            } => {
                let t = self.target(screen.as_deref())?;
                let (x, y, w, h) = (**x, **y, **width, **height);
                if w < 1 || h < 1 {
                    return Err(failed("width と height は 1 以上にしてください。").into());
                }
                t.check(x, y)?;
                t.check(x + w - 1, y + h - 1)?;
                let frame = self.capture(&t)?;
                // The part, in the frame's own pixels (more of them when the screenshot is smaller than the screen).
                let fx = |v: i64| (v as u64 * u64::from(frame.width) / u64::from(t.width)) as u32;
                let fy = |v: i64| (v as u64 * u64::from(frame.height) / u64::from(t.height)) as u32;
                let (x0, y0) = (fx(x), fy(y));
                let r = Rect {
                    x: x0,
                    y: y0,
                    width: (fx(x + w).max(x0 + 1)).min(frame.width) - x0,
                    height: (fy(y + h).max(y0 + 1)).min(frame.height) - y0,
                };
                let (ow, oh) = image::enlarge(w as u32, h as u32, self.options.max_image);
                let zoomed = frame.crop(r).resized(ow, oh);
                let part = Rect {
                    x: x as u32,
                    y: y as u32,
                    width: w as u32,
                    height: h as u32,
                };
                let shot = frame.resized(t.width, t.height);
                Ok(Answer {
                    result: ScreenResult {
                        text: Some(format!(
                            "{}の x={x}〜{}, y={y}〜{} を {:.1} 倍にした画像（{ow}×{oh} px）です。この画像の画素は、スクリーンショットの画素とは違います。この画像の (px, py) は、スクリーンショットの ({x} + px × {w} / {ow}, {y} + py × {h} / {oh}) です。",
                            Self::screen_name(&t),
                            x + w,
                            y + h,
                            f64::from(ow) / w as f64
                        )),
                        image: Some(self.image(&t, &zoomed)),
                        refused: None,
                    },
                    view: Some(View::new(session, &t.display.id, shot, Some(part))),
                })
            }
            ScreenCommand::Click {
                screen,
                x,
                y,
                button: b,
                count,
                modifiers,
                screenshot,
            } => {
                let t = self.target(screen.as_deref())?;
                let b = button(*b)?;
                let n = count.map_or(1, |c| *c);
                if !(1..=3).contains(&n) {
                    return Err(failed("count は 1 から 3 にしてください。").into());
                }
                let mods = self.modifiers(modifiers.as_deref())?;
                t.check(**x, **y)?;
                self.guard(session, &t, **x, **y)?;
                let (sx, sy) = t.to_system(**x, **y);
                self.input(p.move_to(sx, sy))?;
                self.holding(&mods, || {
                    for i in 0..n {
                        if i > 0 {
                            sleep(Duration::from_millis(40));
                        }
                        self.input(p.button(b, true))?;
                        self.input(p.button(b, false))?;
                    }
                    Ok(())
                })?;
                self.after(
                    session,
                    &t,
                    *screenshot,
                    format!("{}ボタンで ({}, {}) を {n} 回押しました。", button_name(b), **x, **y),
                )
            }
            ScreenCommand::TypeText { text, screenshot } => {
                let t = self.target(None)?;
                let took = p.typing_time(text);
                let room = self
                    .options
                    .budget
                    .saturating_sub(waited + self.options.settle_max + Duration::from_secs(2));
                if took > room {
                    let chars = text.chars().count();
                    let fits = (chars as f64 * room.as_secs_f64() / took.as_secs_f64()).floor() as usize;
                    if fits == 0 {
                        return Err(too_late(waited).into());
                    }
                    return Err(failed(format!(
                        "{chars} 字を打つと {} 秒ほどかかり、答えが間に合いません。1 回に {fits} 字ほどまでに分けて送ってください。",
                        took.as_secs()
                    ))
                    .into());
                }
                p.type_text(text, &|| self.is_stopped()).map_err(from_failure)?;
                self.go()?;
                self.after(
                    session,
                    &t,
                    *screenshot,
                    format!("{} 字を打ちました。", text.chars().count()),
                )
            }
            ScreenCommand::Key {
                keys,
                count,
                screenshot,
            } => {
                let t = self.target(None)?;
                let combo = keys::parse_combo(keys).map_err(|e| failed(format!("keys: {e}")))?;
                if let Some(stop) = p.stop_key()
                    && keys::same_keys(&combo, &stop)
                {
                    return Err(failed("このキーは gasho-senju を止めるキーなので、押せません。").into());
                }
                let n = count.map_or(1, |c| *c);
                if !(1..=100).contains(&n) {
                    return Err(failed("count は 1 から 100 にしてください。").into());
                }
                for i in 0..n {
                    if i > 0 {
                        sleep(Duration::from_millis(30));
                    }
                    self.holding(&combo, || Ok(()))?;
                    self.go()?;
                }
                self.after(session, &t, *screenshot, format!("{keys} を {n} 回押しました。"))
            }
            ScreenCommand::Scroll {
                screen,
                x,
                y,
                dx,
                dy,
                modifiers,
                screenshot,
            } => {
                let t = self.target(screen.as_deref())?;
                if dx.abs() > 50 || dy.abs() > 50 {
                    return Err(failed("dx と dy は -50 から 50 にしてください。").into());
                }
                let (dx, dy) = (**dx as i32, **dy as i32);
                let mods = self.modifiers(modifiers.as_deref())?;
                t.check(**x, **y)?;
                let (sx, sy) = t.to_system(**x, **y);
                self.input(p.move_to(sx, sy))?;
                self.holding(&mods, || {
                    // A notch each way at a time: once the stop switch is on, the rest is not turned.
                    for i in 0..dx.abs().max(dy.abs()) {
                        self.go()?;
                        let notch = |n: i32| if i < n.abs() { n.signum() } else { 0 };
                        p.wheel(notch(dx), notch(dy)).map_err(from_failure)?;
                    }
                    self.go()
                })?;
                self.after(
                    session,
                    &t,
                    *screenshot,
                    format!("({}, {}) で横に {dx}、縦に {dy} 回まわしました。", **x, **y),
                )
            }
            ScreenCommand::Move {
                screen,
                x,
                y,
                screenshot,
            } => {
                let t = self.target(screen.as_deref())?;
                t.check(**x, **y)?;
                let (sx, sy) = t.to_system(**x, **y);
                self.input(p.move_to(sx, sy))?;
                self.after(
                    session,
                    &t,
                    *screenshot,
                    format!("ポインターを ({}, {}) に動かしました。", **x, **y),
                )
            }
            ScreenCommand::Drag {
                screen,
                x,
                y,
                to_x,
                to_y,
                button: b,
                modifiers,
                screenshot,
            } => {
                let t = self.target(screen.as_deref())?;
                let b = button(*b)?;
                let mods = self.modifiers(modifiers.as_deref())?;
                t.check(**x, **y)?;
                t.check(**to_x, **to_y)?;
                self.guard(session, &t, **x, **y)?;
                let (sx, sy) = t.to_system(**x, **y);
                let (ex, ey) = t.to_system(**to_x, **to_y);
                self.input(p.move_to(sx, sy))?;
                self.holding(&mods, || {
                    self.input(p.button(b, true))?;
                    let moved = (|| {
                        sleep(Duration::from_millis(50));
                        const STEPS: i32 = 10;
                        for i in 1..=STEPS {
                            self.input(p.move_to(sx + (ex - sx) * i / STEPS, sy + (ey - sy) * i / STEPS))?;
                            sleep(Duration::from_millis(20));
                        }
                        Ok(())
                    })();
                    let up = p.button(b, false).map_err(from_failure);
                    moved.and(up)
                })?;
                self.after(
                    session,
                    &t,
                    *screenshot,
                    format!(
                        "{}ボタンで ({}, {}) から ({}, {}) までドラッグしました。",
                        button_name(b),
                        **x,
                        **y,
                        **to_x,
                        **to_y
                    ),
                )
            }
            ScreenCommand::Unrecognized => Err(refused(
                ScreenRefusalKind::Unsupported,
                "この命令は、この版の gasho-senju には分かりません。",
            )
            .into()),
        }
    }
}

#[cfg(test)]
mod tests;
