// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The window to register gasho-senju with the Gasho server: its URL, the registration code (from Gasho's
//! 「端末」 screen) and the name, drawn with egpui's components in Gasho's colors ([`crate::theme`]).
//!
//! It is a process of its own, of the same program (4rtofl/Gasho.Epic#1453): GPUI ends the whole process when it cannot
//! start to draw, which must not take away the stop key, the hooks and the connection of the gasho-senju that stays.
//!
//! - [`open_register_window`] is that gasho-senju's side: it starts the program with [`REGISTER_WINDOW`], and waits until
//!   the window ends. It passes only whether the Gasho server turned the registration away: the window reads the rest
//!   from the registration's file.
//! - [`register_window`] is the window's side. It keeps the registration in its file itself, and tells what happened in
//!   lines on its standard output ([`OPENED`], [`REGISTERED`], [`PANICKED`], [`ERROR`]): never the code, which stays in
//!   its process. What it or a library writes on its standard error may have what was typed: it is for the person, and
//!   is not kept in the log.
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egpui::form::Input;
use egpui::{ActiveTheme, Button, ButtonVariant, TextInput, TextInputEvent};
use gasho_senju_core::credentials::Credentials;
use gpui::{
    App, Bounds, ClickEvent, Context, DisplayId, Div, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent, Render,
    SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, relative, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetCursorPos};

use crate::{theme, ui};

/// The program's argument that opens the window: gasho-senju's own, not a command for people.
pub const REGISTER_WINDOW: &str = "register-window";
/// With it: the Gasho server answered that it does not know the registration.
pub const REJECTED: &str = "--rejected";
/// The title of the window (the tests find it by this).
const TITLE: &str = "gasho-senju を登録する";
/// What the window draws in, at 96 DPI.
const SIZE: (f32, f32) = (480., 500.);

/// The window's lines on its standard output: it is on the screen; its registration is made and kept.
const OPENED: &str = "opened";
const REGISTERED: &str = "registered";
/// Before the place in the source where the window panicked.
const PANICKED: &str = "panicked ";
/// Before the number of an error ([`number`]) that it did not open for.
const ERROR: &str = "error ";

/// How the window to register ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// A registration was made: it is in its file.
    Registered,
    /// The person closed the window.
    Closed,
    /// The window never opened: why.
    NotOpened(String),
    /// It opened, and its process ended otherwise than by the person's closing it.
    Broken,
}

/// Opens the window to register, and waits until it ends.
pub fn open_register_window(rejected: bool) -> Ended {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return Ended::NotOpened(e.to_string()),
    };
    let mut command = Command::new(exe);
    command.arg(REGISTER_WINDOW);
    if rejected {
        command.arg(REJECTED);
    }
    watch(command)
}

/// Runs the window's process to its end.
fn watch(command: Command) -> Ended {
    watch_with(command, &mut |said| gasho_senju_core::log_warn!("{said}"))
}

/// The number of an error in `words`: Windows' `0x` and 8 digits, or Rust's `os error` and its number.
fn number(words: &str) -> Option<String> {
    let run = |from: &str, is: fn(&char) -> bool| from.chars().take_while(is).collect::<String>();
    for (i, _) in words.match_indices("0x") {
        let digits = run(&words[i + 2..], char::is_ascii_hexdigit);
        if digits.len() == 8 {
            return Some(format!("0x{digits}"));
        }
    }
    let i = words.find("os error ")?;
    let digits = run(&words[i + 9..], char::is_ascii_digit);
    (!digits.is_empty()).then(|| format!("os error {digits}"))
}

/// Whether `place` is one in the source: `path\to\file.rs:12`.
fn is_place(place: &str) -> bool {
    place.rsplit_once(':').is_some_and(|(file, line)| {
        file.ends_with(".rs") && !file.contains(' ') && !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit())
    })
}

