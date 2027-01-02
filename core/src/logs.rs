// SPDX-FileCopyrightText: 2027 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Reading the log of gasho-senju's runs (runlog.rs), for the Gasho server, which a person asks for it on another device
//! (`log.get`, 4rtofl/Gasho.Epic#2233), and for `gasho-senju logs`. Gasho.Daemon's `gasho-log` reads it, for the Gasho
//! server in a thread of its own: neither the connection nor the commands wait for it.
//!
//! What is read is the log's own folder, as the environment of this process says, and there only the files that
//! `gasho-log` names: nothing that is asked says where to read. The record of the commands (record.rs) is never given,
//! in whichever folder it is: its files are named otherwise, and a line of it is no line of a log.
//!
//! That the log was asked for is said nowhere, neither in the log nor in the record: each page read would add to what
//! is read.
use std::io;
use std::path::PathBuf;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub use gasho_log::LOGS_ARGS;
use gasho_log::{Level, Line, Page, Pages, Query, Redactor};
use gasho_protocol::{Int, LogLevel, LogLine, LogRefusal, SenjuToHub};

use crate::runlog;

/// What lets each page that a test holds go.
#[cfg(test)]
type Held = std::sync::Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>;

/// Where the log is that the Gasho server may ask for.
#[derive(Clone, Debug)]
pub struct Logs {
    dir: Option<PathBuf>,
    #[cfg(test)]
    held: Option<Held>,
}

impl Logs {
    fn of(dir: Option<PathBuf>) -> Logs {
        Logs {
            dir,
            #[cfg(test)]
            held: None,
        }
    }

    /// The log of this gasho-senju's runs, or none when it keeps none.
    pub fn here() -> Logs {
        Logs::of(runlog::dir())
    }

    pub fn at(dir: impl Into<PathBuf>) -> Logs {
        Logs::of(Some(dir.into()))
    }

    pub fn off() -> Logs {
        Logs::of(None)
    }

    /// Has the thread that reads wait for `held` with each page, as a slow disk would have it.
    #[cfg(test)]
    pub(crate) fn held(self, held: std::sync::mpsc::Receiver<()>) -> Logs {
        Logs {
            held: Some(std::sync::Arc::new(std::sync::Mutex::new(held))),
            ..self
        }
    }

    /// To be read from, without what is known to be a secret by then.
    pub(crate) fn open(self) -> Open {
        let redactor = gasho_log::global().map_or_else(Redactor::new, |l| l.redactor().clone());
        Open {
            pages: self.dir.map(|dir| Pages::new(dir, redactor)),
            #[cfg(test)]
            held: self.held,
        }
    }
}

/// The log, as it is read for the Gasho server.
pub(crate) struct Open {
    /// None: it is off.
    pages: Option<Pages>,
    #[cfg(test)]
    held: Option<Held>,
}

/// `gasho-senju logs`, with what follows that, whether a gasho-senju runs or not. An error: why it failed.
pub fn command(args: &[String]) -> Result<(), String> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    return gasho_log::logs_command(runlog::dir().as_deref(), args);
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = args;
        Err("gasho-senju runs on Linux, Windows and macOS only, for now".into())
    }
}

/// What the Gasho server asks for (the protocol's LogQuery).
pub(crate) struct Wanted {
    pub cursor: Option<String>,
    pub since: Option<Int>,
    pub until: Option<Int>,
    pub level: Option<LogLevel>,
    pub text: Option<String>,
    pub limit: Int,
}

impl Wanted {
    /// What to read; None when it cannot be asked for so.
    fn query(self) -> Option<Query> {
        let min_level = match self.level {
            None => None,
            Some(LogLevel::Error) => Some(Level::Error),
            Some(LogLevel::Warn) => Some(Level::Warn),
            Some(LogLevel::Info) => Some(Level::Info),
            Some(LogLevel::Debug) => Some(Level::Debug),
            Some(LogLevel::Unrecognized) => return None,
        };
        Some(Query {
            since_ms: self.since.map(i64::from),
            until_ms: self.until.map(i64::from),
            min_level,
            ..Query::asked(self.cursor.as_deref(), self.text, self.limit.0)?
        })
    }
}

impl Open {
    /// Has a page be read, and `then` be called with the answer, in the thread that reads. What it gives is the answer
    /// when no page is read.
    pub(crate) fn ask(
        &self,
        request_id: String,
        wanted: Wanted,
        then: impl FnOnce(SenjuToHub) + Send + 'static,
    ) -> Option<SenjuToHub> {
        let Some(q) = wanted.query() else {
            return Some(refused(request_id, LogRefusal::Invalid));
        };
        let Some(pages) = &self.pages else {
            return Some(refused(request_id, LogRefusal::Off));
        };
        let id = request_id.clone();
        #[cfg(test)]
        let held = self.held.clone();
        let taken = pages.ask(q, move |page| {
            #[cfg(test)]
            if let Some(held) = held {
                let _ = held.lock().unwrap().recv();
            }
            then(answer(id, page));
        });
        (!taken).then(|| refused(request_id, LogRefusal::Timeout))
    }
}

/// The answer that no lines are given.
pub(crate) fn refused(request_id: String, reason: LogRefusal) -> SenjuToHub {
    let error = match reason {
        LogRefusal::Invalid => "読むものの指定が正しくありません。",
        LogRefusal::Off => "この gasho-senju は、ログを残さない設定です。",
        LogRefusal::Timeout => "読むのを待っているものが多すぎます。少し待ってから、もう一度お試しください。",
        LogRefusal::Unsupported => {
            "この頼みは、このバージョンの gasho-senju には読めませんでした（知らない欄があります）。"
        }
        _ => "ログのファイルを読めませんでした。",
    };
    SenjuToHub::LogPage {
        request_id,
        lines: Vec::new(),
        cursor: None,
        skipped: None,
        error: Some(error.into()),
        reason: Some(reason),
    }
}

fn answer(request_id: String, page: io::Result<Page>) -> SenjuToHub {
    let Ok(page) = page else {
        return refused(request_id, LogRefusal::Unreadable);
    };
    SenjuToHub::LogPage {
        request_id,
        lines: page.lines.into_iter().filter_map(line).collect(),
        cursor: page.next.map(|next| next.to_string()),
        skipped: (page.skipped > 0).then(|| Int(page.skipped.into())),
        error: None,
        reason: None,
    }
}

fn line(l: Line) -> Option<LogLine> {
    Some(LogLine {
        at: Int(l.at_ms()?),
        level: match l.level {
            Level::Error => LogLevel::Error,
            Level::Warn => LogLevel::Warn,
            Level::Info => LogLevel::Info,
            Level::Debug => LogLevel::Debug,
        },
        source: Some(l.from),
        text: l.text,
    })
}
