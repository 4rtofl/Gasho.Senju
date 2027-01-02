// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju: registers with the Gasho server, then runs on the desktop, connected to it, until stopped.
//!
//! On Windows it is a program of the GUI subsystem: a double click opens no console. Started from one, it joins it
//! (AttachConsole), so that its commands and their output are as they were (4rtofl/Gasho.Epic#1087).
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::process::ExitCode;
#[cfg(not(windows))]
use std::sync::Arc;

#[cfg(not(windows))]
use gasho_senju_core::credentials::{Credentials, load_credentials};
use gasho_senju_core::credentials::{credentials_path, http_warning, register, save_credentials};
#[cfg(not(windows))]
use gasho_senju_core::hub::{self, Backoff, Connect, End};
use gasho_senju_core::record;
#[cfg(not(windows))]
use gasho_senju_core::record::Record;
use gasho_senju_core::senju::Options;
#[cfg(not(windows))]
use gasho_senju_core::senju::Senju;
#[cfg(not(windows))]
use gasho_senju_core::update::Updater;

#[cfg(any(target_os = "macos", test))]
mod held;
#[cfg(windows)]
mod tray;

const USAGE: &str = "\
usage:
  gasho-senju register --server <url> --code <code> [--name <name>]
      Registers this desktop with the Gasho server (a code from Gasho's settings). Without --code, the code is
      GASHO_SENJU_CODE's.
  gasho-senju [run] [--desktop x11|wayland|hyprland] [--display <:0>] [--stop-key <keys>] [--max-image <px>]
                    [--no-mark] [--no-touch-stop] [--no-guard] [--log <file> | --no-log]
      Runs, connected to the Gasho server, until stopped (Ctrl+C, or from its mark in the menu bar on macOS, from its
      icon in the notification area on Windows). --desktop and --display are Linux's only, --no-touch-stop Windows'.
      On macOS, it is opened as an app (open -a \"Gasho Senju\" --args run ...), not started from a shell or another
      program: macOS gives its permissions to the program that starts it.
      On Windows, opened without arguments (a double click, the start at logon), it stays in the notification area,
      and opens a window to register first when it has no registration. Its icon's menu stops and starts it, and
      changes the stop key, the mark, the stop by the person's touch, the record and the start at logon: kept in
      senju-settings.json beside the registration (GASHO_SENJU_SETTINGS), and used at the next start, unless its
      arguments say otherwise. One gasho-senju runs for a registration on a machine.
  gasho-senju logs [--since WHEN] [--until WHEN] [--level error|warn|info|debug] [--grep TEXT] [--limit LINES] [--json]
      Prints the log of the runs, whether gasho-senju runs or not: the newest 200 lines (--limit 0: all), the oldest of
      them first. WHEN is a day (2027-01-02), a time of today (12:04) or both (\"2027-01-02 12:04\").
  gasho-senju version

On Linux, the desktop is Wayland in a Wayland session (XDG_SESSION_TYPE, else WAYLAND_DISPLAY), else X11 (DISPLAY).
On Hyprland without a RemoteDesktop portal, the native Hyprland Wayland backend is chosen automatically;
--desktop or --display says otherwise.

The stop key (ctrl+alt+shift+s unless --stop-key says otherwise; Control+Option+Shift+S on a Mac) stops gasho-senju:
every command is refused until the person presses it again. Touching the mouse or the keyboard stops it too (on
Windows, unless --no-touch-stop says not to). --no-mark shows no mark of its state (a square in a corner on X11, in the
menu bar on macOS; on Windows its icon stays, for its menu, but without the state's colour). Wayland has no mark, and
does not tell gasho-senju of the person's touch: the desktop asks the person the first time whether gasho-senju may see
and use the screen, and shows that it is shared. The stop key is asked of the desktop (its GlobalShortcuts portal:
GNOME 48 and later, KDE Plasma 6), which may ask the person and let them choose other keys; ending the sharing stops
gasho-senju too, and is the only way without that portal.

Gasho updates gasho-senju from its devices screen: gasho-senju downloads the version from GASHO_SENJU_RELEASES
(https://gasho.4rtofl.org/senju), checks its SHA-256, puts it in its place and starts again, where it may write to the
folder it is in.

Files: GASHO_SENJU_CONFIG (~/.config/gasho/senju.json; %APPDATA%\\gasho\\senju.json on Windows) keeps the
registration, GASHO_SENJU_LOG ($XDG_STATE_HOME/gasho/senju.jsonl; %LOCALAPPDATA%\\gasho\\senju.jsonl on Windows) the
record of commands and answers (without images, and with the number of its characters for a text that was typed),
~/.local/share/gasho/machine-mark (%LOCALAPPDATA%\\gasho\\machine-mark on Windows) the mark of this machine, which
gasho-daemon and gasho-hub read too, and on Wayland $XDG_STATE_HOME/gasho/senju-wayland.token the desktop's restore
token (its consent, kept).
GASHO_SENJU_RUNLOG (a folder; off: none) keeps the log of each run, for 30 days
($XDG_STATE_HOME/gasho/logs/gasho-senju; ~/Library/Logs/gasho/gasho-senju on macOS;
%LOCALAPPDATA%\\gasho\\logs\\gasho-senju on Windows).";

/// The environment variable `register` takes the code from when it has no `--code`.
const CODE_ENV: &str = "GASHO_SENJU_CODE";

fn hostname() -> String {
    // The name the person gave the Mac (System Settings > General > About), rather than its host name.
    #[cfg(target_os = "macos")]
    let name = std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .env_remove(CODE_ENV)
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok());
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(not(any(windows, target_os = "macos")))]
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
    name.map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "senju".into())
}

/// `--stop-key`: keys that name a key besides the modifiers.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
fn stop_key(keys: &str) -> Result<gasho_senju_core::keys::Combo, String> {
    let combo = gasho_senju_core::keys::parse_combo(keys).map_err(|e| format!("--stop-key: {e}"))?;
    if !combo
        .iter()
        .any(|k| !matches!(k, gasho_senju_core::keys::Key::Modifier(_)))
    {
        return Err("--stop-key: name a key besides the modifiers (ctrl+alt+shift+s)".into());
    }
    Ok(combo)
}

/// The value after `--flag`.
fn value(args: &[String], i: &mut usize) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{} needs a value", args[*i - 1]))
}

fn register_with(args: &[String]) -> Result<(), String> {
    let (mut server, mut code, mut name) = (None, None, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--server" => server = Some(value(args, &mut i)?),
            "--code" => code = Some(value(args, &mut i)?),
            "--name" => name = Some(value(args, &mut i)?),
            other => return Err(format!("unknown argument {other}")),
        }
        i += 1;
    }
    let code = code.or_else(|| std::env::var(CODE_ENV).ok().filter(|c| !c.is_empty()));
    let (Some(server), Some(code)) = (server, code) else {
        return Err(format!(
            "register needs --server and --code (or the code in {CODE_ENV})"
        ));
    };
    let c = register(&server, &code, &name.unwrap_or_else(hostname))?;
    let file = credentials_path();
    save_credentials(&file, &c).map_err(|e| format!("{}: {e}", file.display()))?;
    println!("registered \"{}\" ({}) with {}", c.name, c.device_id, c.server);
    println!("saved to {}", file.display());
    if let Some(warning) = http_warning(&c.server) {
        gasho_senju_core::log_warn!("{warning}");
    }
    Ok(())
}