/// [`watch`]: `keep` keeps in the log how the window ended, when it did not end well.
fn watch_with(mut command: Command, keep: &mut dyn FnMut(String)) -> Ended {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            keep(format!("the window to register did not start: {e}"));
            return Ended::NotOpened(e.to_string());
        }
    };
    // Windows lets a window in front only for a process that is, or that one of those lets.
    let _ = unsafe { AllowSetForegroundWindow(child.id()) };
    // Held while the window is open: the window ends when it closes, so that none is left without its gasho-senju.
    let stdin = child.stdin.take();
    let errors = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut said = Vec::new();
            let _ = e.read_to_end(&mut said);
            String::from_utf8_lossy(&said).into_owned()
        })
    });
    let (mut opened, mut registered, mut why) = (false, false, Vec::new());
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            opened |= line.trim() == OPENED;
            registered |= line.trim() == REGISTERED;
            // Only what has the form of a place or a number: a library may write here too.
            if let Some(place) = line.trim().strip_prefix(PANICKED).filter(|p| is_place(p)) {
                why.push(format!("panicked at {place}"));
            }
            if let Some(n) = line
                .trim()
                .strip_prefix(ERROR)
                .filter(|n| number(n).as_deref() == Some(*n))
            {
                why.push(format!("error {n}"));
            }
        }
    }
    let status = child.wait();
    drop(stdin);
    let said = errors.and_then(|e| e.join().ok()).unwrap_or_default();
    let said = said.trim();
    let ended_well = status.as_ref().is_ok_and(|s| s.success());
    if !registered && !(opened && ended_well) {
        let how = if opened { "broke off" } else { "did not open" };
        why.insert(0, status.as_ref().map_or_else(ToString::to_string, ToString::to_string));
        keep(format!("the window to register {how} ({})", why.join(", ")));
    }
    match (registered, opened) {
        (true, _) => Ended::Registered,
        (false, true) if ended_well => Ended::Closed,
        (false, true) => Ended::Broken,
        (false, false) => Ended::NotOpened(match (said, status) {
            ("", Ok(status)) => status.to_string(),
            ("", Err(e)) => e.to_string(),
            (said, _) => said.trim_start_matches("gasho-senju: ").chars().take(500).collect(),
        }),
    }
}

/// What to tell the person when the window did not open: `why`, and the command that registers without it. A
/// gasho-senju that `stays` has the old registration until it is opened again.
pub fn register_by_command(why: &str, stays: bool) -> String {
    let exe = std::env::current_exe().map_or_else(|_| "gasho-senju.exe".into(), |p| p.display().to_string());
    let then = if stays {
        "登録できたら、通知領域のメニューで gasho-senju を終わり、もう一度開いてください。"
    } else {
        "登録できたら、gasho-senju をもう一度開いてください。"
    };
    format!(
        "登録のウィンドウを開けませんでした（{why}）。\n\n\
         PowerShell で次のコマンドを実行すると、ウィンドウを使わずに登録できます。登録のコードは、Gasho の「端末」の画面で作ります。\n\n\
         & \"{exe}\" register --server <Gasho サーバーの URL> --code <登録のコード>\n\n\
         {then}"
    )
}

/// What the window starts with.
#[derive(Clone, Debug, Default)]
pub struct Registering {
    pub server: String,
    pub name: String,
    /// gasho-senju has a registration already: it is kept unless this one is made.
    pub again: bool,
    /// Why the window is open, if not for the person's own wish (the Gasho server forgot the registration).
    pub why: Option<String>,
}

/// Exchanges a code for a registration: the Gasho server's URL, the code and the name. Run off the window's thread.
pub type Register = Arc<dyn Fn(&str, &str, &str) -> Result<Credentials, String> + Send + Sync>;
/// Keeps the registration in its file. Run on the window's thread, while the window is open: a window that was closed
/// changes no registration.
pub type Keep = Box<dyn Fn(&Credentials) -> Result<(), String>>;

/// Tells the gasho-senju that opened the window. (It may be gone: the window ends then, by its standard input.)
fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// Opens the window in this process, and runs it until it closes. An error: it did not open.
pub fn register_window(start: Registering, register: Register, keep: Keep) -> Result<(), String> {
    static SHOWN: AtomicBool = AtomicBool::new(false);
    // GPUI panics when it cannot start to draw: its words are why the window did not open. Once the window is open,
    // only the place is told: the words could have what was typed in it.
    std::panic::set_hook(Box::new(|panic| {
        let place = panic.location().map(|l| format!("{}:{}", l.file(), l.line()));
        let place = place.unwrap_or_default();
        say(&format!("{PANICKED}{place}"));
        match panic.payload_as_str().filter(|_| !SHOWN.load(Ordering::SeqCst)) {
            Some(words) => {
                if let Some(n) = number(words) {
                    say(&format!("{ERROR}{n}"));
                }
                eprintln!("gasho-senju: {words}");
            }
            None => eprintln!("gasho-senju: the window to register panicked at {place}"),
        }
    }));
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        std::process::exit(0);
    });

    let failed = Rc::new(RefCell::new(None));
    let failure = failed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        theme::set(cx);
        let display = pointer_display();
        let bounds = Bounds::centered(display, size(px(SIZE.0), px(SIZE.1)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id: display,
                is_resizable: false,
                is_minimizable: false,
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                // The second frame is asked for once the first was presented.
                window.on_next_frame(|window, _| {
                    window.on_next_frame(|_, _| {
                        SHOWN.store(true, Ordering::SeqCst);
                        say(OPENED);
                    });
                });
                cx.new(|cx| Form::new(start, register, keep, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            let opened = match opening.await {
                Ok(window) => window.update(cx, |_, window, _| hwnd(window)),
                Err(e) => Err(e),
            };
            match opened {
                // Outside of GPUI's update: Windows calls the window back at once, and GPUI takes it then.
                Ok(Some(hwnd)) => ui::to_front(hwnd),
                Ok(None) => {}
                Err(e) => {
                    *failure.borrow_mut() = Some(format!("{e:#}"));
                    cx.update(|cx| cx.quit());
                }
            }
        })
        .detach();
    });
    let failed: Option<String> = failed.take();
    if let Some(n) = failed.as_deref().and_then(number) {
        say(&format!("{ERROR}{n}"));
    }
    failed.map_or(Ok(()), Err)
}

