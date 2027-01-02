// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The log of a run of gasho-senju (4rtofl/Gasho.Epic#2232): what it says on its standard error, kept in files too, a
//! line each with its time and its level, by Gasho.Daemon's `gasho-log` (which starts a file a day, compresses the
//! ones before and takes the old ones away). Apart from the record of the commands (record.rs): what the agents typed,
//! the sessions' names and the registration's token are not written here.
//!
//! Only `gasho-senju run` keeps one ([`start`]). Until then, and in every other command, a line goes to the standard
//! error alone.
use std::fmt::Arguments;
use std::path::PathBuf;

pub use gasho_log::Level;
use gasho_log::{Log, Mirror, Options};

/// Where the log is kept (a folder), or `off`.
pub const ENV: &str = "GASHO_SENJU_RUNLOG";

/// Says something on the standard error, and in the run's log: what goes as it should.
#[macro_export]
macro_rules! log_info {
    ($($said:tt)*) => { $crate::runlog::say($crate::runlog::Level::Info, module_path!(), format_args!($($said)*)) };
}

/// As [`log_info!`]: what does not, and gasho-senju goes on.
#[macro_export]
macro_rules! log_warn {
    ($($said:tt)*) => { $crate::runlog::say($crate::runlog::Level::Warn, module_path!(), format_args!($($said)*)) };
}

/// As [`log_info!`]: why gasho-senju ends, or cannot do what it is for.
#[macro_export]
macro_rules! log_error {
    ($($said:tt)*) => { $crate::runlog::say($crate::runlog::Level::Error, module_path!(), format_args!($($said)*)) };
}

/// For the macros.
pub fn say(level: Level, module: &str, said: Arguments) {
    match gasho_log::global() {
        Some(log) => log.write(level, from(module), &said.to_string()),
        None => eprintln!("gasho-senju: {said}"),
    }
}

/// Says something to whoever sees the standard error, and keeps it out of the log: it may have what the person typed.
pub fn show(level: Level, said: &str) {
    match gasho_log::global() {
        Some(log) => log.only_mirror(level, said),
        None => eprintln!("gasho-senju: {said}"),
    }
}

/// The part a line is from, by its module: `hub` for gasho_senju_core::hub, `wayland::bus` for gasho_senju_wayland::bus.
fn from(module: &str) -> &str {
    let m = module.strip_prefix("gasho_senju_").unwrap_or(module);
    m.strip_prefix("core::").unwrap_or(m)
}

/// Where the log is kept, by what [`ENV`] says: a folder of gasho-senju's own.
fn folder(said: Option<PathBuf>) -> Option<PathBuf> {
    match said.filter(|d| !d.as_os_str().is_empty()) {
        Some(d) if d.as_os_str() == "off" => None,
        Some(d) => Some(d),
        None => gasho_log::default_dir("gasho-senju"),
    }
}

/// Where this process keeps its log, or would: every way of reading it (logs.rs) is of this folder. None: it is off.
pub fn dir() -> Option<PathBuf> {
    folder(std::env::var_os(ENV).map(PathBuf::from))
}

/// How gasho-senju keeps its log in `dir`.
pub fn options(dir: PathBuf) -> Options {
    Options {
        // As before: macOS' gasho-senju tells by its standard error whether anyone sees it, so it is never another one.
        mirror: Mirror::Stderr {
            prefix: "gasho-senju:",
            all: true,
        },
        ..Options::new(dir)
    }
}

/// Keeps the log of this run from now on, a panic's place and reason too, where [`ENV`] or the default says. What
/// cannot be written is left out: gasho-senju runs without.
pub fn start() {
    if let Some(dir) = dir() {
        start_with(options(dir));
    }
}

/// [`start`], as `options` say.
pub fn start_with(options: Options) {
    let log = Log::open(options);
    if !gasho_log::set_global(log.clone()) {
        return;
    }
    gasho_log::install_panic_hook();
    log.start(&format!(
        "gasho-senju {} started (pid {}, {}-{})",
        crate::VERSION,
        std::process::id(),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
}

/// Has `value` be left out of the log wherever it comes.
pub fn secret(value: &str) {
    if let Some(log) = gasho_log::global() {
        log.redactor().add_secret(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_tells_the_part_it_is_from() {
        assert_eq!(from("gasho_senju_core::hub"), "hub");
        assert_eq!(from("gasho_senju_wayland::bus"), "wayland::bus");
        assert_eq!(from("gasho_senju_x11"), "x11");
        assert_eq!(from("gasho_senju"), "gasho_senju");
    }

    #[test]
    fn the_log_is_kept_where_the_environment_says_or_not_at_all() {
        assert_eq!(folder(Some("off".into())), None);
        assert_eq!(folder(Some("/tmp/there".into())), Some("/tmp/there".into()));
        for default in [folder(None), folder(Some("".into()))] {
            assert!(default.is_none_or(|d| d.ends_with("gasho-senju")));
        }
    }
}
