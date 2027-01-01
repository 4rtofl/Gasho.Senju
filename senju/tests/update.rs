// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju updated from Gasho (4rtofl/Gasho.Epic#1979), as each machine has it installed: the program in a folder on
//! Linux and Windows, Gasho Senju.app on macOS. A fake Gasho server sends it `update`, and a fake place of its releases
//! (GASHO_SENJU_RELEASES) has the versions: one that does not start, one whose archive is not the manifest's (on macOS,
//! one signed by someone else), and one that is right. Only the last is put in its place, and gasho-senju starts again
//! as that version, with the arguments and the registration it had.
//!
//! The newer version is a stand-in (testhub's gasho-senju-newer), which says hello as 9.9.9 and tells how it was
//! started: a second gasho-senju of another version would have to be built for it.
//!
//! gasho-senju runs on a desktop, so these run where the tests of each desktop do: on Linux with
//! GASHO_SENJU_TEST_DISPLAY (an X display of the test's own), on Windows with GASHO_SENJU_TEST_WINDOWS=1, on macOS with
//! the apps and the archives macos/ci/prepare-test.sh makes. Elsewhere they are skipped.
#![cfg(any(target_os = "linux", windows, target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(not(target_os = "macos"))]
use std::process::{Child, Stdio};
use std::time::Duration;

#[cfg(not(target_os = "macos"))]
use gasho_senju_testhub::manifest;
use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, NEWER, Releases, TestHub, release};
use serde_json::{Value, json};

/// The stand-in of a newer gasho-senju, built beside gasho-senju (cargo build --all-targets). On macOS, it is in the
/// archives macos/ci/prepare-test.sh makes.
#[cfg(not(target_os = "macos"))]
fn newer() -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_gasho-senju"))
        .with_file_name(format!("gasho-senju-newer{}", std::env::consts::EXE_SUFFIX));
    assert!(
        path.is_file(),
        "{} is not built: cargo build --all-targets builds it (testhub's program)",
        path.display()
    );
    path
}

/// The status that tells the update to `version` failed, with nothing under way: why it did.
async fn failed(conn: &mut gasho_senju_testhub::Senju, version: &str) -> String {
    let status = conn.status_until(|s| s["update"]["failed"]["version"] == version).await;
    assert!(status["update"].get("progress").is_none(), "{status}");
    assert_eq!(status["update"]["canUpdate"], true, "{status}");
    assert!(status["update"]["failed"]["at"].as_i64().unwrap() > 0, "{status}");
    status["update"]["failed"]["error"].as_str().unwrap().to_string()
}

/// Updates to the newer version, which is right, and waits for the gasho-senju that starts in its place: how it says
/// it was started.
async fn updated(hub: &mut TestHub, conn: &mut gasho_senju_testhub::Senju, id: &str) -> Value {
    let r = conn.update(id, NEWER).await;
    assert_eq!(r, json!({ "type": "update.result", "requestId": id, "ok": true }));
    let status = conn
        .status_until(|s| s["update"]["progress"]["step"] == "install")
        .await;
    assert_eq!(status["update"]["progress"]["version"], NEWER, "{status}");
    assert!(status["update"].get("failed").is_none(), "{status}");
    let status = conn
        .status_until(|s| s["update"]["progress"]["step"] == "restart")
        .await;
    assert_eq!(status["update"]["progress"]["version"], NEWER, "{status}");

    // The one in its place says hello as the newer version, with the registration the one before had.
    let mut conn = hub.next().await;
    assert_eq!(conn.hello["senjuVersion"], NEWER);
    assert_eq!(conn.hello["deviceId"], DEVICE_ID);
    assert_eq!(hub.hellos().len(), 2);
    conn.recv_kind("started").await
}

/// Registers the gasho-senju at `program` with the fake Gasho server: its registration, as it is kept.
fn register(program: &Path, hub: &TestHub, config: &Path) -> String {
    let out = Command::new(program)
        .args(["register", "--server", &hub.url, "--code", CODE, "--name", "update"])
        .env("GASHO_SENJU_CONFIG", config)
        .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    std::fs::read_to_string(config).unwrap()
}

#[cfg(not(target_os = "macos"))]
struct Running(Child);

#[cfg(not(target_os = "macos"))]
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(target_os = "linux")]
mod machine {
    pub const PLATFORM: &str = "linux-x64";
    pub const FILE: &str = "gasho-senju-linux-x64.tar.gz";
    pub const PROGRAM: &str = "gasho-senju";
    /// A program that does not start on this machine.
    pub const BROKEN: &[u8] = b"#!/bin/sh\nexit 3\n";