struct RunArgs {
    desktop: Option<String>,
    display: Option<String>,
    stop_key: Option<String>,
    /// As the arguments say (`--no-mark`: `Some(false)`), or not said.
    mark: Option<bool>,
    touch_stop: Option<bool>,
    options: Options,
    log: Option<Option<std::path::PathBuf>>,
}

fn run_args(args: &[String]) -> Result<RunArgs, String> {
    let mut a = RunArgs {
        desktop: None,
        display: None,
        stop_key: None,
        mark: None,
        touch_stop: None,
        options: Options::default(),
        log: None,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--desktop" => a.desktop = Some(value(args, &mut i)?),
            "--display" => a.display = Some(value(args, &mut i)?),
            "--stop-key" => a.stop_key = Some(value(args, &mut i)?),
            "--max-image" => {
                let v = value(args, &mut i)?;
                a.options.max_image = v
                    .parse()
                    .ok()
                    .filter(|n| (256..=8192).contains(n))
                    .ok_or_else(|| format!("--max-image: {v} is not 256 to 8192"))?;
            }
            "--no-mark" => a.mark = Some(false),
            "--no-touch-stop" => a.touch_stop = Some(false),
            "--no-guard" => a.options.guard = false,
            "--log" => a.log = Some(Some(value(args, &mut i)?.into())),
            "--no-log" => a.log = Some(None),
            other => return Err(format!("unknown argument {other}")),
        }
        i += 1;
    }
    Ok(a)
}

