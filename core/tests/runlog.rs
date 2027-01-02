// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The log of a run, as gasho-senju keeps it (core/src/runlog.rs): a file a day, compressed and taken away in time, no
//! token in it, a panic in it, and no harm where it cannot be written. The log is one for a process, so a test that
//! starts it runs itself again as a process of its own. The folders are the tests' own.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use gasho_log::{Clock, Level, Log, Mirror, Options, Sweep};
use gasho_senju_core::credentials::{Credentials, load_credentials, save_credentials};
use gasho_senju_core::{log_error, log_warn, runlog};
use gasho_senju_testhub::runlog as lines_of;

const DIR: &str = "GASHO_SENJU_TEST_RUNLOG_DIR";
const DAY: i64 = 24 * 60 * 60 * 1000;
/// 2026-12-31T12:00:00Z
const NOON: i64 = 1_798_718_400_000;

/// The folder, in the process that the test `name` is run again in.
fn again() -> Option<PathBuf> {
    std::env::var_os(DIR).map(PathBuf::from)
}

fn run_again(name: &str, dir: &Path) -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(DIR, dir)
        .env(runlog::ENV, dir.join("log"))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

struct Hands(AtomicI64);

impl Clock for Hands {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// gasho-senju's own options, with a clock the test moves, and the sweeping when the test says.
fn options(dir: &Path, clock: &Arc<Hands>) -> Options {
    Options {
        clock: clock.clone(),
        mirror: Mirror::None,
        sweep: Sweep::Off,
        ..runlog::options(dir.to_path_buf())
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains(".jsonl"))
        .collect();
    n.sort();
    n
}

fn texts(dir: &Path) -> Vec<String> {
    lines_of(dir)
        .iter()
        .map(|l| l["text"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn written_to_on_another_day_the_file_before_is_compressed_whole() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(Hands(AtomicI64::new(NOON)));
    let log = Log::open(options(dir.path(), &clock));
    log.write(Level::Info, "test", "one");
    log.write(Level::Warn, "test", "two");
    clock.0.fetch_add(DAY, Ordering::SeqCst);
    log.write(Level::Info, "test", "three");
    log.sweep_now().unwrap();
    assert_eq!(names(dir.path()), ["20261231-000.jsonl.gz", "20270101-000.jsonl"]);
    assert_eq!(texts(dir.path()), ["one", "two", "three"]);
}

#[test]
fn only_the_files_past_30_days_are_taken_away() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(Hands(AtomicI64::new(NOON - 40 * DAY)));
    // One 40 days ago, one 31, one 29, and today's.
    let log = Log::open(options(dir.path(), &clock));
    for ago in [40, 31, 29, 0] {
        clock.0.store(NOON - ago * DAY, Ordering::SeqCst);
        log.write(Level::Info, "test", &format!("{ago} days ago"));
    }
    log.sweep_now().unwrap();
    assert_eq!(texts(dir.path()), ["29 days ago", "0 days ago"]);
}

#[test]
fn past_the_limit_of_them_all_the_oldest_go_first_and_the_one_written_to_stays() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(Hands(AtomicI64::new(NOON)));
    let mut o = options(dir.path(), &clock);
    o.limits.segment_bytes = 200;
    o.limits.total_bytes = 500;
    let log = Log::open(o);
    for i in 0..40 {
        log.write(Level::Info, "test", &format!("line {i}"));
    }
    log.sweep_now().unwrap();
    let kept = texts(dir.path());
    assert!(!kept.is_empty() && kept.len() < 40, "{kept:?}");
    // The one being written is there, as it is, with the last line.
    let now = names(dir.path()).pop().unwrap();
    assert!(now.ends_with(".jsonl"), "{now}");
    let now = std::fs::read_to_string(dir.path().join(now)).unwrap();
    assert!(now.contains("\"line 39\""), "{now}");
    // The newest ones, in a row, up to the last.
    let all: Vec<String> = (0..40).map(|i| format!("line {i}")).collect();
    assert_eq!(kept, all[40 - kept.len()..]);
    let size: u64 = names(dir.path())
        .iter()
        .map(|n| std::fs::metadata(dir.path().join(n)).unwrap().len())
        .sum();
    assert!(size <= 500 + 400, "{size}");
}

/// On Windows, a folder that took the place of the log's is written to only when it is this user's alone: one that
/// another gasho-senju made (as the one that takes the place of this at an update) is.
#[test]
fn the_folder_that_gasho_senju_makes_is_written_to_by_each_and_made_again_when_it_is_gone() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("logs").join("gasho-senju");
    let clock = Arc::new(Hands(AtomicI64::new(NOON)));
    let [one, other] = [(); 2].map(|()| Log::open(options(&dir, &clock)));
    let both_write = |text: &str| {
        one.write(Level::Info, "test", &format!("{text}, one"));
        other.write(Level::Info, "test", &format!("{text}, other"));
        let mut texts = texts(&dir);
        texts.retain(|t| t.starts_with(text));
        texts.sort();
        assert_eq!(texts, [format!("{text}, one"), format!("{text}, other")]);
    };
    both_write("at the start");
    clock.0.fetch_add(DAY, Ordering::SeqCst);
    both_write("on the next day");
    std::fs::remove_dir_all(&dir).unwrap();
    // It is looked for now and then.
    clock.0.fetch_add(60_000, Ordering::SeqCst);
    both_write("made again");
    assert_eq!((one.dropped(), other.dropped()), (0, 0));
}