    pub fn archive(program: &[u8]) -> Vec<u8> {
        gasho_senju_testhub::tar_gz(PROGRAM, program, 0o755)
    }

    /// The X display of the test's own, and the arguments that have gasho-senju run on it.
    pub fn desktop() -> Option<Vec<String>> {
        match std::env::var("GASHO_SENJU_TEST_DISPLAY") {
            Ok(d) if !d.is_empty() => Some(vec!["--display".into(), d]),
            _ => {
                assert!(
                    std::env::var("GASHO_SENJU_REQUIRE_X11").as_deref() != Ok("1"),
                    "GASHO_SENJU_REQUIRE_X11 is set, but GASHO_SENJU_TEST_DISPLAY names no display"
                );
                eprintln!("skipped: GASHO_SENJU_TEST_DISPLAY names no X display of its own (Xvfb) for this test");
                None
            }
        }
    }
}

#[cfg(windows)]
mod machine {
    pub const PLATFORM: &str = "windows-x64";
    pub const FILE: &str = "gasho-senju-windows-x64.zip";
    pub const PROGRAM: &str = "gasho-senju.exe";
    /// A program that does not start on this machine.
    pub const BROKEN: &[u8] = b"this is not a program of Windows";

    pub fn archive(program: &[u8]) -> Vec<u8> {
        gasho_senju_testhub::zip(PROGRAM, program)
    }

    /// Whether this desktop may be used, and the arguments that have gasho-senju run on it (none).
    pub fn desktop() -> Option<Vec<String>> {
        if std::env::var("GASHO_SENJU_TEST_WINDOWS").as_deref() == Ok("1") {
            return Some(Vec::new());
        }
        eprintln!("skipped: GASHO_SENJU_TEST_WINDOWS=1 does not say this desktop may be used");
        None
    }
}

/// Starts the gasho-senju at `program` on the test's desktop, with the fake place of its releases.
#[cfg(not(target_os = "macos"))]
fn start(program: &Path, args: &[String], config: &Path, releases: &Releases) -> Running {
    let mut c = Command::new(program);
    c.args(args)
        .env("GASHO_SENJU_CONFIG", config)
        .env("GASHO_SENJU_RUNLOG", config.with_file_name("runlog"))
        .env("GASHO_SENJU_RELEASES", &releases.url)
        .env_remove("GASHO_SENJU_UPDATED")
        .stdin(Stdio::null());
    #[cfg(target_os = "linux")]
    c.env_remove("DISPLAY");
    Running(c.spawn().unwrap())
}