/// The desktops of Linux gasho-senju has a part for.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Desktop {
    X11,
    Wayland,
    Hyprland,
}

/// Which desktop to run on: as --desktop says, X11 with --display, else the session's (XDG_SESSION_TYPE, then
/// WAYLAND_DISPLAY and DISPLAY). A Wayland session has DISPLAY too (Xwayland), which shows its X11 windows only.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop(flag: Option<&str>, display: bool, env: impl Fn(&str) -> Option<String>) -> Result<Desktop, String> {
    let set = |k: &str| env(k).is_some_and(|v| !v.is_empty());
    match flag {
        Some("x11") => return Ok(Desktop::X11),
        Some("wayland") => return Ok(Desktop::Wayland),
        Some("hyprland") => return Ok(Desktop::Hyprland),
        Some(other) => return Err(format!("--desktop: x11, wayland or hyprland, not {other}")),
        None => {}
    }
    if display {
        return Ok(Desktop::X11);
    }
    match env("XDG_SESSION_TYPE").as_deref() {
        Some("wayland") if set("WAYLAND_DISPLAY") => return Ok(Desktop::Wayland),
        Some("x11") if set("DISPLAY") => return Ok(Desktop::X11),
        _ => {}
    }
    if set("WAYLAND_DISPLAY") {
        Ok(Desktop::Wayland)
    } else if set("DISPLAY") {
        Ok(Desktop::X11)
    } else {
        Err("no desktop: neither WAYLAND_DISPLAY nor DISPLAY is set (or pass --desktop, --display)".into())
    }
}

#[cfg(target_os = "linux")]
fn start(a: &RunArgs, record: Record) -> Result<Arc<Senju>, String> {
    if a.touch_stop.is_some() {
        return Err("--no-touch-stop is Windows' only, for now".into());
    }
    match desktop(a.desktop.as_deref(), a.display.is_some(), |k| std::env::var(k).ok())? {
        Desktop::X11 => start_x11(a, record),
        Desktop::Hyprland => start_hyprland(a, record),
        Desktop::Wayland => {
            if a.desktop.is_none() && gasho_senju_wayland::hyprland::is_hyprland(|k| std::env::var(k).ok()) {
                match gasho_senju_wayland::probe_remote_desktop() {
                    gasho_senju_wayland::PortalProbe::Missing => return start_hyprland(a, record),
                    gasho_senju_wayland::PortalProbe::Error(e) => {
                        return Err(format!(
                            "failed to probe RemoteDesktop portal on Hyprland ({e}): pass --desktop hyprland or --desktop wayland"
                        ));
                    }
                    gasho_senju_wayland::PortalProbe::Available => {}
                }
            }
            use gasho_senju_wayland::{Options as WaylandOptions, Wayland};
            let mut o = WaylandOptions::default();
            if let Some(k) = &a.stop_key {
                o.stop_key = stop_key(k)?;
            }
            Senju::start(|events| Wayland::open(o, events), a.options.clone(), record)
        }
    }
}

