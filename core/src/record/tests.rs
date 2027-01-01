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
        let _ = scrub_typed_with(&path, &mut |step, _| match step {
            Step::Synced => panic!("stopped here"),
            Step::Written => Ok(()),
        });
    });
    assert!(stopped.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    assert!(
        names(dir.path()).iter().any(|n| n.ends_with(".tmp")),
        "{:?}",
        names(dir.path())
    );
    // One that was cut short itself, too.
    fs::write(beside(&path, ".scrub.1-1-0.tmp"), "{\"kind\":").unwrap();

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
    let n = scrub_typed_with(&path, &mut |step, p| {
        times += usize::from(step == Step::Synced);
        if (step, times) == (Step::Synced, 1) {
            let mut f = OpenOptions::new().append(true).open(p).unwrap();
            f.write_all(old_line("r2", "two").as_bytes()).unwrap();
        }
        Ok(())
    })
    .unwrap();
    assert_eq!((n, times), (2, 2));
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(r#""textChars":3"#).count(), 2, "{text}");

    // One that never stops growing is left as it is, for the next start.
    fs::write(&path, old_line("r1", "one")).unwrap();
    let e = scrub_typed_with(&path, &mut |_, p| {
        let mut f = OpenOptions::new().append(true).open(p).unwrap();
        f.write_all(b"{}\n").unwrap();
        Ok(())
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
                let _turn = Turn::take(&path).unwrap();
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

/// Any of its steps fails: the old record is whole, nothing is left beside it, and the next start does it again.
#[test]
fn failing_half_way_it_loses_nothing_and_the_next_start_does_it_again() {
    for failing in [Step::Written, Step::Synced] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("senju.jsonl");
        let old = format!("{OTHERS}{}", old_line("r1", TYPED));
        fs::write(&path, &old).unwrap();
        let e = scrub_typed_with(&path, &mut |step, _| {
            if step == failing {
                return Err(io::Error::other("no more"));
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(e.to_string(), "no more");
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        assert_eq!(names(dir.path()), ["senju.jsonl", "senju.jsonl.lock"]);
        assert_eq!(scrub_typed(&path).unwrap(), 1);
        assert!(!fs::read_to_string(&path).unwrap().contains("ひみつ"));
    }
}

/// Runs the test `name` of this file again, in a process of its own, with the folder `dir`.
fn again(name: &str, dir: &Path) -> std::process::Command {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap());
    c.args([&format!("record::tests::{name}"), "--exact", "--nocapture"])
        .env(AGAIN, dir)
        .stdin(std::process::Stdio::null());
    c
}

const AGAIN: &str = "GASHO_SENJU_TEST_RECORD_DIR";

/// The disk is full while the new file is written (a file takes no more than so much).
#[cfg(unix)]
#[test]
fn with_no_room_for_the_new_file_the_old_record_stays() {
    let name = "with_no_room_for_the_new_file_the_old_record_stays";
    if let Some(dir) = std::env::var_os(AGAIN) {
        scrub_typed(&PathBuf::from(dir).join("senju.jsonl")).unwrap_err();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let old = old_line("r1", TYPED) + &OTHERS.repeat(200);
    assert!(old.len() > 32 * 1024);
    fs::write(&path, &old).unwrap();
    let c = again(name, dir.path());
    // 16 blocks are 8 or 16 KiB; without the signal, a write past them fails.
    let out = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 16; exec \"$@\"", "sh"])
        .arg(c.get_program())
        .args(c.get_args())
        .env(AGAIN, dir.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    assert_eq!(names(dir.path()), ["senju.jsonl", "senju.jsonl.lock"]);
    assert_eq!(scrub_typed(&path).unwrap(), 1);
}

/// Windows lets no file be replaced that another program keeps open without letting it.
#[cfg(windows)]
#[test]
fn a_record_that_windows_does_not_let_replace_stays_for_the_next_start() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ_AND_WRITE: u32 = 1 | 2;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let old = old_line("r1", TYPED);
    fs::write(&path, &old).unwrap();
    let kept = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_AND_WRITE)
        .open(&path)
        .unwrap();
    scrub_typed(&path).unwrap_err();
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    assert_eq!(names(dir.path()), ["senju.jsonl", "senju.jsonl.lock"]);
    drop(kept);
    assert_eq!(scrub_typed(&path).unwrap(), 1);
}

/// Without the lock, nothing that another one's line could be lost by is done: the lines are kept, and no more.
#[test]
fn without_the_lock_it_only_adds_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    fs::create_dir(beside(&path, ".lock")).unwrap();
    let old = old_line("r1", TYPED);
    fs::write(&path, &old).unwrap();
    // One that another gasho-senju may be writing.
    fs::write(beside(&path, ".scrub.1-1-0.tmp"), "{").unwrap();
    scrub_typed(&path).unwrap_err();
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    assert!(beside(&path, ".scrub.1-1-0.tmp").exists());

    let f = OpenOptions::new().write(true).open(&path).unwrap();
    f.set_len(MAX_BYTES + 1).unwrap();
    drop(f);
    Record::at(path.clone()).event("connected", None);
    assert!(!beside(&path, ".1").exists());
    assert!(fs::metadata(&path).unwrap().len() > MAX_BYTES + 20);
}

/// Only what gasho-senju itself leaves is taken away, by its whole name.
#[test]
fn files_of_others_beside_the_record_stay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let others = [
        ".scrub.backup.tmp",
        ".scrub.1-2.tmp",
        ".scrub.1-2-3-4.tmp",
        ".scrub.1-2-x.tmp",
        ".scrub.--.tmp",
        ".scrub.1-2-3.tmp.bak",
    ];
    for o in others {
        fs::write(beside(&path, o), "the person's").unwrap();
    }
    fs::write(beside(&path, ".scrub.12-1798761600123-0.tmp"), "{").unwrap();
    fs::write(&path, OTHERS).unwrap();
    assert_eq!(scrub_typed(&path).unwrap(), 0);
    for o in others {
        assert!(beside(&path, o).exists(), "{o}");
    }
    assert!(!beside(&path, ".scrub.12-1798761600123-0.tmp").exists());
}

/// gasho-senju was ended between a line and its end: the next line is one of its own.
#[test]
fn a_line_after_one_without_its_end_is_one_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    fs::write(&path, old_line("r1", "ひみつ").trim_end()).unwrap();
    assert_eq!(scrub_typed(&path).unwrap(), 1);
    let r = Record::at(path.clone());
    r.event("connected", None);
    r.event("stopped", None);
    let text = fs::read_to_string(&path).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert_eq!(lines[2]["event"], "stopped");
}

