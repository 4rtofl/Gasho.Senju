// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! `gasho-senju register`, with a fake Gasho server: over plain http to another machine, it registers and warns.
//!
//! 0.0.0.0 is this machine to Linux's connect, though no loopback address: a Gasho server on another machine, to the
//! warning.
#![cfg(target_os = "linux")]

use std::process::Command;

use gasho_senju_testhub::{Answer, CODE, TestHub};

/// Registers with `server`: what it wrote to the standard error, and the URL it kept.
fn register(server: &str) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("senju.json");
    let out = Command::new(env!("CARGO_BIN_EXE_gasho-senju"))
        .args(["register", "--server", server, "--code", CODE, "--name", "desk"])
        .env("GASHO_SENJU_CONFIG", &file)
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{err}");
    let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    (err, kept["server"].as_str().unwrap().to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn registering_over_plain_http_warns_except_on_this_machine() {
    let hub = TestHub::start(vec![Answer::Welcome], None).await;
    let here = hub.url.clone();
    let elsewhere = here.replace("127.0.0.1", "0.0.0.0");
    let there = elsewhere.clone();
    let (warned, kept) = tokio::task::spawn_blocking(move || register(&there)).await.unwrap();
    assert!(
        warned.contains("http://0.0.0.0") && warned.contains("not encrypted"),
        "{warned}"
    );
    assert_eq!(kept, elsewhere);
    let (quiet, _) = tokio::task::spawn_blocking(move || register(&here)).await.unwrap();
    assert_eq!(quiet, "");
}
