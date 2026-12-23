// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! What a desktop's part does for the core: captures its screens, sends input, types text, and tells the core what
//! happens on it (the person touched the mouse or the keyboard, the stop key, a screen came or went).
use std::sync::Arc;
use std::time::Duration;

use gasho_protocol::{ScreenAction, SenjuPlatform};

use crate::image::Frame;
use crate::keys::{Combo, Key};

/// A screen (a display) as the system has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// Stays the same while it is there (SenjuScreen.id).
    pub id: String,
    pub name: Option<String>,
    pub primary: bool,
    /// Where it is, in the system's coordinates: what input is sent in.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// The system's scale for it (2 on a Retina display), when it has one.
    pub scale: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Why the desktop could not do something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// It waits for the person (a lock screen, a system's question): what to do, for people.
    NeedsHuman(String),
    /// The person touched the mouse or the keyboard meanwhile, or the stop key was pressed.
    Stopped,
    /// This desktop cannot do it.
    Unsupported(String),
    Failed(String),
}

pub type Result<T> = std::result::Result<T, Failure>;

/// What the desktop tells the core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The person used the mouse or the keyboard: the core stops.
    Touched,
    /// The stop key was pressed: by the person (`true`), or by something sending input while gasho-senju does too.
    StopKey { person: bool },
    /// The screens changed (one came, went, or changed its size).
    ScreensChanged,
    /// It waits for the person (`Some`: what to do), or no more (`None`).
    NeedsHuman(Option<String>),
    /// The person stopped gasho-senju some other way than the stop key (on Wayland, by ending the desktop's sharing):
    /// why, for people. It stays stopped until gasho-senju starts again.
    Stop(String),
    /// Something of the desktop's for the record (on Wayland: the stop key the desktop gave, or why it gave none).
    Note(String),
}

/// Where the desktop's part tells the core what happens; it may call this from any thread.
pub type Events = Arc<dyn Fn(Event) + Send + Sync>;

/// What gasho-senju shows the person about itself (the desktop's mark of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Connected, and commands may come.
    Ready,
    /// Doing a command.
    Working,
    /// Its stop switch is on.
    Stopped,
    /// It waits for the person.
    NeedsHuman,
    /// Not connected to the Gasho server.
    Offline,
}

/// A desktop's part. Every method may block; the core calls them one at a time, from a thread of its own.
pub trait Platform: Send + Sync + 'static {
    fn platform(&self) -> SenjuPlatform;

    /// The commands it can do, when it cannot do them all (SenjuInfo.commands).
    fn commands(&self) -> Option<Vec<ScreenAction>> {
        None
    }

    fn displays(&self) -> Result<Vec<Display>>;

    /// The whole of `display`, in its own pixels (which may be more than its size in the system's coordinates).
    fn capture(&self, display: &Display) -> Result<Frame>;

    /// Moves the pointer to `x`, `y` of the system's coordinates.
    fn move_to(&self, x: i32, y: i32) -> Result<()>;

    fn button(&self, button: Button, down: bool) -> Result<()>;

    /// Turns the wheel by notches: down and right are positive.
    fn wheel(&self, dx: i32, dy: i32) -> Result<()>;

    fn key(&self, key: &Key, down: bool) -> Result<()>;

    /// Types `text` where the keyboard's focus is. `stopped` says to give up (the stop switch went on).
    fn type_text(&self, text: &str, stopped: &dyn Fn() -> bool) -> Result<()>;

    /// About how long typing `text` takes: the Gasho server waits 30 seconds for an answer.
    fn typing_time(&self, text: &str) -> Duration;

    /// It waits for the person now: what to do, for people. Asked before each command.
    fn needs_human(&self) -> Option<String> {
        None
    }

    /// Whether it still does, asked every few seconds once `needs_human` said so. It only looks: where `needs_human`
    /// does something to the screen, this does not.
    fn still_needs_human(&self) -> Option<String> {
        self.needs_human()
    }

    /// The key that stops gasho-senju (and starts it again, pressed by the person): commands may not press it.
    fn stop_key(&self) -> Option<Combo> {
        None
    }

    /// Shows the person what gasho-senju is doing.
    fn show(&self, _shown: Shown) {}
}
