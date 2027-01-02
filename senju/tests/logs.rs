// SPDX-FileCopyrightText: 2027 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! `gasho-senju logs` on every machine, without a desktop, a registration or a gasho-senju that runs: what is left of
//! the log of its runs, the newest line last, as `gasho-daemon logs` and `gasho-hub logs` write theirs. The folders are
//! the test's own.
use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::json;

fn logs(dir: &Path, args: &[&str]) -> Command {
    let mut c = gasho_senju_testhub::senju(env!("CARGO_BIN_EXE_gasho-senju"), &dir.join("senju.json"));
    c.arg("logs").args(args).stdin(Stdio::null()).env("TZ", "UTC0");
    c
}

fn run(dir: &Path, args: &[&str]) -> Output {
    logs(dir, args).output().unwrap()
}

/// What it writes on its standard output, when it has nothing else to say.
fn said(dir: &Path, args: &[&str]) -> Vec<String> {
    let out = run(dir, args);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && err.is_empty(), "{args:?}: {err}");
    let text = String::from_utf8(out.stdout).unwrap();
    text.lines().map(str::to_string).collect()
}

fn line(at: &str, level: &str, from: &str, text: &str) -> String {
    json!({ "at": at, "level": level, "from": from, "text": text }).to_string() + "\n"
}

/// Two days of a log, the first compressed.
fn two_days(dir: &Path) {
    let log = dir.join("runlog");
    std::fs::create_dir_all(&log).unwrap();
    let first = line("2026-01-01T10:00:00.001Z", "info", "hub", "one")
        + &line("2026-01-01T12:00:00.002Z", "error", "update", "two");
    std::fs::write(
        log.join("20260101-000.jsonl.gz"),
        gasho_senju_testhub::gz(first.as_bytes()),
    )
    .unwrap();
    let second = line("2026-01-02T03:04:05.678Z", "warn", "hub", "三つめ")
        + &line("2026-01-02T12:00:00.000Z", "info", "Wayland::bus", "four");
    std::fs::write(log.join("20260102-000.jsonl"), second).unwrap();
}

/// The texts of the lines written, which end them.
fn ends(lines: &[String]) -> Vec<&str> {
    lines.iter().map(|l| l.rsplit(": ").next().unwrap()).collect()
}

/// Condition 4.
#[test]
fn what_is_left_of_the_log_is_read_while_gasho_senju_does_not_run() {
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    let lines = said(dir.path(), &[]);
    assert_eq!(ends(&lines), ["one", "two", "三つめ", "four"]);
    for l in &lines {
        // 2026-01-02 03:04:05.678 warn hub: …, by the machine's own clock.
        let (time, rest) = l.split_at(23);
        let shape: String = time.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
        assert_eq!(shape, "0000-00-00 00:00:00.000", "{l}");
        assert!(rest.starts_with(' '), "{l}");
    }
    assert!(lines[2].ends_with(" warn hub: 三つめ"), "{lines:?}");
    // Nothing else came of it: no start in the log, no registration, no record.
    let mut left: Vec<_> = std::fs::read_dir(dir.path().join("runlog"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.starts_with('.'))
        .collect();
    left.sort();
    assert_eq!(left, ["20260101-000.jsonl.gz", "20260102-000.jsonl"]);
    assert!(!dir.path().join("senju.jsonl").exists());
}

/// The time zone is the environment's there.
#[cfg(unix)]
#[test]
fn the_times_are_those_of_the_machines_time_zone() {
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    let tokyo = |args: &[&str]| {
        let out = logs(dir.path(), args).env("TZ", "JST-9").output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        text.lines().map(str::to_string).collect::<Vec<_>>()
    };
    assert_eq!(tokyo(&[])[2], "2026-01-02 12:04:05.678 warn hub: 三つめ");
    // A day is the machine's, and `--until` has the whole of it.
    assert_eq!(ends(&tokyo(&["--until", "2026-01-01"])), ["one", "two"]);
    assert_eq!(ends(&tokyo(&["--since", "2026-01-02"])), ["三つめ", "four"]);
    assert_eq!(ends(&tokyo(&["--since", "2026-01-02 12:04:06"])), ["four"]);
}

#[test]
fn only_the_lines_that_are_asked_for_are_written() {
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    for (args, texts) in [
        (&["--level", "warn"][..], &["two", "三つめ"][..]),
        (&["--grep", "wayland"], &["four"]),
        // The newest of them.
        (&["--limit", "2"], &["三つめ", "four"]),
        (&["--limit", "1", "--level", "error"], &["two"]),
    ] {
        assert_eq!(ends(&said(dir.path(), args)), texts, "{args:?}");
    }
    // As the files have it.
    let lines = said(dir.path(), &["--json", "--limit", "1"]);
    assert_eq!(
        lines,
        [line("2026-01-02T12:00:00.000Z", "info", "Wayland::bus", "four").trim_end()]
    );
}

#[test]
fn the_newest_200_lines_are_written_unless_all_are_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("runlog");
    std::fs::create_dir_all(&log).unwrap();
    // More than a page is, and than one look at the files.
    let text: String = (0..3000)
        .map(|i| line("2026-01-02T12:00:00.000Z", "info", "hub", &format!("line {i}")))
        .collect();
    std::fs::write(log.join("20260102-000.jsonl"), text).unwrap();
    let lines = said(dir.path(), &[]);
    assert_eq!(
        (lines.len(), ends(&lines)[0], ends(&lines)[199]),
        (200, "line 2800", "line 2999")
    );
    let lines = said(dir.path(), &["--limit", "0"]);
    assert_eq!((lines.len(), ends(&lines)[0]), (3000, "line 0"));
}