#[cfg(not(target_os = "macos"))]
#[tokio::test(flavor = "multi_thread")]
async fn an_update_from_gasho_puts_the_new_version_in_the_programs_place_and_starts_it_again() {
    use machine::{BROKEN, FILE, PLATFORM, PROGRAM, archive};
    let Some(desktop) = machine::desktop() else { return };
    let dir = tempfile::tempdir().unwrap();
    // Installed as install.sh and the person put it: the program in a folder.
    let folder = dir.path().join("bin");
    std::fs::create_dir(&folder).unwrap();
    let program = folder.join(PROGRAM);
    std::fs::copy(env!("CARGO_BIN_EXE_gasho-senju"), &program).unwrap();
    let before = std::fs::read(&program).unwrap();
    let newer = std::fs::read(newer()).unwrap();
    let config = dir.path().join("senju.json");
    let log = dir.path().join("senju.jsonl");

    // 9.9.7 does not start here, the archive of 9.9.8 is not the one its manifest tells of, and the newest is right.
    let mut files = release("9.9.7", PLATFORM, FILE, archive(BROKEN));
    files.push((
        "/9.9.8/manifest.json".into(),
        manifest("9.9.8", PLATFORM, FILE, &archive(b"what was published")).into_bytes(),
    ));
    files.push((format!("/9.9.8/{FILE}"), archive(&newer)));
    files.extend(release(NEWER, PLATFORM, FILE, archive(&newer)));
    let releases = Releases::start(files).await;

    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let registration = register(&program, &hub, &config);
    let mut args = vec!["run".to_string()];
    args.extend(desktop);
    args.extend(["--log".to_string(), log.display().to_string()]);
    let _senju = start(&program, &args, &config, &releases);
    let mut conn = hub.next().await;
    assert_eq!(conn.hello["senjuVersion"], gasho_senju_core::VERSION);
    // Gasho can update it here, and it has asked nothing of the releases by itself.
    let status = conn.status().await;
    assert_eq!(status["update"], json!({ "canUpdate": true }), "{status}");
    assert_eq!(releases.asked(), Vec::<String>::new());

    // A version that is no newer is refused, and nothing is downloaded for it.
    let r = conn.update("u0", gasho_senju_core::VERSION).await;
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(releases.asked(), Vec::<String>::new());

    // One that does not start on this machine is not put in its place.
    let r = conn.update("u1", "9.9.7").await;
    assert_eq!(r["ok"], true, "{r}");
    let why = failed(&mut conn, "9.9.7").await;
    assert!(why.contains("起動しません"), "{why}");
    assert_eq!(std::fs::read(&program).unwrap(), before, "nothing was changed");

    // Nor is one whose archive has not the SHA-256 its manifest says.
    let r = conn.update("u2", "9.9.8").await;
    assert_eq!(r["ok"], true, "{r}");
    let why = failed(&mut conn, "9.9.8").await;
    assert!(why.contains("SHA-256"), "{why}");
    assert_eq!(std::fs::read(&program).unwrap(), before, "nothing was changed");
    assert!(
        !folder.join(".gasho-senju-update").exists(),
        "what it downloaded is gone"
    );

    // The right one is, and it starts in this one's place: with its arguments, and its registration as it was.
    let started = updated(&mut hub, &mut conn, "u3").await;
    assert_eq!(started["args"], json!(args), "{started}");
    #[cfg(windows)]
    assert_eq!(started["updated"], "1", "{started}");
    assert_eq!(
        std::fs::read(&program).unwrap(),
        newer,
        "the newer version is in its place"
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), registration);
    assert_eq!(
        releases.asked().last().map(String::as_str),
        Some(format!("/{NEWER}/{FILE}").as_str())
    );
    // The stand-in ends when the Gasho server closes its connection.
    drop(hub);
    tokio::time::sleep(Duration::from_millis(500)).await;
}

/// Where gasho-senju may not write to the folder it is in, it tells Gasho why it cannot be updated from there.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn in_a_folder_it_may_not_write_to_it_tells_why_gasho_cannot_update_it() {
    use std::os::unix::fs::PermissionsExt;
    let Some(desktop) = machine::desktop() else { return };
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("bin");
    std::fs::create_dir(&folder).unwrap();
    let program = folder.join(machine::PROGRAM);
    std::fs::copy(env!("CARGO_BIN_EXE_gasho-senju"), &program).unwrap();
    let before = std::fs::read(&program).unwrap();
    let config = dir.path().join("senju.json");
    let log = dir.path().join("senju.jsonl");
    let mode = |m: u32| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    if std::fs::File::create(folder.join("probe")).is_ok() {
        eprintln!("skipped: this user (root) may write to a folder that is read-only");
        mode(0o755);
        return;
    }

    let newer = std::fs::read(newer()).unwrap();
    let releases = Releases::with(NEWER, machine::PLATFORM, machine::FILE, machine::archive(&newer)).await;
    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    register(&program, &hub, &config);
    let mut args = vec!["run".to_string()];
    args.extend(desktop);
    args.extend(["--log".to_string(), log.display().to_string()]);
    let senju = start(&program, &args, &config, &releases);
    let mut conn = hub.next().await;
    let status = conn.status().await;
    assert_eq!(status["update"]["canUpdate"], false, "{status}");
    let reason = status["update"]["reason"].as_str().unwrap().to_string();
    assert!(reason.contains("書き込めない"), "{reason}");
    assert!(reason.contains(&folder.display().to_string()), "{reason}");

    // An update is refused with the same words, and nothing is downloaded or changed.
    let r = conn.update("u1", NEWER).await;
    assert_eq!(
        r,
        json!({ "type": "update.result", "requestId": "u1", "ok": false, "error": reason })
    );
    assert_eq!(releases.asked(), Vec::<String>::new());
    assert_eq!(std::fs::read(&program).unwrap(), before);
    drop(senju);
    mode(0o755);
}

/// Ends the programs an `open` started, found by an argument only they have.
#[cfg(target_os = "macos")]
struct Opened(String);

#[cfg(target_os = "macos")]
impl Drop for Opened {
    fn drop(&mut self) {
        let _ = Command::new("pkill").args(["-f", "--", &self.0]).status();
    }
}

