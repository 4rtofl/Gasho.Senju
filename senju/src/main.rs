// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju: registers with the Gasho server, then runs on the desktop, connected to it, until stopped.
use std::process::ExitCode;
use std::sync::Arc;

use gasho_senju_core::credentials::{credentials_path, load_credentials, register, save_credentials};
use gasho_senju_core::hub::{self, Backoff, Connect, End};
use gasho_senju_core::record::{self, Record};
use gasho_senju_core::senju::{Options, Senju};

const USAGE: &str = "\
usage:
  gasho-senju register --server <url> --code <code> [--name <name>]
      Registers this desktop with the Gasho server (a code from Gasho's settings).
  gasho-senju [run] [--desktop x11|wayland] [--display <:0>] [--stop-key <keys>] [--max-image <px>] [--no-mark]
                    [--no-guard] [--log <file> | --no-log]
      Runs, connected to the Gasho server, until stopped (Ctrl+C).
  gasho-senju version

The desktop: Wayland in a Wayland session (XDG_SESSION_TYPE, else WAYLAND_DISPLAY), else X11 (DISPLAY); --desktop
or --display says otherwise.

On X11, the stop key (ctrl+alt+shift+s unless --stop-key says otherwise) stops gasho-senju: every command is refused
until the person presses it again. Touching the mouse or the keyboard stops it too. On Wayland, the desktop asks the
person the first time whether gasho-senju may see and use the screen; ending the sharing where the desktop shows it
stops gasho-senju.

Files: GASHO_SENJU_CONFIG (~/.config/gasho/senju.json) keeps the registration, GASHO_SENJU_LOG
($XDG_STATE_HOME/gasho/senju.jsonl) the record of commands and answers (without images), and on Wayland
$XDG_STATE_HOME/gasho/senju-wayland.token the desktop's restore token (its consent, kept).";

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "senju".into())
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
    let (Some(server), Some(code)) = (server, code) else {
        return Err("register needs --server and --code".into());
    };
    let c = register(&server, &code, &name.unwrap_or_else(hostname))?;
    let file = credentials_path();
    save_credentials(&file, &c).map_err(|e| format!("{}: {e}", file.display()))?;
    println!("registered \"{}\" ({}) with {}", c.name, c.device_id, c.server);
    println!("saved to {}", file.display());
    Ok(())
}

struct RunArgs {
    desktop: Option<String>,
    display: Option<String>,
    stop_key: Option<String>,
    mark: bool,
    options: Options,
    log: Option<Option<std::path::PathBuf>>,
}

fn run_args(args: &[String]) -> Result<RunArgs, String> {
    let mut a = RunArgs {
        desktop: None,
        display: None,
        stop_key: None,
        mark: true,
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
            "--no-mark" => a.mark = false,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Desktop {
    X11,
    Wayland,
}

/// Which desktop to run on: as --desktop says, X11 with --display, else the session's (XDG_SESSION_TYPE, then
/// WAYLAND_DISPLAY and DISPLAY). A Wayland session has DISPLAY too (Xwayland), which shows its X11 windows only.
fn desktop(flag: Option<&str>, display: bool, env: impl Fn(&str) -> Option<String>) -> Result<Desktop, String> {
    let set = |k: &str| env(k).is_some_and(|v| !v.is_empty());
    match flag {
        Some("x11") => return Ok(Desktop::X11),
        Some("wayland") => return Ok(Desktop::Wayland),
        Some(other) => return Err(format!("--desktop: x11 or wayland, not {other}")),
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
    match desktop(a.desktop.as_deref(), a.display.is_some(), |k| std::env::var(k).ok())? {
        Desktop::X11 => start_x11(a, record),
        Desktop::Wayland => {
            use gasho_senju_wayland::{Options as WaylandOptions, Wayland};
            if a.stop_key.is_some() {
                return Err(
                    "--stop-key: Wayland lets no program take a key for itself; end the desktop's sharing to stop gasho-senju"
                        .into(),
                );
            }
            Senju::start(
                |events| Wayland::open(WaylandOptions::default(), events),
                a.options.clone(),
                record,
            )
        }
    }
}

#[cfg(target_os = "linux")]
fn start_x11(a: &RunArgs, record: Record) -> Result<Arc<Senju>, String> {
    use gasho_senju_x11::{Options as X11Options, X11};
    if a.display.is_none() && std::env::var_os("DISPLAY").is_none() {
        return Err("no X display: set DISPLAY, or pass --display".into());
    }
    let mut o = X11Options {
        display: a.display.clone(),
        mark: a.mark,
        ..X11Options::default()
    };
    if let Some(k) = &a.stop_key {
        o.stop_key = gasho_senju_core::keys::parse_combo(k).map_err(|e| format!("--stop-key: {e}"))?;
        if !o
            .stop_key
            .iter()
            .any(|k| !matches!(k, gasho_senju_core::keys::Key::Modifier(_)))
        {
            return Err("--stop-key: name a key besides the modifiers (ctrl+alt+shift+s)".into());
        }
    }
    Senju::start(|events| X11::open(o, events), a.options.clone(), record)
}

#[cfg(not(target_os = "linux"))]
fn start(_: &RunArgs, _: Record) -> Result<Arc<Senju>, String> {
    let _ = (desktop, Desktop::X11, Desktop::Wayland);
    Err("gasho-senju runs on Linux (X11 and Wayland) only, for now".into())
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = run_args(args)?;
    let file = credentials_path();
    let credentials = load_credentials(&file)?;
    let record = match a.log.clone().unwrap_or_else(record::default_path) {
        Some(p) => Record::at(p),
        None => Record::none(),
    };
    let senju = start(&a, record)?;
    eprintln!(
        "gasho-senju {} for \"{}\" ({}), the Gasho server at {}",
        gasho_senju_core::VERSION,
        credentials.name,
        credentials.device_id,
        credentials.server
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let connect = Connect {
            credentials,
            file: Some(file),
            backoff: Backoff::default(),
        };
        tokio::select! {
            end = hub::run(senju, connect) => match end {
                End::Rejected(why) => Err(format!(
                    "the Gasho server does not know this registration ({why}): register gasho-senju again"
                )),
                End::Replaced(why) => Err(format!(
                    "another gasho-senju with this registration connected ({why}): run only one of them"
                )),
            },
            _ = tokio::signal::ctrl_c() => Ok(ExitCode::SUCCESS),
        }
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = match args.first().map(String::as_str) {
        Some(c @ ("register" | "run" | "version" | "--version" | "help" | "--help" | "-h")) => (c, &args[1..]),
        _ => ("run", &args[..]),
    };
    let result = match command {
        "register" => register_with(rest).map(|_| ExitCode::SUCCESS),
        "version" | "--version" => {
            println!("gasho-senju {}", gasho_senju_core::VERSION);
            Ok(ExitCode::SUCCESS)
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        _ => run(rest),
    };
    result.unwrap_or_else(|e| {
        eprintln!("gasho-senju: {e}");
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
        assert_eq!(desktop(None, false, env(&[("WAYLAND_DISPLAY", "wayland-0")])), Ok(Desktop::Wayland));
        assert_eq!(desktop(None, false, env(&[("DISPLAY", ":99")])), Ok(Desktop::X11));
        assert_eq!(
            desktop(None, false, env(&[("XDG_SESSION_TYPE", "wayland"), ("DISPLAY", ":0")])),
            Ok(Desktop::X11)
        );
        assert!(desktop(None, false, env(&[])).is_err());
        assert!(desktop(Some("mir"), false, env(&wayland)).is_err());
    }
}
