// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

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

const TYPED: &str = "ひみつ pass-word \u{1F511}";

fn session() -> ScreenSession {
    ScreenSession {
        machine: "m".into(),
        session_id: "s".into(),
        name: None,
    }
}

fn answer(text: &str) -> ScreenResult {
    ScreenResult {
        image: None,
        text: Some(text.into()),
        refused: None,
    }
}

fn typed_command() -> ScreenCommand {
    serde_json::from_value(json!({ "type": "type_text", "text": TYPED, "screenshot": false })).unwrap()
}

/// A line of a record as the versions before kept it, with the text typed.
fn old_line(request_id: &str, text: &str) -> String {
    json!({
        "at": 1_798_761_600_123u64,
        "kind": "command",
        "requestId": request_id,
        "session": { "machine": "m", "sessionId": "s" },
        "command": { "type": "type_text", "text": text },
        "result": { "text": "打ちました。" },
    })
    .to_string()
        + "\n"
}

/// Lines of a record that say nothing typed: each stays as it is to the byte, one that does not read too.
const OTHERS: &str = concat!(
    r#"{"at":1, "kind":"event",  "event":"connected","detail":"type_text"}"#,
    "\n",
    r#"{"kind":"command","at":2,"command":{"y":2,"x":1,"type":"click"},"result":{"text":"押しました。"}}"#,
    "\n\r\n",
    r#"{"kind":"event","event":"desktop","command":{"type":"type_text","text":"not a command"}}"#,
    "\n",
    r#"{"kind":"command","command":{"type":"scr"#,
    "\n",
);

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(end);
    p.into()
}

fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    n.sort();
    n
}

#[test]
fn a_typed_text_is_kept_as_how_many_characters_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let r = Record::at(path.clone());
    r.command("r1", &session(), &typed_command(), &answer("15 字を打ちました。"));
    let text = fs::read_to_string(&path).unwrap();
    for said in ["ひみつ", "pass-word", "\u{1F511}"] {
        assert!(!text.contains(said), "{text}");
    }
    let line: Value = serde_json::from_str(text.trim_end()).unwrap();
    assert_eq!(
        line["command"],
        json!({ "type": "type_text", "textChars": TYPED.chars().count(), "screenshot": false })
    );
    assert_eq!(line["requestId"], "r1");
    assert_eq!(line["result"]["text"], "15 字を打ちました。");
}

#[test]
fn the_texts_typed_in_an_old_record_become_their_lengths_and_the_other_lines_stay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let older = beside(&path, ".1");
    // The last line has no end, as when gasho-senju was killed writing it.
    fs::write(
        &path,
        format!("{}{OTHERS}{}", old_line("r1", TYPED), old_line("r2", "").trim_end()),
    )
    .unwrap();
    fs::write(&older, format!("{OTHERS}{}", old_line("r0", "older ひみつ"))).unwrap();

    assert_eq!(scrub_typed(&path).unwrap(), 3);
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("ひみつ") && !text.contains("pass-word"), "{text}");
    let first = text.lines().next().unwrap();
    let first: Value = serde_json::from_str(first).unwrap();
    assert_eq!(
        first,
        json!({
            "at": 1_798_761_600_123u64,
            "kind": "command",
            "requestId": "r1",
            "session": { "machine": "m", "sessionId": "s" },
            "command": { "type": "type_text", "textChars": TYPED.chars().count() },
            "result": { "text": "打ちました。" },
        })
    );
    assert_eq!(text.matches(OTHERS).count(), 1, "{text}");
    let last: Value = serde_json::from_str(text.rsplit('\n').next().unwrap()).unwrap();
    assert_eq!(last["command"], json!({ "type": "type_text", "textChars": 0 }));
    let text = fs::read_to_string(&older).unwrap();
    assert!(text.starts_with(OTHERS) && !text.contains("ひみつ"), "{text}");
    assert!(text.contains(r#""textChars":9"#), "{text}");

    // Nothing is left beside them, and a second time writes nothing.
    assert_eq!(names(dir.path()), ["senju.jsonl", "senju.jsonl.1", "senju.jsonl.lock"]);
    let stamp = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
    let before = (stamp(&path), stamp(&older));
    assert_eq!(scrub_typed(&path).unwrap(), 0);
    assert_eq!((stamp(&path), stamp(&older)), before);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&path, &older, &beside(&path, ".lock")] {
            assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600, "{p:?}");
        }
    }
}

