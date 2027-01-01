// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The record of gasho-senju: each command it was sent and what it answered, and what happened to it (connected, the
//! stop switch, the person). One JSON object a line. Images are not kept: an answer's image is recorded by its size. Nor is
//! what was typed: a text is recorded by how many characters it has, and [`scrub_typed`] has the records of the versions
//! before, which kept it, be the same (4rtofl/Gasho.Epic#2232).
//!
//! Whoever writes to a record, starts it again or rewrites it holds the lock of `<name>.lock` beside it meanwhile. Where
//! that lock cannot be taken, lines are added all the same, and nothing else is done: another one's line could be lost.
use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// It was said that the lock cannot be taken.
    unlocked: AtomicBool,
}

/// Where the record is kept: GASHO_SENJU_LOG, else $XDG_STATE_HOME/gasho/senju.jsonl (~/.local/state), and
/// %LOCALAPPDATA%\gasho\senju.jsonl on Windows.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("GASHO_SENJU_LOG")
        .map(PathBuf::from)
        .or_else(usual_path)
}

/// Where the record is kept when nothing says otherwise.
fn usual_path() -> Option<PathBuf> {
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

/// Every place a start of gasho-senju rewrites a record in: where it is kept now (`log`: the arguments' `--log`), and
/// where it was before the person said another place.
pub fn places(log: Option<PathBuf>) -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    for p in [log, default_path(), usual_path()].into_iter().flatten() {
        if !places.contains(&p) {
            places.push(p);
        }
    }
    places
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
    /// Waits for the turn: the others hold it while they write a line, or rewrite the file once. A record that is no
    /// file (/dev/null) has no turns. An error: the lock cannot be taken (its file cannot be made or written, or the file
    /// system has none).
    fn take(path: &Path) -> io::Result<Turn> {
        if fs::metadata(path).is_ok_and(|m| !m.is_file()) {
            return Ok(Turn(None));
        }
        // Open to write, not only to append: Windows locks no file else.
        let lock = open(
            OpenOptions::new().create(true).read(true).write(true).truncate(false),
            &beside(path, ".lock"),
        )?;
        lock.lock()?;
        Ok(Turn(Some(lock)))
    }
}

/// Whether the file at `path` ends within a line: gasho-senju was ended while it wrote one.
fn ends_within_a_line(path: &Path) -> bool {
    let last = || -> io::Result<u8> {
        let mut f = File::open(path)?;
        f.seek(SeekFrom::End(-1))?;
        let mut last = [0u8];
        f.read_exact(&mut last).map(|()| last[0])
    };
    last().is_ok_and(|b| b != b'\n')
}

