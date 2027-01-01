// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

use std::cell::Cell;
use std::time::Duration;

use super::*;

const OWN: u32 = 70;

fn unknown(held: &Held) -> bool {
    matches!(held, Held::Unknown(_))
}

#[test]
fn nobody_has_it_only_when_lsof_names_nobody_and_complains_of_nothing() {
    // lsof ends with 1 when it finds nobody.
    assert_eq!(answer(Some(1), b"", b"", OWN), Held::No);
    assert_eq!(answer(Some(0), b"70\n", b"", OWN), Held::No);
    assert_eq!(answer(Some(0), b"70\n812\n", b"", OWN), Held::Yes);
    assert_eq!(answer(Some(1), b"812\n", b"", OWN), Held::Yes);
    for (code, out, err) in [
        (Some(1), &b""[..], &b"lsof: status error on senju.jsonl"[..]),
        (Some(0), b"812\n", b"lsof: something else"),
        (Some(0), b"COMMAND PID\n", b""),
        (Some(1), b"\xff\n", b""),
        (Some(127), b"", b""),
        (None, b"", b""),
    ] {
        assert!(unknown(&answer(code, out, err, OWN)), "{code:?} {out:?} {err:?}");
    }
}

/// Held the first two times it is asked, and then as `last` says.
fn look(asked: &Cell<u32>, last: Held) -> impl FnMut() -> Held {
    asked.set(0);
    move || {
        asked.set(asked.get() + 1);
        if asked.get() < 3 { Held::Yes } else { last.clone() }
    }
}

#[test]
fn it_is_waited_for_while_it_is_held_and_not_for_ever() {
    let asked = Cell::new(0);
    let long = Duration::from_secs(60);
    assert_eq!(wait(look(&asked, Held::No), long, Duration::ZERO), Held::No);
    assert_eq!(asked.get(), 3);
    // Failing while it waits is not that nobody has it, as little as failing at once.
    assert!(unknown(&wait(
        look(&asked, Held::Unknown("no lsof".into())),
        long,
        Duration::ZERO
    )));
    assert_eq!(asked.get(), 3);
    assert!(unknown(&wait(|| Held::Unknown("no lsof".into()), long, Duration::ZERO)));
    assert_eq!(wait(|| Held::Yes, Duration::ZERO, Duration::ZERO), Held::Yes);
}

#[cfg(unix)]
#[test]
fn a_command_that_fails_or_does_not_end_tells_nothing() {
    use std::process::Command;
    use std::time::Instant;
    let sh = |script: &str| {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    };
    let long = Duration::from_secs(60);
    assert_eq!(ask(sh("exit 1"), long), Held::No);
    assert_eq!(ask(sh("echo 1"), long), Held::Yes);
    assert!(unknown(&ask(sh("echo why >&2; exit 1"), long)));
    assert!(unknown(&ask(Command::new("/no/such/lsof"), long)));
    let start = Instant::now();
    assert!(unknown(&ask(sh("exec sleep 30"), Duration::from_millis(200))));
    // What it started keeps its output open.
    assert!(unknown(&ask(sh("sleep 20 & exit 1"), Duration::from_millis(200))));
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[cfg(target_os = "macos")]
#[test]
fn files_that_cannot_be_looked_at_are_not_taken_for_none() {
    assert_eq!(by_others(Ok(Vec::new())), Held::No);
    assert!(unknown(&by_others(Err(std::io::ErrorKind::PermissionDenied.into()))));
    let files = || Err(std::io::ErrorKind::TimedOut.into());
    let asked = Cell::new(0);
    let look = || {
        asked.set(asked.get() + 1);
        if asked.get() < 3 { Held::Yes } else { by_others(files()) }
    };
    assert!(unknown(&wait(look, Duration::from_secs(60), Duration::ZERO)));
    assert_eq!(asked.get(), 3);
}
