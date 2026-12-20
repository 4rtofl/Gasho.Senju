// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju's part for macOS (4rtofl/Gasho.Epic#782): captures with ScreenCaptureKit, sends input with
//! CGEventPost, tells the person's input by an event tap (which also takes the stop key), shows its state in the menu
//! bar, and stops with the person's say when macOS waits for them (its permissions, the lock screen, its questions).
//!
//! It runs as an app (Gasho Senju.app, signed with an identifier that stays: org.4rtofl.gasho-senju), opened by
//! LaunchServices: macOS keeps the screen recording's and the accessibility's permissions for the app that is
//! responsible for a process, which is the one that started it otherwise. Started by gasho-daemon, it would give
//! them to gasho-daemon, and with it to every agent gasho-daemon starts.
//!
//! [`keycode`], [`pixels`], [`clicks`] and [`prompts`] are of no system's: they build and are tested everywhere.
pub mod clicks;
pub mod keycode;
pub mod pixels;
pub mod prompts;

#[cfg(target_os = "macos")]
pub mod app;
#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
pub use mac::{DEFAULT_STOP_KEY, MAGIC, Macos, Options, stop_key_label};

/// The identifier the app is signed with: macOS keeps its permissions by it (and the signature's designated
/// requirement), so it never changes.
pub const IDENTIFIER: &str = "org.4rtofl.gasho-senju";

// 一時：darwin-arm64 の job の確かめ（4rtofl/Gasho.Senju#28）。マージの前に消す。
#[cfg(all(test, target_os = "macos"))]
#[test]
fn ci_check_test_fails() {
    panic!("4rtofl/Gasho.Senju#28: the test step of darwin-arm64 fails");
}