/// Adds `line` to the record at `path`. Gives why the lock could not be taken, if it was added without.
fn append(path: &Path, line: &str) -> io::Result<Option<io::Error>> {
    if let Some(dir) = path.parent() {
        let mut d = fs::DirBuilder::new();
        d.recursive(true);
        #[cfg(unix)]
        d.mode(0o700);
        d.create(dir)?;
    }
    let turn = Turn::take(path);
    let is_file = |m: &fs::Metadata| m.is_file();
    if turn.is_ok()
        && fs::metadata(path)
            .ok()
            .filter(is_file)
            .is_some_and(|m| m.len() > MAX_BYTES)
    {
        let _ = fs::rename(path, beside(path, ".1"));
    }
    let torn = fs::metadata(path).ok().filter(is_file).is_some() && ends_within_a_line(path);
    let text = if torn {
        Cow::Owned(format!("\n{line}"))
    } else {
        Cow::Borrowed(line)
    };
    open(OpenOptions::new().create(true).append(true), path)?.write_all(text.as_bytes())?;
    Ok(turn.err())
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

/// Where the JSON string that starts at `at` ends (after its closing quote), or the line does.
fn string_end(line: &[u8], at: usize) -> usize {
    let mut i = at + 1;
    while i < line.len() {
        match line[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    line.len()
}

/// Where the JSON value that starts at `at` ends, or the line does.
fn value_end(line: &[u8], at: usize) -> usize {
    let (mut i, mut depth) = (at, 0usize);
    while i < line.len() {
        match line[i] {
            b'"' => {
                i = string_end(line, i);
                continue;
            }
            b'{' | b'[' => depth += 1,
            b',' | b'}' | b']' if depth == 0 => return i,
            b'}' | b']' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    line.len()
}

/// Where the blanks of JSON that start at `at` end.
fn blank_end(line: &[u8], at: usize) -> usize {
    let blank = |b: &&u8| b" \t\r\n".contains(b);
    at + line[at.min(line.len())..].iter().take_while(blank).count()
}

/// The members right in the JSON object that starts at `at`, as far as the line goes: each key, and where its value starts
/// and ends.
fn members(line: &[u8], at: usize) -> Vec<(String, usize, usize)> {
    let after = |at: usize, what: u8| (line.get(at) == Some(&what)).then(|| blank_end(line, at + 1));
    let mut members = Vec::new();
    let mut next = after(at, b'{');
    while let Some(key) = next.filter(|at| line.get(*at) == Some(&b'"')) {
        let key_end = string_end(line, key);
        let Some(value) = after(blank_end(line, key_end), b':') else {
            break;
        };
        let end = value_end(line, value);
        members.push((
            serde_json::from_slice(&line[key..key_end]).unwrap_or_default(),
            value,
            end,
        ));
        next = after(end, b',');
    }
    members
}

/// Where what was typed starts in a line that does not read, as it may be cut anywhere: the `text` of its `command`,
/// unless that says another type. Its type need not be there: on Linux and macOS, it comes after the text. A line may
/// have run into one that was cut: each starts as gasho-senju writes them (a `"` within a string has a `\` before it).
fn typed_at(line: &[u8]) -> Option<usize> {
    let starts = (0..line.len()).filter(|i| {
        let rest = &line[*i..];
        *i == 0 || rest.starts_with(b"{\"at\":") || rest.starts_with(b"{\"kind\":")
    });
    starts
        .flat_map(|at| members(line, at))
        .filter(|(key, ..)| key == "command")
        .find_map(|(_, at, _)| {
            let command = members(line, at);
            let of = |name: &str| command.iter().find(|(key, ..)| key == name);
            let (_, text, _) = of("text")?;
            let kind = of("type").and_then(|(_, at, end)| serde_json::from_slice::<String>(&line[*at..*end]).ok());
            kind.is_none_or(|k| k == "type_text").then_some(*text)
        })
}

/// A line of a record without the text typed, when it has one. One that does not read (gasho-senju was ended while it
/// wrote it) ends where the text started.
fn scrubbed(line: &[u8]) -> Option<Vec<u8>> {
    let end = line.iter().rposition(|b| !b"\r\n".contains(b)).map_or(0, |i| i + 1);
    let (line, end) = line.split_at(end);
    if let Ok(mut v) = serde_json::from_slice::<Value>(line) {
        if v["kind"] != "command" || !without_typed(v.get_mut("command")?) {
            return None;
        }
        return Some([v.to_string().as_bytes(), end].concat());
    }
    let typed = typed_at(line)?;
    (typed < line.len()).then(|| [&line[..typed], end].concat())
}

/// The steps of rewriting a file, for the tests to stop it at: the new one is written; it is on the disk, and not in
/// its place yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Written,
    Synced,
}

type At<'a> = &'a mut dyn FnMut(Step, &Path) -> io::Result<()>;

/// The files of the record at `path`: it and the one before it (`<name>.1`), without those that are not there. An error:
/// one cannot be looked at.
pub fn files(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for p in [path.to_path_buf(), beside(path, ".1")] {
        match fs::metadata(&p) {
            Ok(m) if m.is_file() => files.push(p),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", p.display()))),
        }
    }
    Ok(files)
}

/// Has the record at `path` and the one before it (`<name>.1`), as the versions before kept them, hold how many
/// characters were typed in place of what was typed: how many lines changed. Every other line stays as it is. Done
/// again on a record that has none, it writes nothing; stopped half way, or without the lock, the record is as it was.
pub fn scrub_typed(path: &Path) -> io::Result<usize> {
    scrub_typed_with(path, &mut |_, _| Ok(()))
}

/// [`scrub_typed`], which calls `step` at each step of a file.
fn scrub_typed_with(path: &Path, step: At) -> io::Result<usize> {
    if files(path)?.is_empty() {
        return Ok(0);
    }
    let _turn = Turn::take(path)?;
    let mut changed = Ok(0);
    for p in files(path)? {
        // Where a link leads: the link stays one.
        let done = fs::canonicalize(p).and_then(|p| scrub_file(&p, step));
        changed = match (changed, done) {
            (Ok(a), Ok(b)) => Ok(a + b),
            (Err(e), _) | (_, Err(e)) => Err(e),
        };
    }
    changed
}

/// The name of the `n`th new file of the record `name`.
fn new_name(name: &OsStr, n: usize) -> OsString {
    let mut new = name.to_owned();
    new.push(format!(".scrub.{}-{}-{n}.tmp", std::process::id(), now_ms()));
    new
}

/// Whether `file` is a name that [`new_name`] gives for `name`.
fn is_new_name(file: &OsStr, name: &OsStr) -> bool {
    let numbers = file
        .as_encoded_bytes()
        .strip_prefix(name.as_encoded_bytes())
        .and_then(|f| f.strip_prefix(b".scrub."))
        .and_then(|f| f.strip_suffix(b".tmp"));
    numbers.is_some_and(|f| {
        let parts: Vec<&[u8]> = f.split(|b| *b == b'-').collect();
        parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.iter().all(u8::is_ascii_digit))
    })
}

/// The new files of the record `name` in `dir` that a gasho-senju left when it was stopped half way. Only in turn: none
/// is being written then.
fn take_away_left(dir: &Path, name: &OsStr) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if is_new_name(&e.file_name(), name) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Rewrites the record at `path`, in turn.
fn scrub_file(path: &Path, step: At) -> io::Result<usize> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::ErrorKind::InvalidFilename.into());
    };
    take_away_left(dir, name);
    for n in 0..SCRUB_TRIES {
        let old = fs::read(path)?;
        let mut changed = 0;
        let mut new = Vec::with_capacity(old.len());
        for line in old.split_inclusive(|b| *b == b'\n') {
            let line = match scrubbed(line) {
                Some(l) => {
                    changed += 1;
                    Cow::Owned(l)
                }
                None => Cow::Borrowed(line),
            };
            new.extend_from_slice(&line);
        }
        if changed == 0 {
            return Ok(0);
        }
        let to = dir.join(new_name(name, n));
        // Made here, or left alone.
        let file = open(OpenOptions::new().create_new(true).write(true), &to)?;
        let put = put_in_place(file, &new, &to, path, old.len() as u64, step);
        if !matches!(put, Ok(true)) {
            let _ = fs::remove_file(&to);
        }
        if put? {
            return Ok(changed);
        }
    }
    Err(io::Error::other("another gasho-senju has written to it all the while"))
}

/// Writes `new` to `file`, which is at `to`, and puts it in the place of `path`: not when that is no longer `len` long.
fn put_in_place(mut file: File, new: &[u8], to: &Path, path: &Path, len: u64, step: At) -> io::Result<bool> {
    file.write_all(new)?;
    step(Step::Written, path)?;
    file.sync_all()?;
    drop(file);
    step(Step::Synced, path)?;
    if fs::metadata(path)?.len() != len {
        return Ok(false);
    }
    fs::rename(to, path)?;
    Ok(true)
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
        Record {
            path: Mutex::new(None),
            unlocked: AtomicBool::new(false),
        }
    }

    pub fn at(path: PathBuf) -> Record {
        Record {
            path: Mutex::new(Some(path)),
            unlocked: AtomicBool::new(false),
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
        match append(path, &format!("{line}\n")) {
            Ok(None) => {}
            Ok(Some(e)) => {
                if !self.unlocked.swap(true, Ordering::SeqCst) {
                    crate::log_warn!(
                        "the lock of the record {} cannot be taken ({e}): lines are added to it, and it is not started again when it grows",
                        path.display()
                    );
                }
            }
            Err(e) => crate::log_warn!("cannot keep the record in {}: {e}", path.display()),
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
