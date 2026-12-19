// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! What the icon's menu changes, kept for the next start (4rtofl/Gasho.Epic#1087): `%APPDATA%\gasho\senju-settings.json`
//! (beside the registration; GASHO_SENJU_SETTINGS says otherwise). The registration's file is not used for it: the
//! Gasho server's move rewrites that one as a registration only. A setting the file lacks is its default, and what this
//! version does not know is kept as it was.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// As `--stop-key` takes it ("ctrl+alt+shift+s"); none: the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_key: Option<String>,
    /// The state's colour on the icon (`--no-mark`: off).
    pub mark: bool,
    /// The person's touch stops gasho-senju (`--no-touch-stop`: off).
    pub touch_stop: bool,
    /// The record is kept (`--no-log`: off), where GASHO_SENJU_LOG or the default says.
    pub log: bool,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            stop_key: None,
            mark: true,
            touch_stop: true,
            log: true,
            other: Map::new(),
        }
    }
}

/// GASHO_SENJU_SETTINGS, else `senju-settings.json` in the registration's folder (`%APPDATA%\gasho`).
pub fn path(registration: &Path) -> PathBuf {
    if let Some(p) = std::env::var_os("GASHO_SENJU_SETTINGS") {
        return PathBuf::from(p);
    }
    registration.parent().map_or_else(
        || PathBuf::from("senju-settings.json"),
        |d| d.join("senju-settings.json"),
    )
}

/// The settings in `file`: the defaults when it is not there. A file that does not read is an error (it is not
/// written over unseen).
pub fn load(file: &Path) -> Result<Settings, String> {
    match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// Writes `s` into `file` (through a file beside it, so that a crash leaves the old one).
pub fn save(file: &Path, s: &Settings) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", file.display());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    let mut text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    text.push('\n');
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, text).map_err(err)?;
    std::fs::rename(&tmp, file).map_err(err)
}

/// Reads the file, changes it by `f`, and writes it: what the menu changed, and the rest as the file has it.
pub fn update(file: &Path, f: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
    let mut s = load(file)?;
    f(&mut s);
    save(file, &s)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_kept_and_what_is_not_known_stays() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("gasho").join("senju-settings.json");
        assert_eq!(load(&file).unwrap(), Settings::default());

        let s = update(&file, |s| {
            s.mark = false;
            s.stop_key = Some("ctrl+alt+k".into());
        })
        .unwrap();
        assert!(!s.mark && s.touch_stop && s.log);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["mark"], false);
        assert_eq!(v["stopKey"], "ctrl+alt+k");
        assert_eq!(v["touchStop"], true);

        // A later version's setting, and one the file lacks.
        std::fs::write(&file, r#"{"mark":false,"future":{"x":1}}"#).unwrap();
        let s = update(&file, |s| s.log = false).unwrap();
        assert!(!s.mark && s.touch_stop && !s.log && s.stop_key.is_none());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["future"]["x"], 1);
        assert!(v.get("stopKey").is_none());

        // A file that does not read is not written over.
        std::fs::write(&file, "{ not json").unwrap();
        assert!(load(&file).is_err());
        assert!(update(&file, |s| s.mark = true).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
    }

    #[test]
    fn the_file_is_beside_the_registration() {
        // GASHO_SENJU_SETTINGS is not set in the tests' environment.
        if std::env::var_os("GASHO_SENJU_SETTINGS").is_none() {
            assert_eq!(
                path(Path::new(r"C:\Users\p\AppData\Roaming\gasho\senju.json")),
                PathBuf::from(r"C:\Users\p\AppData\Roaming\gasho\senju-settings.json")
            );
        }
    }
}