#[cfg(target_os = "linux")]
fn start_hyprland(a: &RunArgs, record: Record) -> Result<Arc<Senju>, String> {
    use gasho_senju_wayland::hyprland::{Hyprland, Options as HyprlandOptions};
    let mut o = HyprlandOptions::default();
    if let Some(k) = &a.stop_key {
        o.stop_key = stop_key(k)?;
    }
    Senju::start(|events| Hyprland::open(o, events), a.options.clone(), record)
}

#[cfg(target_os = "linux")]
fn start_x11(a: &RunArgs, record: Record) -> Result<Arc<Senju>, String> {
    use gasho_senju_x11::{Options as X11Options, X11};
    if a.display.is_none() && std::env::var_os("DISPLAY").is_none() {
        return Err("no X display: set DISPLAY, or pass --display".into());
    }
    let mut o = X11Options {
        display: a.display.clone(),
        mark: a.mark.unwrap_or(true),
        ..X11Options::default()
    };
    if let Some(k) = &a.stop_key {
        o.stop_key = stop_key(k)?;
    }
    Senju::start(|events| X11::open(o, events), a.options.clone(), record)
}

#[cfg(target_os = "macos")]
fn start(a: &RunArgs, record: Record) -> Result<Arc<Senju>, String> {
    use gasho_senju_macos::{Macos, Options as MacOptions};
    if a.display.is_some() {
        return Err("--display is X11's: macOS has no X display".into());
    }
    // Opened by LaunchServices, gasho-senju is its own responsible process: macOS asks for it and keeps what the
    // person allows it. Started from a shell or another program (gasho-daemon), macOS would ask for that program,
    // and give the permissions to it and to everything it starts (the agents).
    if a.touch_stop.is_some() {
        return Err("--no-touch-stop is Windows' only, for now".into());
    }
    if std::os::unix::process::parent_id() != 1 {
        return Err(
            "open gasho-senju as an app (open -a \"Gasho Senju\" --args run), not from a shell or another program: \
             macOS gives the screen recording's and the accessibility's permissions to the program that starts it"
                .into(),
        );
    }
    let mut o = MacOptions {
        mark: a.mark.unwrap_or(true),
        ..MacOptions::default()
    };
    if let Some(k) = &a.stop_key {
        o.stop_key = stop_key(k)?;
    }
    Senju::start(|events| Macos::open(o, events), a.options.clone(), record)
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn start(_: &RunArgs, _: Record) -> Result<Arc<Senju>, String> {
    Err("gasho-senju runs on Linux (X11 and Wayland), Windows and macOS only, for now".into())
}

/// What every start of gasho-senju does first, on each machine: it keeps the log of this run from here on. `log` is
/// what the arguments say of the record. The records that the versions before kept lose the texts typed, whether or not
/// the record is kept now.
///
/// A gasho-senju of a version before keeps its record's file open, and would write on to the one that was replaced. It
/// has ended by now where install.sh or a person starts this one in its place, on Linux after an update (this one is the
/// same process), and on Windows (one runs for a registration). On macOS, an update opens this one first: each record
/// waits there until nobody else has it open.
fn begin(log: &Option<Option<std::path::PathBuf>>) {
    gasho_senju_core::runlog::start();
    let records = record::places(log.clone().flatten());
    #[cfg(not(target_os = "macos"))]
    rewrite(&records);
    #[cfg(target_os = "macos")]
    for path in records {
        let rewriting = std::thread::spawn(move || rewrite_when_free(path));
        REWRITING.lock().unwrap_or_else(|e| e.into_inner()).push(rewriting);
    }
}

/// The records being rewritten, each by a thread of its own: gasho-senju starts meanwhile.
#[cfg(target_os = "macos")]
static REWRITING: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(Vec::new());

/// How long a record waits for whoever has it open.
#[cfg(target_os = "macos")]
const FREE_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);

