// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! What a start of gasho-senju does with its files, on every machine and without a desktop (it has no registration, so
//! it ends before it opens one): it starts the log of the run, and the old record of commands keeps no typed text. The
//! folders are the test's own.
use std::path::Path;
use std::process::{Output, Stdio};

use serde_json::{Value, json};

/// `gasho-senju run`, which ends as it has no registration.
fn start(dir: &Path, args: &[&str]) -> Output {
    let out = gasho_senju_testhub::senju(env!("CARGO_BIN_EXE_gasho-senju"), &dir.join("senju.json"))
        .arg("run")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("not found"), "{said}");
    out
}

#[test]
fn a_start_is_in_the_log_with_its_time_its_level_and_its_version_and_why_it_ended() {
    let dir = tempfile::tempdir().unwrap();
    start(dir.path(), &[]);
    start(dir.path(), &[]);
    let lines = gasho_senju_testhub::runlog(&dir.path().join("runlog"));
    let started = format!("gasho-senju {} started (pid ", gasho_senju_core::VERSION);
    assert_eq!(lines.len(), 4, "{lines:?}");
    for run in lines.chunks(2) {
        assert!(run[0]["text"].as_str().unwrap().starts_with(&started), "{run:?}");
        assert_eq!(run[0]["level"], "info");
        let at = run[0]["at"].as_str().unwrap();
        assert!(at.len() == 24 && at.starts_with("20") && at.ends_with('Z'), "{at}");
        assert_eq!(run[1]["level"], "error");
        assert!(run[1]["text"].as_str().unwrap().contains("not found"), "{run:?}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("runlog")), 0o700);
        for f in std::fs::read_dir(dir.path().join("runlog")).unwrap() {
            assert_eq!(mode(&f.unwrap().path()), 0o600);
        }
    }
}

#[test]
fn a_log_that_cannot_be_written_changes_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("runlog"), "no folder").unwrap();
    start(dir.path(), &[]);
    assert_eq!(std::fs::read(dir.path().join("runlog")).unwrap(), b"no folder");
}

#[test]
fn a_start_takes_the_typed_texts_out_of_the_old_records_even_with_the_record_off() {
    for args in [&[][..], &["--no-log"]] {
        let dir = tempfile::tempdir().unwrap();
        let other = r#"{"kind":"event", "event":"connected"}"#;
        for name in ["senju.jsonl", "senju.jsonl.1"] {
            let typed = json!({ "kind": "command", "command": { "type": "type_text", "text": "ひみつ" } });
            std::fs::write(dir.path().join(name), format!("{typed}\n{other}\n")).unwrap();
        }
        start(dir.path(), args);
        for name in ["senju.jsonl", "senju.jsonl.1"] {
            let text = std::fs::read_to_string(dir.path().join(name)).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            let first: Value = serde_json::from_str(lines[0]).unwrap();
            assert_eq!(
                first["command"],
                json!({ "type": "type_text", "textChars": 3 }),
                "{args:?}"
            );
            assert_eq!(lines[1..], [other], "{args:?}");
        }
    }
}

/// What gasho-senju kept where nothing else was said, before the person had it keep the record elsewhere.
#[test]
fn a_start_with_the_record_elsewhere_rewrites_the_one_in_the_usual_place_too() {
    let dir = tempfile::tempdir().unwrap();
    let typed = json!({ "kind": "command", "command": { "type": "type_text", "text": "ひみつ" } });
    let usual = dir.path().join("state").join("gasho");
    std::fs::create_dir_all(&usual).unwrap();
    let elsewhere = dir.path().join("elsewhere.jsonl");
    let records = [
        usual.join("senju.jsonl"),
        usual.join("senju.jsonl.1"),
        dir.path().join("senju.jsonl"),
        elsewhere.clone(),
    ];
    for r in &records {
        std::fs::write(r, format!("{typed}\n")).unwrap();
    }
    start(dir.path(), &["--log", elsewhere.to_str().unwrap()]);
    for r in &records {
        let text = std::fs::read_to_string(r).unwrap();
        let line: Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(
            line["command"],
            json!({ "type": "type_text", "textChars": 3 }),
            "{}",
            r.display()
        );
    }
}

/// On macOS, an update opens the new gasho-senju while the one before still runs, which keeps its record's file open
/// and writes on to it: that file is not replaced until nobody has it. Another record kept open is no matter.
#[cfg(target_os = "macos")]
#[test]
fn a_record_that_another_program_has_open_waits_and_the_others_do_not() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let typed =
        |text: &str| json!({ "kind": "command", "command": { "type": "type_text", "text": text } }).to_string() + "\n";
    let held = dir.path().join("senju.jsonl");
    let free = dir.path().join("free.jsonl");
    for r in [&held, &free] {
        std::fs::write(r, typed("ひみつ")).unwrap();
    }
    // As the versions before have it: open for as long as they run.
    let mut old = std::fs::OpenOptions::new().append(true).open(&held).unwrap();
    start(dir.path(), &["--log", free.to_str().unwrap()]);
    assert!(!std::fs::read_to_string(&free).unwrap().contains("ひみつ"));
    assert_eq!(std::fs::read_to_string(&held).unwrap(), typed("ひみつ"));
    let lines = gasho_senju_testhub::runlog(&dir.path().join("runlog"));
    let told = lines
        .iter()
        .filter(|l| l["level"] == "warn" && l["text"].as_str().unwrap().contains("could not be confirmed"));
    assert_eq!(told.count(), 1, "{lines:?}");

    old.write_all(typed("あとの文").as_bytes()).unwrap();
    drop(old);
    start(dir.path(), &[]);
    let text = std::fs::read_to_string(&held).unwrap();
    assert!(!text.contains("ひみつ") && !text.contains("あとの文"), "{text}");
    assert_eq!(text.matches("textChars").count(), 2, "{text}");
}

/// Whether anyone has the record open cannot be told without all of its files: it waits for the next start.
#[cfg(unix)]
#[test]
fn a_record_that_cannot_be_looked_at_stays_and_is_told_of() {
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("senju.jsonl");
    let typed = json!({ "kind": "command", "command": { "type": "type_text", "text": "ひみつ" } }).to_string() + "\n";
    std::fs::write(&record, &typed).unwrap();
    // A link that leads to itself.
    let older = dir.path().join("senju.jsonl.1");
    std::os::unix::fs::symlink(&older, &older).unwrap();
    start(dir.path(), &[]);
    assert_eq!(std::fs::read_to_string(&record).unwrap(), typed);
    let lines = gasho_senju_testhub::runlog(&dir.path().join("runlog"));
    let told = lines
        .iter()
        .filter(|l| l["level"] == "warn" && l["text"].as_str().unwrap().contains("until the next start"));
    assert_eq!(told.count(), 1, "{lines:?}");
}