#[test]
fn where_there_is_no_log_it_says_so_and_ends_well() {
    let dir = tempfile::tempdir().unwrap();
    for off in [false, true] {
        let mut c = logs(dir.path(), &[]);
        if off {
            c.env("GASHO_SENJU_RUNLOG", "off");
        }
        let out = c.output().unwrap();
        assert!(out.status.success());
        assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{out:?}");
    }
    assert!(!dir.path().join("runlog").exists());
}

/// Some of it is some help, and none is a failure.
#[test]
fn what_cannot_be_read_is_told_of_and_is_a_failure_only_when_nothing_else_can() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("runlog");
    std::fs::create_dir_all(&log).unwrap();
    std::fs::write(log.join("20260103-000.jsonl.gz"), "no gzip").unwrap();
    for some in [false, true] {
        if some {
            two_days(dir.path());
        }
        let out = run(dir.path(), &[]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(if some { 0 } else { 1 }), "{err}");
        assert!(
            err.contains("cannot read all of a file") && err.contains("20260103-000"),
            "{err}"
        );
        assert_eq!(err.lines().count(), 1, "{err}");
        let lines = String::from_utf8(out.stdout).unwrap().lines().count();
        assert_eq!(lines, if some { 4 } else { 0 });
    }
}

#[test]
fn what_it_does_not_know_is_told_of() {
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    for args in [
        &["--path", "senju.jsonl"][..],
        &["senju.jsonl"],
        &["--level", "loud"],
        &["--since", "someday"],
        &["--limit", "-1"],
        &["--limit"],
    ] {
        let out = run(dir.path(), args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{args:?}: {out:?}");
    }
}

/// Condition 2, for the command too.
#[test]
fn the_record_of_the_commands_in_the_same_folder_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    two_days(dir.path());
    let log = dir.path().join("runlog");
    gasho_senju_testhub::strangers_in(&log, "ひみつ");
    for args in [
        &["--limit", "0"][..],
        &["--limit", "0", "--json"],
        &["--grep", "ひみつ"],
    ] {
        let mut c = logs(dir.path(), args);
        let out = c.env("GASHO_SENJU_LOG", log.join("senju.jsonl")).output().unwrap();
        assert!(out.status.success());
        let all = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(!all.contains("ひみつ"), "{args:?}: {all}");
        let lines = if args.contains(&"--grep") { 0 } else { 4 };
        assert_eq!(out.stdout.split(|b| *b == b'\n').count() - 1, lines, "{args:?}: {all}");
    }
}

#[test]
fn whoever_reads_it_may_stop() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("runlog");
    std::fs::create_dir_all(&log).unwrap();
    // More than a pipe holds.
    let text = line("2026-01-02T12:00:00.000Z", "info", "hub", &"x".repeat(1000)).repeat(3000);
    std::fs::write(log.join("20260102-000.jsonl"), text).unwrap();
    let mut child = logs(dir.path(), &["--limit", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // As `| head` does.
    let mut out = child.stdout.take().unwrap();
    out.read_exact(&mut [0; 100]).unwrap();
    drop(out);
    let ended = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&ended.stderr);
    assert!(ended.status.success() && err.is_empty(), "{err}");
}
