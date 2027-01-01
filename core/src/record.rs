// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The record of gasho-senju: each command it was sent and what it answered, and what happened to it (connected, the
//! stop switch, the person). One JSON object a line. Images are not kept: an answer's image is recorded by its size. Nor is
//! what was typed: a text is recorded by how many characters it has, and [`scrub_typed`] has the records of the versions
//! before, which kept it, be the same (4rtofl/Gasho.Epic#2232).
//!
//! Whoever writes to a record, starts it again or rewrites it holds the lock of `<name>.lock` beside it meanwhile.
use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use gasho_protocol::{ScreenCommand, ScreenResult, ScreenSession};
use serde_json::{Value, json};

/// The file grows to this, then is kept as `<name>.1` and started again.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// How many times a record is read again when it grew while it was rewritten (a gasho-senju of a version before, which
/// knows no lock, writes to it).
const SCRUB_TRIES: usize = 3;

pub struct Record {
    /// Where it is kept (Windows' menu turns the record on and off).
    path: Mutex<Option<PathBuf>>,
}

/// Where the record is kept: GASHO_SENJU_LOG, else $XDG_STATE_HOME/gasho/senju.jsonl (~/.local/state), and
/// %LOCALAPPDATA%\gasho\senju.jsonl on Windows.
pub fn default_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GASHO_SENJU_LOG") {
        return Some(PathBuf::from(p));
    }
    if cfg!(windows) {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        return Some(local.join("gasho").join("senju.jsonl"));
    }
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state")))?;
    Some(state.join("gasho").join("senju.jsonl"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `path` with `end` after its name.
fn beside(path: &Path, end: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(end);
    p.into()
}

/// Opens a file as `o` says; one it makes is its owner's only.
fn open(o: &mut OpenOptions, path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    o.mode(0o600);
    o.open(path)
}

/// The turn at a record, among the gasho-senju that keep it there: until it is dropped.
struct Turn(#[allow(dead_code)] Option<File>);

impl Turn {
    /// Waits for the turn: the others hold it while they write a line, or rewrite the file once. Where there is no lock
    /// to take (a file system without them, a record that is no file), it goes on without.
    fn take(path: &Path) -> Turn {
        if fs::metadata(path).is_ok_and(|m| !m.is_file()) {
            return Turn(None);
        }
        // Open to write, not only to append: Windows locks no file else.
        let lock = open(
            OpenOptions::new().create(true).read(true).write(true).truncate(false),
            &beside(path, ".lock"),
        )
        .ok()
        .filter(|f| f.lock().is_ok());
        Turn(lock)
    }
}

fn append(path: &Path, line: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        let mut d = fs::DirBuilder::new();
        d.recursive(true);
        #[cfg(unix)]
        d.mode(0o700);
        d.create(dir)?;
    }
    let _turn = Turn::take(path);
    if fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > MAX_BYTES) {
        let _ = fs::rename(path, beside(path, ".1"));
    }
    open(OpenOptions::new().create(true).append(true), path)?.write_all(line.as_bytes())
}

/// Has a command that types be recorded by how many characters it types: whether it was one with its text.
fn without_typed(command: &mut Value) -> bool {
    let Some(c) = command
        .as_object_mut()
        .filter(|c| c.get("type") == Some(&json!("type_text")))
    else {
        return false;
    };
    let Some(chars) = c.get("text").and_then(Value::as_str).map(|t| t.chars().count()) else {
        return false;
    };
    c.remove("text");
    c.insert("textChars".into(), json!(chars));
    true
}

/// A line of a record without the text typed, when it has one.
fn scrubbed(line: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(line).ok().filter(|l| l.contains("\"type_text\""))?;
    let mut v: Value = serde_json::from_str(line).ok()?;
    if v["kind"] != "command" || !without_typed(v.get_mut("command")?) {
        return None;
    }
    Some(v.to_string() + &line[line.trim_end().len()..])
}

/// Has the record at `path` and the one before it (`<name>.1`), as the versions before kept them, hold how many
/// characters were typed in place of what was typed: how many lines changed. Every other line stays as it is. Done
/// again on a record that has none, it writes nothing; stopped half way, the record is as it was.
pub fn scrub_typed(path: &Path) -> io::Result<usize> {
    scrub_typed_with(path, &mut |_| {})
}

/// [`scrub_typed`], which calls `written` when a file's new one is written, and not in its place yet.
fn scrub_typed_with(path: &Path, written: &mut dyn FnMut(&Path)) -> io::Result<usize> {
    let kept = [path.to_path_buf(), beside(path, ".1")];
    let is_file = |p: &PathBuf| fs::metadata(p).is_ok_and(|m| m.is_file());
    if !kept.iter().any(is_file) {
        return Ok(0);
    }
    let _turn = Turn::take(path);
    let mut changed = Ok(0);
    for p in kept.iter().filter(|p| is_file(p)) {
        // Where a link leads: the link stays one.
        let done = fs::canonicalize(p).and_then(|p| scrub_file(&p, written));
        changed = match (changed, done) {
            (Ok(a), Ok(b)) => Ok(a + b),
            (Err(e), _) | (_, Err(e)) => Err(e),
        };
    }
    changed
}

/// The new files of `path` that a gasho-senju left when it was stopped half way.
fn take_away_left(path: &Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let start = format!("{name}.scrub.");
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name();
        if n.to_str().is_some_and(|n| n.starts_with(&start) && n.ends_with(".tmp")) {
            let _ = fs::remove_file(e.path());
        }
    }
}

