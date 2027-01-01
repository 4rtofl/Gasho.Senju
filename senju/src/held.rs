// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Whether another program has a file open, as macOS' lsof tells. A gasho-senju of a version before keeps its record's
//! file open for as long as it runs, and an update opens the new one while it does: the file must not be replaced under
//! it. What cannot be told for sure is told so, never taken for "nobody".
#[cfg(any(target_os = "macos", all(test, unix)))]
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    /// Nobody else has it open.
    No,
    Yes,
    /// It could not be told: why.
    Unknown(String),
}

/// How long lsof has to answer.
#[cfg(target_os = "macos")]
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);

/// Whether another process than this one has one of `files` open (an error: they could not be listed).
#[cfg(target_os = "macos")]
pub fn by_others(files: std::io::Result<Vec<std::path::PathBuf>>) -> Held {
    let files = match files {
        Ok(files) => files,
        Err(e) => return Held::Unknown(e.to_string()),
    };
    if files.is_empty() {
        return Held::No;
    }
    let mut lsof = Command::new("/usr/sbin/lsof");
    lsof.args(["-t", "--"]);
    for f in files {
        // Where a link leads: that file is replaced.
        match std::fs::canonicalize(&f) {
            Ok(f) => lsof.arg(f),
            Err(e) => return Held::Unknown(format!("{}: {e}", f.display())),
        };
    }
    lsof.env_remove(super::CODE_ENV);
    ask(lsof, ANSWERS_WITHIN)
}

/// Runs `lsof`, and reads its answer if it ends `within`.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn ask(mut lsof: Command, within: Duration) -> Held {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::mpsc;
    fn read(from: Option<impl Read + Send + 'static>) -> mpsc::Receiver<std::io::Result<Vec<u8>>> {
        let (to, said) = mpsc::channel();
        std::thread::spawn(move || {
            let mut all = Vec::new();
            let done = from.map_or(Ok(0), |mut f| f.read_to_end(&mut all));
            let _ = to.send(done.map(|_| all));
        });
        said
    }
    let end = Instant::now() + within;
    lsof.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match lsof.spawn() {
        Ok(child) => child,
        Err(e) => return Held::Unknown(format!("lsof did not start: {e}")),
    };
    let (out, err) = (read(child.stdout.take()), read(child.stderr.take()));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            waited => {
                let _ = child.kill();
                // Not here: one that the system does not let end would be waited for.
                std::thread::spawn(move || child.wait());
                return Held::Unknown(waited.map_or_else(|e| e.to_string(), |_| "lsof did not answer in time".into()));
            }
        }
    };
    let all = |said: mpsc::Receiver<std::io::Result<Vec<u8>>>| {
        said.recv_timeout(end.saturating_duration_since(Instant::now()))
            .ok()
            .and_then(Result::ok)
    };
    match (all(out), all(err)) {
        (Some(out), Some(err)) => answer(status.code(), &out, &err, std::process::id()),
        _ => Held::Unknown("lsof's answer could not be read".into()),
    }
}

/// What `lsof -t` says: the processes that have the files open, a number a line. It ends with 1 when it finds none, and
/// when something is wrong, which it tells on its standard error.
fn answer(code: Option<i32>, out: &[u8], err: &[u8], own: u32) -> Held {
    if !matches!(code, Some(0 | 1)) {
        return Held::Unknown(format!("lsof ended with {code:?}"));
    }
    if !err.is_empty() {
        let why: String = String::from_utf8_lossy(err).trim().chars().take(200).collect();
        return Held::Unknown(format!("lsof: {why}"));
    }
    let pids: Result<Vec<u32>, _> = String::from_utf8_lossy(out)
        .split_whitespace()
        .map(str::parse)
        .collect();
    match pids {
        Ok(pids) if pids.iter().all(|pid| *pid == own) => Held::No,
        Ok(_) => Held::Yes,
        Err(_) => Held::Unknown("lsof's answer does not read".into()),
    }
}

/// Looks again and again while it is held, `within` at most: how it was at last.
pub fn wait(mut look: impl FnMut() -> Held, within: Duration, every: Duration) -> Held {
    let end = Instant::now() + within;
    loop {
        let held = look();
        if held != Held::Yes || Instant::now() >= end {
            return held;
        }
        std::thread::sleep(every);
    }
}

#[cfg(test)]
mod tests;