/// How long a gasho-senju that could not start stays for its records, once it told why it ends.
#[cfg(target_os = "macos")]
const REWRITTEN_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(target_os = "macos")]
fn rewrite_when_free(path: std::path::PathBuf) {
    use held::Held;
    // First this, and then whether it has typed texts: the one that has it open may still add some.
    let look = || held::by_others(record::files(&path));
    let why = match held::wait(look, FREE_WITHIN, std::time::Duration::from_secs(1)) {
        Held::No => return rewrite(&[path]),
        Held::Yes => "another program keeps it open".to_string(),
        Held::Unknown(why) => format!("it cannot be told whether another program has it open ({why})"),
    };
    gasho_senju_core::log_warn!(
        "the record {} is not rewritten, until the next start: {why}",
        path.display()
    );
}

/// Lets the records be rewritten before gasho-senju ends at its start.
#[cfg(target_os = "macos")]
fn finish_rewriting() {
    let end = std::time::Instant::now() + REWRITTEN_WITHIN;
    let rewriting = REWRITING.lock().unwrap_or_else(|e| e.into_inner());
    while !rewriting.iter().all(|r| r.is_finished()) {
        if std::time::Instant::now() >= end {
            gasho_senju_core::log_warn!("gasho-senju ends: that its records were rewritten could not be confirmed");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn rewrite(records: &[std::path::PathBuf]) {
    for path in records {
        match record::scrub_typed(path) {
            Ok(0) => {}
            Ok(n) => {
                gasho_senju_core::log_info!("took the typed texts out of {n} lines of the record {}", path.display())
            }
            Err(e) => gasho_senju_core::log_warn!(
                "the typed texts are still in the record {}, until the next start: {e}",
                path.display()
            ),
        }
    }
}

#[cfg(not(windows))]
fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = run_args(args)?;
    begin(&a.log);
    let file = credentials_path();
    let credentials = load_credentials(&file)?;
    let record = match a.log.clone().unwrap_or_else(record::default_path) {
        Some(p) => Record::at(p),
        None => Record::none(),
    };
    let senju = start(&a, record)?;
    // Whether Gasho can update it where it is installed, and the arguments it starts again with.
    let update = Updater::here();
    let again: Vec<String> = std::env::args().skip(1).collect();
    gasho_senju_core::log_info!(
        "for \"{}\" ({}), the Gasho server at {}",
        credentials.name,
        credentials.device_id,
        credentials.server
    );
    #[cfg(target_os = "macos")]
    gasho_senju_macos::app::run(move || {
        serve(senju, credentials, file, update, again).map_err(|e| {
            if let Some((title, text)) = e.window(stderr_is_nowhere()) {
                gasho_senju_macos::app::alert(title, text);
            }
            e.error
        })
    });
    #[cfg(not(target_os = "macos"))]
    serve(senju, credentials, file, update, again)
        .map(|_| ExitCode::SUCCESS)
        .map_err(|e| e.error)
}

/// Why gasho-senju ended by itself after it started.
#[cfg(not(windows))]
struct Ended {
    /// For the standard error.
    error: String,
    /// For the person, in a window: why, and what to do next.
    text: String,
}

#[cfg(not(windows))]
impl From<End> for Ended {
    fn from(end: End) -> Ended {
        match end {
            End::Rejected(why) => Ended {
                error: format!("the Gasho server does not know this registration ({why}): register gasho-senju again"),
                text: "Gasho サーバーが、この登録を知りません。登録し直してください。".into(),
            },
            End::Replaced(why) => Ended {
                error: format!("another gasho-senju with this registration connected ({why}): run only one of them"),
                text: "同じ登録の gasho-senju が、ほかの所でつながりました。どちらか 1 つだけを動かしてください。"
                    .into(),
            },
            End::Updated(version) => Ended {
                error: format!("gasho-senju {version} took this one's place"),
                text: format!("gasho-senju を {version} に更新しました。"),
            },
        }
    }
}

#[cfg(not(windows))]
impl Ended {
    /// The title and the text of the window that tells it, when nobody sees the standard error.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn window(&self, stderr_is_nowhere: bool) -> Option<(&str, &str)> {
        stderr_is_nowhere.then_some(("gasho-senju を終わりました", self.text.as_str()))
    }
}

/// Stays connected to the Gasho server until stopped (Ctrl+C), or until an update from Gasho put a newer gasho-senju in
/// this one's place: that one is started with `again`, this one's arguments, and this one ends.
#[cfg(not(windows))]
fn serve(
    senju: Arc<Senju>,
    credentials: Credentials,
    file: std::path::PathBuf,
    update: Arc<Updater>,
    again: Vec<String>,
) -> Result<(), Ended> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| Ended {
            error: e.to_string(),
            text: e.to_string(),
        })?;
    rt.block_on(async move {
        loop {
            let connect = Connect {
                credentials: credentials.clone(),
                file: Some(file.clone()),
                backoff: Backoff::default(),
                update: Some(update.clone()),
                host: Some(gasho_senju_core::machine::host()),
                logs: gasho_senju_core::logs::Logs::here(),
            };
            let end = tokio::select! {
                end = hub::run(senju.clone(), connect) => end,
                _ = tokio::signal::ctrl_c() => {
                    gasho_senju_core::log_info!("ended by Ctrl+C");
                    return Ok(());
                }
            };
            match end {
                End::Updated(version) => match update.restart(&again) {
                    Ok(()) => return Ok(()),
                    // The new one is in its place, but this one goes on until it is started by hand.
                    Err(why) => update.fail(&version, &why),
                },
                end => return Err(end.into()),
            }
        }
    })
}

