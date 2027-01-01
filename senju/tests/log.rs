// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! What a start of gasho-senju does with its files, on every machine and without a desktop (it has no registration, so
//! it ends before it opens one): the old record of commands keeps no typed text. The folders are the test's own.
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

/// `gasho-senju run`, which ends as it has no registration.
fn start(dir: &Path, args: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_gasho-senju"))
        .arg("run")
        .args(args)
        .env("GASHO_SENJU_CONFIG", dir.join("senju.json"))
        .env("GASHO_SENJU_LOG", dir.join("senju.jsonl"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("not found"), "{said}");
    out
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
