// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! `gasho-senju register` with a fake Gasho server: the registration code comes from --code, else from
//! GASHO_SENJU_CODE. It needs no desktop, so it runs on every system.
use std::path::Path;
use std::process::{Command, Stdio};

use gasho_senju_testhub::{Answer, CODE, DEVICE_ID, TestHub};
use serde_json::json;

/// `gasho-senju register --server <the fake Gasho server> <args>`, without a code in the environment.
fn register(hub: &TestHub, config: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_gasho-senju"));
    c.args(["register", "--server", &hub.url])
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
    let out = register(&hub, &config, &["--name", "desk"])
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

    let out = register(&hub, &config, &args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = register(&hub, &config, &args)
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
        let mut c = register(&hub, &config, &["--name", "desk"]);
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
    let out = register(&hub, &config, &[])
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