#[test]
fn without_an_old_record_nothing_is_made() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(scrub_typed(&dir.path().join("state").join("senju.jsonl")).unwrap(), 0);
    assert_eq!(names(dir.path()), Vec::<String>::new());
}

/// Stopped (here by a panic) when the new file is written and not in place yet: the old record is whole, and the next
/// start does it again, and takes away what was left.
#[test]
fn stopped_half_way_it_loses_nothing_and_the_next_start_does_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let old = format!("{OTHERS}{}", old_line("r1", TYPED));
    fs::write(&path, &old).unwrap();
    let stopped = std::panic::catch_unwind(|| {
        let _ = scrub_typed_with(&path, &mut |_| panic!("stopped here"));
    });
    assert!(stopped.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    assert!(
        names(dir.path()).iter().any(|n| n.ends_with(".tmp")),
        "{:?}",
        names(dir.path())
    );
    // One that was cut short itself, too.
    fs::write(beside(&path, ".scrub.1-1.tmp"), "{\"kind\":").unwrap();

    assert_eq!(scrub_typed(&path).unwrap(), 1);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with(OTHERS) && !text.contains("ひみつ"), "{text}");
    assert_eq!(names(dir.path()), ["senju.jsonl", "senju.jsonl.lock"]);
}

/// A gasho-senju of a version before, which knows no lock, writes while the record is rewritten: its line is kept.
#[test]
fn a_line_written_meanwhile_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    fs::write(&path, old_line("r1", "one")).unwrap();
    let mut times = 0;
    let n = scrub_typed_with(&path, &mut |p| {
        times += 1;
        if times == 1 {
            let mut f = OpenOptions::new().append(true).open(p).unwrap();
            f.write_all(old_line("r2", "two").as_bytes()).unwrap();
        }
    })
    .unwrap();
    assert_eq!((n, times), (2, 2));
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(r#""textChars":3"#).count(), 2, "{text}");

    // One that never stops growing is left as it is, for the next start.
    fs::write(&path, old_line("r1", "one")).unwrap();
    let e = scrub_typed_with(&path, &mut |p| {
        let mut f = OpenOptions::new().append(true).open(p).unwrap();
        f.write_all(b"{}\n").unwrap();
    })
    .unwrap_err();
    assert!(e.to_string().contains("written"), "{e}");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with(&old_line("r1", "one")), "{text}");
    assert!(!names(dir.path()).iter().any(|n| n.ends_with(".tmp")));
}

/// Two gasho-senju keep one record: what one writes while the other rewrites it, or starts it again, is not lost.
#[test]
fn records_of_one_file_take_turns_with_the_rewriting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    const LINES: usize = 200;
    std::thread::scope(|s| {
        for who in ["a", "b"] {
            let path = path.clone();
            s.spawn(move || {
                let r = Record::at(path);
                for i in 0..LINES {
                    r.event(&format!("{who}{i}"), None);
                }
            });
        }
        s.spawn(|| {
            for i in 0..20 {
                let _turn = Turn::take(&path);
                let mut f = OpenOptions::new().create(true).append(true).open(&path).unwrap();
                f.write_all(old_line(&format!("r{i}"), "ひみつ").as_bytes()).unwrap();
                drop((f, _turn));
                scrub_typed(&path).unwrap();
            }
        });
    });
    let text = fs::read_to_string(&path).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2 * LINES + 20);
    assert!(!text.contains("ひみつ"));
}

#[test]
fn a_record_that_grew_too_long_is_kept_beside_and_started_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let f = File::create(&path).unwrap();
    f.set_len(MAX_BYTES + 1).unwrap();
    drop(f);
    Record::at(path.clone()).event("connected", None);
    assert_eq!(fs::metadata(beside(&path, ".1")).unwrap().len(), MAX_BYTES + 1);
    assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1);
}

#[cfg(unix)]
#[test]
fn a_record_kept_elsewhere_by_a_link_is_rewritten_there() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("elsewhere.jsonl");
    let path = dir.path().join("senju.jsonl");
    fs::write(&real, old_line("r1", "ひみつ")).unwrap();
    std::os::unix::fs::symlink(&real, &path).unwrap();
    assert_eq!(scrub_typed(&path).unwrap(), 1);
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
    assert!(!fs::read_to_string(&real).unwrap().contains("ひみつ"));
    // What is no file is not read.
    assert_eq!(scrub_typed(Path::new("/dev/null")).unwrap(), 0);
}