/// The screen the pointer is on.
fn pointer_display() -> Option<DisplayId> {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) }.ok()?;
    let monitor = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) };
    (!monitor.is_invalid()).then(|| DisplayId::from(monitor.0 as u64))
}

fn hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// The line under the fields.
enum Status {
    /// Why the window is open.
    Why(SharedString),
    Busy,
    Failed(SharedString),
}

struct Form {
    focus: FocusHandle,
    server: Entity<TextInput>,
    code: Entity<TextInput>,
    name: Entity<TextInput>,
    again: bool,
    status: Option<Status>,
    register: Register,
    keep: Keep,
}

impl Form {
    fn new(start: Registering, register: Register, keep: Keep, window: &mut Window, cx: &mut Context<Self>) -> Form {
        let mut field = |value: &str| {
            let input = cx.new(|cx| TextInput::new(window, cx).default_value(value));
            cx.subscribe_in(&input, window, |this, _, event, window, cx| {
                if matches!(event, TextInputEvent::Enter) {
                    this.submit(window, cx);
                }
            })
            .detach();
            input
        };
        let (server, code, name) = (field(&start.server), field(""), field(&start.name));
        let first = if start.server.is_empty() { &server } else { &code };
        first.read(cx).focus_handle(cx).focus(window, cx);
        Form {
            focus: cx.focus_handle(),
            server,
            code,
            name,
            again: start.again,
            status: start.why.map(|why| Status::Why(why.into())),
            register,
            keep,
        }
    }

    fn busy(&self) -> bool {
        matches!(self.status, Some(Status::Busy))
    }

    /// The keys that no field and no button takes: Esc closes the window, unless it is the IME's, and Enter registers
    /// when nothing has the focus.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let composing = [&self.server, &self.code, &self.name]
            .iter()
            .any(|input| input.read(cx).is_composing());
        match event.keystroke.key.as_str() {
            "escape" if !composing => window.remove_window(),
            "enter" if self.focus.is_focused(window) => self.submit(window, cx),
            _ => {}
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let [server, code, name] =
            [&self.server, &self.code, &self.name].map(|input| input.read(cx).value().trim().to_string());
        cx.notify();
        if server.is_empty() || code.is_empty() || name.is_empty() {
            self.status = Some(Status::Failed(
                "Gasho サーバーの URL・登録のコード・名前を入れてください。".into(),
            ));
            return;
        }
        self.status = Some(Status::Busy);
        let register = self.register.clone();
        let made = cx
            .background_executor()
            .spawn(async move { register(&server, &code, &name) });
        // Closed meanwhile, the window is not there to keep what was made.
        cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            this.update_in(cx, |this, window, cx| this.answered(made, window, cx))
                .ok();
        })
        .detach();
    }

    fn answered(&mut self, made: Result<Credentials, String>, window: &mut Window, cx: &mut Context<Self>) {
        match made.and_then(|c| (self.keep)(&c)) {
            Ok(()) => {
                say(REGISTERED);
                window.remove_window();
            }
            Err(e) => {
                self.status = Some(Status::Failed(format!("登録できませんでした：{e}").into()));
                self.code.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
            }
        }
    }
}

