// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! A stand-in of a newer gasho-senju, for the tests of the updates (senju/tests/update.rs): what a release of version
//! `NEWER` would have in its archive. Asked its version, it says `gasho-senju 9.9.9`. Started any other way, as the
//! gasho-senju it replaced starts it, it reads the registration that one had (GASHO_SENJU_CONFIG), says hello to the
//! Gasho server with it as that version, tells how it was started (`started`: its arguments, and whether an update
//! started it), and stays until the Gasho server closes the connection. It shows no screen and takes no command.
use std::process::ExitCode;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use gasho_senju_testhub::NEWER;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

/// How long it stays at most: a test that forgot it does not leave it for ever.
const STAYS: Duration = Duration::from_secs(120);

async fn run(args: Vec<String>) -> Result<(), String> {
    let config = std::env::var("GASHO_SENJU_CONFIG").map_err(|_| "GASHO_SENJU_CONFIG is not set".to_string())?;
    let text = std::fs::read_to_string(&config).map_err(|e| format!("{config}: {e}"))?;
    let registration: Value = serde_json::from_str(&text).map_err(|e| format!("{config}: {e}"))?;
    let server = registration["server"].as_str().unwrap_or_default();
    let url = format!("{}/ws/senju", server.replacen("http", "ws", 1));
    let (mut ws, _) = tokio_tungstenite::connect_async(url.as_str())
        .await
        .map_err(|e| format!("{url}: {e}"))?;
    let hello = json!({
        "type": "hello",
        "deviceId": registration["deviceId"],
        "token": registration["token"],
        "senjuVersion": NEWER,
        "platform": "x11",
    });
    let started = json!({
        "type": "started",
        "args": args,
        "updated": std::env::var("GASHO_SENJU_UPDATED").ok(),
    });
    for m in [hello, started] {
        ws.send(Message::text(m.to_string())).await.map_err(|e| e.to_string())?;
    }
    let _ = tokio::time::timeout(STAYS, async {
        while let Some(Ok(frame)) = ws.next().await {
            if matches!(frame, Message::Close(_)) {
                break;
            }
        }
    })
    .await;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("version") {
        println!("gasho-senju {NEWER}");
        return ExitCode::SUCCESS;
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime starts");
    match rt.block_on(run(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gasho-senju-newer: {e}");
            ExitCode::FAILURE
        }
    }
}