/// A line that does not read (gasho-senju was ended while it wrote it) loses what was typed, from where it starts.
#[test]
fn a_cut_line_loses_what_was_typed_and_keeps_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let click = r#"{"at":1,"command":{"type":"click","x":1},"kind":"command","result":{"text":"押しました。"}}"#;
    let before: &[u8] = br#"{"at":2,"command":{"screenshot":false,"text":"#;
    let type_first: &[u8] = br#"{"at":2,"kind":"command","command":{"type":"type_text","text":"#;
    let typed = r#""pass \"word\" {ひみつ","type":"type_text"},"kind":"comm"#.as_bytes();
    // Cut within the text itself, in the middle of a character: its type was to come after.
    let within = &"\"pass ひみつ".as_bytes()[..11];
    assert!(std::str::from_utf8(within).is_err());
    let mut old = Vec::new();
    let mut want = Vec::new();
    for (line, kept) in [
        ([before, typed].concat(), before.to_vec()),
        ([before, within].concat(), before.to_vec()),
        ([type_first, within].concat(), type_first.to_vec()),
        // A line that ran into the one before: the one before is kept.
        (
            [click.as_bytes(), before, typed].concat(),
            [click.as_bytes(), before].concat(),
        ),
        // With blanks, as no gasho-senju writes them.
        (
            r#"{"command": {"type":"type_text","text" : "ひみつ"#.as_bytes().to_vec(),
            br#"{"command": {"type":"type_text","text" : "#.to_vec(),
        ),
        // Its type was being written when the next line ran into it.
        (
            [before, r#""ひみつ","type":"type_t{"kind":"event"}"#.as_bytes()].concat(),
            before.to_vec(),
        ),
        // Its key is written another way.
        (
            r#"{"command":{"type":"type_text","te\u0078t":"ひみつ"#.as_bytes().to_vec(),
            br#"{"command":{"type":"type_text","te\u0078t":"#.to_vec(),
        ),
        // A command within something else, and one of a type that gasho-senju has not.
        (
            r#"{"command":{"type":"click"},"result":{"command":{"text":"残す内容""#.into(),
            r#"{"command":{"type":"click"},"result":{"command":{"text":"残す内容""#.into(),
        ),
        (
            r#"{"command":{"type":"other2","text":"残す内容""#.into(),
            r#"{"command":{"type":"other2","text":"残す内容""#.into(),
        ),
        // Others that do not read: a command of another type stays, whatever else it has.
        (
            r#"{"command":{"type":"click"},"result":{"text":"残す内容"},"detail":"type_text""#.into(),
            r#"{"command":{"type":"click"},"result":{"text":"残す内容"},"detail":"type_text""#.into(),
        ),
        (
            r#"{"command":{"text":"残す内容","type":"other"},"detail":"type_text""#.into(),
            r#"{"command":{"text":"残す内容","type":"other"},"detail":"type_text""#.into(),
        ),
        (click.as_bytes()[..60].to_vec(), click.as_bytes()[..60].to_vec()),
        (b"\xff\xfe no record".to_vec(), b"\xff\xfe no record".to_vec()),
    ] {
        old.extend([line.as_slice(), b"\n"].concat());
        want.extend([kept.as_slice(), b"\n"].concat());
    }
    fs::write(&path, &old).unwrap();
    assert_eq!(scrub_typed(&path).unwrap(), 7);
    let new = fs::read(&path).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&new),
        String::from_utf8_lossy(&want),
        "what was typed is gone, and nothing else"
    );
    assert_eq!(scrub_typed(&path).unwrap(), 0);
}