/// Gasho Senju.app, and the archives of a newer one signed as it is and by someone else (macos/ci/prepare-test.sh).
#[cfg(target_os = "macos")]
fn mac() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let named = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    match (
        named("GASHO_SENJU_MACOS_APP"),
        named("GASHO_SENJU_MACOS_NEWER"),
        named("GASHO_SENJU_MACOS_NEWER_OTHER"),
    ) {
        (Some(app), Some(same), Some(other)) => Some((app, same, other)),
        _ => {
            assert!(
                std::env::var("GASHO_SENJU_REQUIRE_MACOS").as_deref() != Ok("1"),
                "GASHO_SENJU_REQUIRE_MACOS is set, but GASHO_SENJU_MACOS_APP, GASHO_SENJU_MACOS_NEWER and \
                 GASHO_SENJU_MACOS_NEWER_OTHER do not name the app and the archives"
            );
            eprintln!("skipped: no app and no archives of a newer one (macos/ci/prepare-test.sh)");
            None
        }
    }
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn an_update_from_gasho_puts_the_new_app_in_its_place_when_it_is_signed_as_the_one_running() {
    const PLATFORM: &str = "darwin-arm64";
    const FILE: &str = "gasho-senju-darwin-arm64.zip";
    let Some((app, same, other)) = mac() else { return };
    let dir = tempfile::tempdir().unwrap();
    // Installed as install.sh puts it: the app in a folder of applications.
    let applications = dir.path().join("Applications");
    std::fs::create_dir(&applications).unwrap();
    let installed = applications.join("Gasho Senju.app");
    let copied = Command::new("ditto").arg(&app).arg(&installed).status().unwrap();
    assert!(copied.success(), "the app is copied");
    let program = installed.join("Contents/MacOS/gasho-senju");
    let before = std::fs::read(&program).unwrap();
    let config = dir.path().join("senju.json");
    let log = dir.path().join("senju.jsonl");

    // 9.9.8 is signed by someone else; the newest is signed as the app that runs.
    let mut files = release("9.9.8", PLATFORM, FILE, std::fs::read(&other).unwrap());
    files.extend(release(NEWER, PLATFORM, FILE, std::fs::read(&same).unwrap()));
    let releases = Releases::start(files).await;

    let mut hub = TestHub::start(vec![Answer::Welcome], None).await;
    let registration = register(&program, &hub, &config);
    let args = vec!["run".to_string(), "--log".to_string(), log.display().to_string()];
    // Opened by LaunchServices, as install.sh opens it.
    let opened = Command::new("open")
        .arg("-n")
        .arg("--env")
        .arg(format!("GASHO_SENJU_CONFIG={}", config.display()))
        .arg("--env")
        .arg(format!(
            "GASHO_SENJU_RUNLOG={}",
            config.with_file_name("runlog").display()
        ))
        .arg("--env")
        .arg(format!("GASHO_SENJU_RELEASES={}", releases.url))
        .arg(&installed)
        .arg("--args")
        .args(&args)
        .status()
        .unwrap();
    assert!(opened.success(), "Gasho Senju.app opens");
    let _opened = Opened(format!("--log {}", log.display()));
    let mut conn = hub.next().await;
    assert_eq!(conn.hello["senjuVersion"], gasho_senju_core::VERSION);
    let status = conn.status().await;
    assert_eq!(status["update"], json!({ "canUpdate": true }), "{status}");

    // An app that someone else signed is not put in its place.
    let r = conn.update("u1", "9.9.8").await;
    assert_eq!(r["ok"], true, "{r}");
    let why = failed(&mut conn, "9.9.8").await;
    assert!(why.contains("署名"), "{why}");
    assert_eq!(std::fs::read(&program).unwrap(), before, "nothing was changed");
    assert!(
        !applications.join(".gasho-senju-update").exists(),
        "what it downloaded is gone"
    );

    // The one signed as the app that runs is, and LaunchServices opens it in this one's place: with its arguments, the
    // registration and the place of the releases it had.
    let started = updated(&mut hub, &mut conn, "u2").await;
    assert_eq!(started["args"], json!(args), "{started}");
    assert_ne!(
        std::fs::read(&program).unwrap(),
        before,
        "the newer version is in its place"
    );
    let said = Command::new(&program).arg("version").output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&said.stdout).trim(),
        format!("gasho-senju {NEWER}")
    );
    let verified = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&installed)
        .status()
        .unwrap();
    assert!(verified.success(), "the app in its place is as it was signed");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), registration);
    drop(hub);
    tokio::time::sleep(Duration::from_millis(500)).await;
}
