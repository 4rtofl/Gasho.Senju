// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The record of gasho-senju: each command it was sent and what it answered, and what happened to it (connected, the
//! stop switch, the person). One JSON object a line. Images are not kept: an answer's image is recorded by its size.
use std::fs::{self, File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use gasho_protocol::{ScreenCommand, ScreenResult, ScreenSession};
use serde_json::{Value, json};

/// The file grows to this, then is kept as `<name>.1` and started again.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub struct Record {
    /// Where it is kept, and the file open there: changed together (Windows' menu turns the record on and off).
    file: Mutex<(Option<PathBuf>, Option<File>)>,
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

fn open(path: &Path) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        let mut d = fs::DirBuilder::new();
        d.recursive(true);
        #[cfg(unix)]
        d.mode(0o700);
        d.create(dir)?;
    }
    let mut o = OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    o.mode(0o600);
    o.open(path)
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
            file: Mutex::new((None, None)),
        }
    }

    pub fn at(path: PathBuf) -> Record {
        Record {
            file: Mutex::new((Some(path), None)),
        }
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, (Option<PathBuf>, Option<File>)> {
        self.file.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.kept().0.clone()
    }

    /// Keeps the record from now on in `path`, or nowhere.
    pub fn set_path(&self, path: Option<PathBuf>) {
        *self.kept() = (path, None);
    }

    fn write(&self, mut line: Value) {
        let mut kept = self.kept();
        let (Some(path), file) = &mut *kept else { return };
        line["at"] = json!(now_ms());
        let mut text = line.to_string();
        text.push('\n');
        if file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .is_some_and(|m| m.len() > MAX_BYTES)
        {
            *file = None;
            let mut old = path.clone().into_os_string();
            old.push(".1");
            let _ = fs::rename(&*path, old);
        }
        if file.is_none() {
            match open(path) {
                Ok(f) => *file = Some(f),
                Err(e) => {
                    eprintln!("gasho-senju: cannot keep the record in {}: {e}", path.display());
                    return;
                }
            }
        }
        if let Some(f) = file.as_mut()
            && f.write_all(text.as_bytes()).is_err()
        {
            *file = None;
        }
    }

    /// A command and its answer.
    pub fn command(&self, request_id: &str, session: &ScreenSession, command: &ScreenCommand, result: &ScreenResult) {
        // A command of a type this version does not know cannot be written as it came: its type is not known either.
        let command = serde_json::to_value(command).unwrap_or_else(|_| json!({ "type": null }));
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
mod tests {
    use super::*;
    use gasho_protocol::ScreenImage;

    #[test]
    fn answers_are_kept_without_their_images() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("senju.jsonl");
        let r = Record::at(path.clone());
        let session = ScreenSession {
            machine: "m".into(),
            session_id: "s".into(),
            name: None,
        };
        let result = ScreenResult {
            image: Some(ScreenImage {
                mime: "image/png".into(),
                data: "AAAA".repeat(100),
                width: 10.into(),
                height: 10.into(),
                screen: None,
            }),
            text: Some("ok".into()),
            refused: None,
        };
        r.command("r1", &session, &ScreenCommand::Screenshot { screen: None }, &result);
        r.event("stopped", Some("the person touched"));
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["requestId"], "r1");
        assert_eq!(lines[0]["command"]["type"], "screenshot");
        assert_eq!(lines[0]["result"]["image"]["base64Bytes"], 400);
        assert!(lines[0]["result"]["image"].get("data").is_none());
        assert!(!text.contains("AAAA"));
        assert_eq!(lines[1]["event"], "stopped");
        // Turned off, it keeps nothing; turned on again elsewhere, it keeps there.
        r.set_path(None);
        r.event("unseen", None);
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 2);
        let other = dir.path().join("other.jsonl");
        r.set_path(Some(other.clone()));
        assert_eq!(r.path(), Some(other.clone()));
        r.event("seen", None);
        assert!(fs::read_to_string(&other).unwrap().contains("\"seen\""));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
