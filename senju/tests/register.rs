// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! `gasho-senju register`, with a fake Gasho server: the registration code comes from --code, else from
//! GASHO_SENJU_CODE, and over plain http to another machine, it registers and warns. It needs no desktop, so it runs on
//! every system, but for what one of them alone has.
use std::path::Path;
use std::process::{Command, Stdio};

use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, TestHub};
use serde_json::json;

/// `gasho-senju register --server <server> <args>`, without a code in the environment.
fn register(server: &str, config: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_gasho-senju"));
    c.args(["register", "--server", server])
        .args(args)
        .env("GASHO_SENJU_CONFIG", config)
        .env_remove("GASHO_SENJU_CODE")
        .stdin(Stdio::null());
    c
}

#[tokio::test(flavor = "multi_thread")]
async fn without_code_the_one_in_the_environment_registers() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let out = register(&hub.url, &config, &["--name", "desk"])
        .env("GASHO_SENJU_CODE", CODE)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        hub.pairs(),
        vec![json!({ "code": CODE, "kind": "senju", "name": "desk" })]
    );
    assert!(std::fs::read_to_string(&config).unwrap().contains(DEVICE_ID));
}

#[tokio::test(flavor = "multi_thread")]
async fn code_registers_whatever_the_environment_has() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let args = ["--code", CODE, "--name", "desk"];
    let want = json!({ "code": CODE, "kind": "senju", "name": "desk" });

    let out = register(&hub.url, &config, &args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = register(&hub.url, &config, &args)
        .env("GASHO_SENJU_CODE", "WXYZ-9876")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(hub.pairs(), vec![want.clone(), want]);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_any_code_it_asks_for_one_and_sends_nothing() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    // Set to nothing is as not set.
    for empty in [false, true] {
        let mut c = register(&hub.url, &config, &["--name", "desk"]);
        if empty {
            c.env("GASHO_SENJU_CODE", "");
        }
        let out = c.output().unwrap();
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("--code") && err.contains("GASHO_SENJU_CODE"), "{err}");
    }
    assert!(hub.pairs().is_empty(), "{:?}", hub.pairs());
    assert!(!config.exists());
}

/// Registering starts one program, on macOS only: scutil, for the Mac's name. Here it is one that names the Mac after
/// what it was given.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn the_program_that_names_the_mac_is_not_given_the_code() {
    use std::os::unix::fs::PermissionsExt;

    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("senju.json");
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let scutil = bin.join("scutil");
    std::fs::write(
        &scutil,
        "#!/bin/sh\nif [ -n \"${GASHO_SENJU_CODE+set}\" ]; then echo 'given the code'; else echo 'not given it'; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&scutil, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = register(&hub.url, &config, &[])
        .env("GASHO_SENJU_CODE", CODE)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        hub.pairs(),
        vec![json!({ "code": CODE, "kind": "senju", "name": "not given it" })]
    );
}

/// Registers with `server`: what it wrote to the standard error, and the URL it kept.
#[cfg(target_os = "linux")]
fn warned_and_kept(server: &str) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("senju.json");
    let out = register(server, &file, &["--code", CODE, "--name", "desk"])
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{err}");
    let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    (err, kept["server"].as_str().unwrap().to_string())
}

/// 0.0.0.0 is this machine to Linux's connect, though no loopback address: a Gasho server on another machine, to the
/// warning.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn registering_over_plain_http_warns_except_on_this_machine() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let here = hub.url.clone();
    let elsewhere = here.replace("127.0.0.1", "0.0.0.0");
    let there = elsewhere.clone();
    let (warned, kept) = tokio::task::spawn_blocking(move || warned_and_kept(&there))
        .await
        .unwrap();
    assert!(
        warned.contains("http://0.0.0.0") && warned.contains("not encrypted"),
        "{warned}"
    );
    assert_eq!(kept, elsewhere);
    let (quiet, _) = tokio::task::spawn_blocking(move || warned_and_kept(&here))
        .await
        .unwrap();
    assert_eq!(quiet, "");
}
