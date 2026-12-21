// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The common core of gasho-senju (4rtofl/Gasho.Epic#782): what it does the same on every desktop. It connects to the
//! Gasho server only (it opens no port of its own), takes the commands of sessions' screen tools from it, has the
//! desktop's part ([`platform::Platform`]) do them, and answers with a screenshot and some text. Its stop switch and
//! the state of waiting for the person refuse every command.
pub mod credentials;
pub mod hub;
pub mod image;
pub mod keys;
pub mod message;
pub mod platform;
pub mod record;
// A refused command is answered as any other: its `Err` is the answer (ScreenResult) itself, made once a command.
#[allow(clippy::result_large_err)]
pub mod senju;

pub use gasho_protocol as protocol;
// 試し（戻す）：共通の芯からデスクトップの部品への禁じた依存
#[allow(unused_imports)]
use gasho_senju_x11::keysym;

/// The version gasho-senju tells the Gasho server (hello's `senjuVersion`): the Gasho server sends it only the fields
/// this version knows.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