const PROCESSES: usize = 3;
const EACH: usize = 100;

/// Starts PROCESSES of `name` at once, and waits for them.
fn together(name: &str, dir: &Path) {
    let children: Vec<_> = (0..PROCESSES)
        .map(|i| {
            again(name, dir)
                .env("GASHO_SENJU_TEST_WHO", i.to_string())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut c in children {
        assert!(c.wait().unwrap().success());
    }
}

fn who() -> String {
    std::env::var("GASHO_SENJU_TEST_WHO").unwrap()
}

#[test]
fn processes_that_keep_one_record_take_turns_with_the_rewriting() {
    let name = "processes_that_keep_one_record_take_turns_with_the_rewriting";
    if let Some(dir) = std::env::var_os(AGAIN) {
        let path = PathBuf::from(dir).join("senju.jsonl");
        let r = Record::at(path.clone());
        for i in 0..EACH {
            r.event(&format!("{}-{i}", who()), None);
            if i % 10 == 0 {
                let turn = Turn::take(&path).unwrap();
                let mut f = OpenOptions::new().append(true).open(&path).unwrap();
                f.write_all(old_line("r", "ひみつ").as_bytes()).unwrap();
                drop((f, turn));
                scrub_typed(&path).unwrap();
            }
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    together(name, dir.path());
    let text = fs::read_to_string(dir.path().join("senju.jsonl")).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), PROCESSES * (EACH + EACH / 10));
    assert!(!text.contains("ひみつ"));
}

#[test]
fn processes_that_start_one_record_again_lose_no_line() {
    let name = "processes_that_start_one_record_again_lose_no_line";
    if let Some(dir) = std::env::var_os(AGAIN) {
        let r = Record::at(PathBuf::from(dir).join("senju.jsonl"));
        for i in 0..EACH {
            r.event(&format!("{}-{i}", who()), None);
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    // It is full after some of the lines.
    let fill = MAX_BYTES - 5_000;
    let mut f = File::create(&path).unwrap();
    f.set_len(fill).unwrap();
    std::io::Seek::seek(&mut f, std::io::SeekFrom::End(0)).unwrap();
    f.write_all(b"\n").unwrap();
    drop(f);
    together(name, dir.path());
    let older = fs::read(beside(&path, ".1")).unwrap();
    let older = std::str::from_utf8(&older[fill as usize + 1..]).unwrap();
    let newer = fs::read_to_string(&path).unwrap();
    assert!(!older.is_empty() && !newer.is_empty());
    let mut said: Vec<String> = [older, &newer]
        .iter()
        .flat_map(|t| t.lines())
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["event"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    said.sort();
    said.dedup();
    assert_eq!(said.len(), PROCESSES * EACH);
}

/// Linux lets a name be any bytes.
#[cfg(target_os = "linux")]
#[test]
fn a_record_whose_name_is_no_text_is_rewritten_too() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(std::ffi::OsStr::from_bytes(b"senju-\xff.jsonl"));
    fs::write(&path, old_line("r1", "ひみつ")).unwrap();
    let left = beside(&path, ".scrub.1-1-0.tmp");
    fs::write(&left, "{").unwrap();
    assert_eq!(scrub_typed(&path).unwrap(), 1);
    assert!(!fs::read_to_string(&path).unwrap().contains("ひみつ"));
    assert!(!left.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

/// A line that reads is told by what it says, however that is written.
#[test]
fn a_line_that_reads_is_rewritten_however_its_keys_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    let line = r#"{"kind":"command","command":{"type":"type\u005ftext","te\u0078t":"ひみつ"}}"#;
    fs::write(&path, line).unwrap();
    assert_eq!(scrub_typed(&path).unwrap(), 1);
    let new: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        new,
        json!({ "kind": "command", "command": { "type": "type_text", "textChars": 3 } })
    );
}

/// What cannot be looked at is not taken for what is not there.
#[cfg(unix)]
#[test]
fn a_record_that_cannot_be_looked_at_is_told_and_nothing_is_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("senju.jsonl");
    assert_eq!(files(&path).unwrap(), Vec::<PathBuf>::new());
    let old = old_line("r1", "ひみつ");
    fs::write(&path, &old).unwrap();
    assert_eq!(files(&path).unwrap(), std::slice::from_ref(&path));
    // A link that leads to itself.
    let older = beside(&path, ".1");
    std::os::unix::fs::symlink(&older, &older).unwrap();
    files(&path).unwrap_err();
    scrub_typed(&path).unwrap_err();
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
}