/// A field under its name.
fn labelled(label: &'static str, input: &Entity<TextInput>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(label))
        .child(Input::new(input))
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let intro = if self.again {
            "Gasho の「端末」の画面で作った登録のコードで、この機械を登録し直します。登録できるまでは、今の登録のままです。"
        } else {
            "Gasho の「端末」の画面で作った登録のコードで、この機械を Gasho サーバーに登録します。登録すると、通知領域に常駐して Gasho サーバーにつなぎます。"
        };
        let status = self.status.as_ref().map(|status| {
            let (color, text) = match status {
                Status::Why(why) => (theme::warning(), why.clone()),
                Status::Busy => (theme.text_secondary, "登録しています...".into()),
                Status::Failed(why) => (theme.destructive, why.clone()),
            };
            div().w_full().text_size(px(13.)).text_color(color).child(text)
        });
        // Scrolls when a long reason, or a small screen, leaves no room: nothing is cut or drawn over.
        let fields = div()
            .id("fields")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .px(px(24.))
                    .pt(px(20.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .w_full()
                            .text_size(px(13.))
                            .text_color(theme.text_secondary)
                            .child(intro),
                    )
                    .child(labelled("Gasho サーバーの URL", &self.server))
                    .child(labelled("登録のコード", &self.code))
                    .child(labelled("名前（Gasho に出る、この機械の名前）", &self.name))
                    .children(status),
            );
        let buttons = div()
            .flex_none()
            .w_full()
            .px(px(24.))
            .py(px(16.))
            .border_t_1()
            .border_color(theme.border)
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(
                Button::new("cancel")
                    .label("やめる")
                    .variant(ButtonVariant::Ghost)
                    .on_click(|_, window, _| window.remove_window()),
            )
            .child(
                Button::new("register")
                    .label("登録する")
                    .disabled(self.busy())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit(window, cx))),
            );
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.bg)
            .text_color(theme.text_primary)
            .font_family(theme.font_sans.clone())
            .text_size(px(14.))
            .line_height(relative(1.5))
            .on_key_down(cx.listener(Self::key))
            .child(fields)
            .child(buttons);
        egpui::focus::root(root, &self.focus, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(script: &str) -> Ended {
        ended_and_kept(script).0
    }

    /// How the window's process `script` ends, and what the run's log keeps of it.
    fn ended_and_kept(script: &str) -> (Ended, Vec<String>) {
        let mut command = Command::new("cmd");
        command.args(["/d", "/c", script]);
        let mut kept = Vec::new();
        let ended = watch_with(command, &mut |said| kept.push(said));
        (ended, kept)
    }

    /// What a library writes may have what was typed in the window: the log has only how it ended, where it panicked
    /// and the numbers of errors.
    #[test]
    fn the_log_keeps_how_the_window_ended_and_not_what_it_wrote() {
        let (ended, kept) = ended_and_kept(
            "echo WXYZ-9876& echo panicked WXYZ-9876 was typed& echo error WXYZ-9876& echo opened& \
             echo panicked src\\window.rs:12& echo error 0x887A0005& >&2 echo the code is WXYZ-9876& exit 101",
        );
        assert_eq!(ended, Ended::Broken);
        assert_eq!(
            kept,
            ["the window to register broke off (exit code: 101, panicked at src\\window.rs:12, error 0x887A0005)"]
        );
        // The person is told the words; the log is not.
        let (ended, kept) = ended_and_kept(">&2 echo WXYZ-9876 is wrong& exit 1");
        assert_eq!(ended, Ended::NotOpened("WXYZ-9876 is wrong".into()));
        assert_eq!(kept, ["the window to register did not open (exit code: 1)"]);
        // Closed, or registered: what it wrote is no matter.
        for script in [
            "echo opened& >&2 echo WXYZ-9876",
            "echo opened& echo registered& >&2 echo WXYZ-9876",
        ] {
            assert_eq!(ended_and_kept(script).1, Vec::<String>::new());
        }
    }

    #[test]
    fn the_numbers_of_errors_are_taken_from_the_words() {
        assert_eq!(number("device lost (0x887A0005) again").as_deref(), Some("0x887A0005"));
        assert_eq!(
            number("not enough quota (os error 1816)").as_deref(),
            Some("os error 1816")
        );
        for none in ["", "0x12", "0xABCDEFGH", "os error x", "WXYZ-9876"] {
            assert_eq!(number(none), None, "{none}");
        }
    }

    #[test]
    fn the_windows_end_is_told_from_its_lines_and_its_exit_code() {
        assert_eq!(ended("echo opened& echo registered"), Ended::Registered);
        // Kept, then ended badly: the registration is there.
        assert_eq!(ended("echo opened& echo registered& exit 1"), Ended::Registered);
        assert_eq!(ended("echo opened"), Ended::Closed);
        assert_eq!(ended("echo opened& echo why>&2& exit 1"), Ended::Broken);
        // GPUI's panic, before the window was there.
        let panicked = ended("echo gasho-senju: failed to initialize graphics>&2& exit 101");
        assert_eq!(panicked, Ended::NotOpened("failed to initialize graphics".into()));
        assert_eq!(ended("exit 3"), Ended::NotOpened("exit code: 3".into()));
        assert!(matches!(
            watch(Command::new("no-such-program-of-gasho-senju")),
            Ended::NotOpened(_)
        ));
    }

    #[test]
    fn when_the_window_does_not_open_the_person_is_told_why_and_the_command() {
        for stays in [false, true] {
            let text = register_by_command("no graphics", stays);
            assert!(text.contains("no graphics"), "{text}");
            assert!(text.contains("register --server"), "{text}");
            assert!(text.contains("--code"), "{text}");
        }
    }
}