fn scrub_file(path: &Path, written: &mut dyn FnMut(&Path)) -> io::Result<usize> {
    take_away_left(path);
    for n in 0..SCRUB_TRIES {
        let old = fs::read(path)?;
        let mut changed = 0;
        let mut new = Vec::with_capacity(old.len());
        for line in old.split_inclusive(|b| *b == b'\n') {
            let line = match scrubbed(line) {
                Some(l) => {
                    changed += 1;
                    Cow::Owned(l.into_bytes())
                }
                None => Cow::Borrowed(line),
            };
            new.extend_from_slice(&line);
        }
        if changed == 0 {
            return Ok(0);
        }
        let to = beside(path, &format!(".scrub.{}-{}-{n}.tmp", std::process::id(), now_ms()));
        let put = (|| {
            let mut f = open(OpenOptions::new().create_new(true).write(true), &to)?;
            f.write_all(&new)?;
            f.sync_all()?;
            drop(f);
            written(path);
            if fs::metadata(path)?.len() != old.len() as u64 {
                return Ok(false);
            }
            fs::rename(&to, path)?;
            Ok(true)
        })();
        match put {
            Ok(true) => return Ok(changed),
            Ok(false) => {
                let _ = fs::remove_file(&to);
            }
            Err(e) => {
                let _ = fs::remove_file(&to);
                return Err(e);
            }
        }
    }
    Err(io::Error::other("another gasho-senju has written to it all the while"))
}

/// `result` as recorded: its image by its size, not its data.
pub fn without_image(result: &ScreenResult) -> Value {
    let mut v = serde_json::to_value(result).unwrap_or(Value::Null);
    if let Some(image) = v.get_mut("image").and_then(Value::as_object_mut)
        && let Some(data) = image.remove("data")
    {
        let len = data.as_str().map_or(0, str::len);
        image.insert("base64Bytes".into(), json!(len));
    }
    v
}

impl Record {
    /// Keeps nothing.
    pub fn none() -> Record {
        Record { path: Mutex::new(None) }
    }

    pub fn at(path: PathBuf) -> Record {
        Record {
            path: Mutex::new(Some(path)),
        }
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Option<PathBuf>> {
        self.path.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.kept().clone()
    }

    /// Keeps the record from now on in `path`, or nowhere.
    pub fn set_path(&self, path: Option<PathBuf>) {
        *self.kept() = path;
    }

    fn write(&self, mut line: Value) {
        let kept = self.kept();
        let Some(path) = &*kept else { return };
        line["at"] = json!(now_ms());
        if let Err(e) = append(path, &format!("{line}\n")) {
            eprintln!("gasho-senju: cannot keep the record in {}: {e}", path.display());
        }
    }

    /// A command and its answer.
    pub fn command(&self, request_id: &str, session: &ScreenSession, command: &ScreenCommand, result: &ScreenResult) {
        // A command of a type this version does not know cannot be written as it came: its type is not known either.
        let mut command = serde_json::to_value(command).unwrap_or_else(|_| json!({ "type": null }));
        without_typed(&mut command);
        self.write(json!({
            "kind": "command",
            "requestId": request_id,
            "session": session,
            "command": command,
            "result": without_image(result),
        }));
    }

    /// A command that did not read: its raw text is not kept (it may be long), only why.
    pub fn unreadable(&self, request_id: &str, why: &str) {
        self.write(json!({ "kind": "unreadable", "requestId": request_id, "why": why }));
    }

    /// Something that happened: connected, stopped, the person touched, …
    pub fn event(&self, what: &str, detail: Option<&str>) {
        let mut line = json!({ "kind": "event", "event": what });
        if let Some(d) = detail {
            line["detail"] = json!(d);
        }
        self.write(line);
    }
}

#[cfg(test)]
mod tests;