#[test]
fn where_the_log_cannot_be_written_gasho_senju_goes_on() {
    if let Some(dir) = again() {
        runlog::start();
        log_error!("it goes on in {}", dir.display());
        return;
    }
    // A file is where its folder would be.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("log"), "no folder").unwrap();
    let out = run_again("where_the_log_cannot_be_written_gasho_senju_goes_on", dir.path());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("gasho-senju: it goes on in"), "{said}");
    assert_eq!(std::fs::read(dir.path().join("log")).unwrap(), b"no folder");
}

/// As when the disk fills up: from some size on, a file that was opened and written to takes no more.
#[cfg(unix)]
#[test]
fn once_the_log_takes_no_more_gasho_senju_goes_on() {
    if let Some(dir) = again() {
        runlog::start();
        for i in 0..2000 {
            log_warn!("line {i}");
        }
        std::fs::write(dir.join("went-on"), "").unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // 16 blocks are 8 or 16 KiB; without the signal, a write past them fails.
    let out = Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 16; exec \"$@\"", "sh"])
        .arg(std::env::current_exe().unwrap())
        .args([
            "once_the_log_takes_no_more_gasho_senju_goes_on",
            "--exact",
            "--nocapture",
        ])
        .env(DIR, dir.path())
        .env(runlog::ENV, dir.path().join("log"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(dir.path().join("went-on").exists());
    assert!(said.contains("line 1999"), "the standard error has every line");
    // What was written before is there, and not all of it.
    let log = dir.path().join("log");
    let kept: String = names(&log)
        .iter()
        .filter(|n| n.ends_with(".jsonl"))
        .map(|n| std::fs::read_to_string(log.join(n)).unwrap())
        .collect();
    assert!(kept.contains("\"line 0\"") && !kept.contains("\"line 1999\""), "{kept}");
}

/// Where the record's lock cannot be taken, its lines are kept all the same: said once, not at every line.
#[test]
fn a_record_without_its_lock_is_told_of_once() {
    if let Some(dir) = again() {
        runlog::start();
        let r = gasho_senju_core::record::Record::at(dir.join("senju.jsonl"));
        for i in 0..5 {
            r.event(&format!("e{i}"), None);
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("senju.jsonl.lock")).unwrap();
    let out = run_again("a_record_without_its_lock_is_told_of_once", dir.path());
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let record = std::fs::read_to_string(dir.path().join("senju.jsonl")).unwrap();
    assert_eq!(record.lines().count(), 5, "{record}");
    let told = texts(&dir.path().join("log"));
    assert_eq!(told.iter().filter(|t| t.contains("senju.jsonl")).count(), 1, "{told:?}");
}

#[test]
fn the_token_is_left_out_and_the_folders_and_the_sessions_stay() {
    // As the Gasho server gives them, and one that only its registration tells is a token.
    const TOKENS: [&str; 2] = ["Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MFRva2VuWFlaYWI", "only-told-by-its-file"];
    const SESSION: &str = "0b5f7a52-1c1e-4f39-9a57-0e6a4c0a9d11";
    if let Some(dir) = again() {
        runlog::start();
        let file = dir.join("senju.json");
        for token in TOKENS {
            let c = Credentials {
                server: "http://127.0.0.1:7742".into(),
                device_id: "senju-1".into(),
                token: token.into(),
                name: "desk".into(),
            };
            save_credentials(&file, &c).unwrap();
            load_credentials(&file).unwrap();
            log_warn!("{} of session {SESSION}: {token} was refused", file.display());
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let out = run_again(
        "the_token_is_left_out_and_the_folders_and_the_sessions_stay",
        dir.path(),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let kept = texts(&dir.path().join("log"));
    let file = dir.path().join("senju.json").display().to_string();
    let refused: Vec<&String> = kept.iter().filter(|t| t.ends_with("was refused")).collect();
    assert_eq!(refused.len(), 2, "{kept:?}");
    for t in refused {
        assert!(t.contains(&file) && t.contains(SESSION), "{t}");
        assert!(!TOKENS.iter().any(|token| t.contains(token)), "{t}");
    }
}

#[test]
fn a_panic_is_in_the_log_of_the_next_start_with_its_place_its_reason_and_its_time() {
    if let Some(dir) = again() {
        runlog::start();
        if dir.join("panics").exists() {
            std::fs::remove_file(dir.join("panics")).unwrap();
            panic!("the screen went away");
        }
        return;
    }
    let name = "a_panic_is_in_the_log_of_the_next_start_with_its_place_its_reason_and_its_time";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("panics"), "").unwrap();
    assert!(!run_again(name, dir.path()).status.success());
    assert!(run_again(name, dir.path()).status.success());
    let lines = lines_of(&dir.path().join("log"));
    let panic = lines.iter().find(|l| l["from"] == "panic").expect("the panic");
    assert_eq!(panic["level"], "error");
    assert!(panic["at"].as_str().unwrap().ends_with('Z'), "{panic}");
    let said = panic["text"].as_str().unwrap();
    assert!(
        said.contains("runlog.rs:") && said.contains("the screen went away"),
        "{said}"
    );
    let starts = lines
        .iter()
        .filter(|l| l["text"].as_str().unwrap().contains(" started (pid "));
    assert_eq!(starts.count(), 2);
}