/// Whether the standard error goes nowhere (/dev/null): the app was opened from the Finder or at login.
#[cfg(target_os = "macos")]
fn stderr_is_nowhere() -> bool {
    is_nowhere("/dev/fd/2")
}

#[cfg(target_os = "macos")]
fn is_nowhere(fd: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(fd), std::fs::metadata("/dev/null")) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// Whether LaunchServices opened it (`open -a`), with its output going nowhere. A shell that sends it to /dev/null
/// wants it so.
#[cfg(target_os = "macos")]
fn opened_as_an_app() -> bool {
    std::os::unix::process::parent_id() == 1 && is_nowhere("/dev/fd/1") && stderr_is_nowhere()
}

/// Why gasho-senju ends with an error, for whoever started it.
struct Failure {
    said: String,
    /// It has words that the log must not keep: why is in it already, without them.
    shown_only: bool,
}

impl From<String> for Failure {
    fn from(said: String) -> Failure {
        Failure {
            said,
            shown_only: false,
        }
    }
}

fn main() -> ExitCode {
    // The window to register, which gasho-senju opens as a process of its own: what it writes goes to that gasho-senju.
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some(gasho_senju_windows::app::REGISTER_WINDOW) {
        let args: Vec<String> = std::env::args().skip(2).collect();
        return match tray::register_window(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                gasho_senju_core::log_error!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    // Whether anyone sees the standard error: a double click, or the start at logon, has no console.
    #[cfg(windows)]
    let console = gasho_senju_windows::app::attach_console();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Without arguments, on Windows: it stays in the notification area (a double click, the start at logon).
    #[cfg(windows)]
    let resident = args.is_empty();
    let (command, rest) = match args.first().map(String::as_str) {
        Some(c @ ("register" | "run" | "logs" | "version" | "--version" | "help" | "--help" | "-h")) => (c, &args[1..]),
        _ => ("run", &args[..]),
    };
    let result: Result<ExitCode, Failure> = match command {
        "register" => register_with(rest).map(|_| ExitCode::SUCCESS).map_err(Into::into),
        // The files of the log, which are read here: no gasho-senju need run.
        "logs" => {
            #[cfg(windows)]
            let seen = gasho_senju_windows::app::stdout_is_somewhere();
            #[cfg(target_os = "macos")]
            let seen = !opened_as_an_app();
            #[cfg(not(any(windows, target_os = "macos")))]
            let seen = true;
            let printed = if seen {
                gasho_senju_core::logs::command(rest)
            } else {
                Err("gasho-senju logs はターミナルから実行してください（ここには、ログを出す先がありません）。".into())
            };
            printed.map(|()| ExitCode::SUCCESS).map_err(Into::into)
        }
        "version" | "--version" => {
            println!("gasho-senju {}", gasho_senju_core::VERSION);
            Ok(ExitCode::SUCCESS)
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        #[cfg(windows)]
        _ => tray::run(rest, resident, console).map(|_| ExitCode::SUCCESS),
        #[cfg(not(windows))]
        _ => run(rest).map_err(Into::into),
    };
    result.unwrap_or_else(|failure| {
        let e = failure.said;
        if failure.shown_only {
            gasho_senju_core::runlog::show(gasho_senju_core::runlog::Level::Error, &e);
        } else {
            gasho_senju_core::log_error!("{e}");
        }
        // Without a console, nobody would see it.
        #[cfg(windows)]
        if !console {
            gasho_senju_windows::app::message_box(&e, true);
        }
        // Opened from the Finder, nothing shows the standard error.
        #[cfg(target_os = "macos")]
        if command == "run" && stderr_is_nowhere() {
            gasho_senju_macos::app::alert("gasho-senju を起動できません", &e);
        } else if command == "logs" && opened_as_an_app() {
            gasho_senju_macos::app::alert("ログを出せません", &e);
        }
        #[cfg(target_os = "macos")]
        finish_rewriting();
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn the_desktop_is_the_sessions_unless_told() {
        let wayland = [
            ("XDG_SESSION_TYPE", "wayland"),
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("DISPLAY", ":0"),
        ];
        // A Wayland session has Xwayland's DISPLAY too: it is Wayland.
        assert_eq!(desktop(None, false, env(&wayland)), Ok(Desktop::Wayland));
        assert_eq!(desktop(None, true, env(&wayland)), Ok(Desktop::X11));
        assert_eq!(desktop(Some("x11"), false, env(&wayland)), Ok(Desktop::X11));
        assert_eq!(
            desktop(None, false, env(&[("XDG_SESSION_TYPE", "x11"), ("DISPLAY", ":0")])),
            Ok(Desktop::X11)
        );
        // Without XDG_SESSION_TYPE (started from a shell that lacks it): what is there.
        assert_eq!(
            desktop(None, false, env(&[("WAYLAND_DISPLAY", "wayland-0")])),
            Ok(Desktop::Wayland)
        );
        assert_eq!(desktop(None, false, env(&[("DISPLAY", ":99")])), Ok(Desktop::X11));
        assert_eq!(desktop(Some("hyprland"), false, env(&wayland)), Ok(Desktop::Hyprland));
        assert_eq!(
            desktop(None, false, env(&[("XDG_SESSION_TYPE", "wayland"), ("DISPLAY", ":0")])),
            Ok(Desktop::X11)
        );
        assert!(desktop(None, false, env(&[])).is_err());
        assert!(desktop(Some("mir"), false, env(&wayland)).is_err());
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_usage_has_what_logs_takes() {
        assert!(USAGE.contains(&format!("gasho-senju logs {}\n", gasho_senju_core::logs::LOGS_ARGS)));
    }

    #[cfg(not(windows))]
    #[test]
    fn a_window_tells_why_it_ended_and_what_to_do_next_unless_the_standard_error_is_seen() {
        for (end, error, text) in [
            (
                End::Rejected("revoked".into()),
                "the Gasho server does not know this registration (revoked): register gasho-senju again",
                "Gasho サーバーが、この登録を知りません。登録し直してください。",
            ),
            (
                End::Replaced("replaced".into()),
                "another gasho-senju with this registration connected (replaced): run only one of them",
                "同じ登録の gasho-senju が、ほかの所でつながりました。どちらか 1 つだけを動かしてください。",
            ),
        ] {
            let e = Ended::from(end);
            assert_eq!(e.error, error);
            assert_eq!(e.window(true), Some(("gasho-senju を終わりました", text)));
            assert_eq!(e.window(false), None);
        }
    }
}
