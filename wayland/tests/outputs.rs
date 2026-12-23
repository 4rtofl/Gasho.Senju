// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The watch of the desktop's outputs when the compositor goes and comes back, as kwin does when it is started again
//! (4rtofl/Gasho.Epic#1646), on compositors with one output that run in the test. It needs no desktop.
#![cfg(target_os = "linux")]

use std::os::unix::net::UnixStream;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use gasho_senju_wayland::outputs::Outputs;
use wayland_server::protocol::wl_output::{self, WlOutput};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New};

/// A compositor. It ends, with its connections, when this is dropped.
struct Compositor {
    scales: mpsc::Sender<i32>,
}

struct Desktop {
    scale: i32,
    bound: Vec<WlOutput>,
}

impl Compositor {
    fn start(client: UnixStream) -> Compositor {
        let (scales, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut display = Display::<Desktop>::new().unwrap();
            let mut handle = display.handle();
            handle.create_global::<Desktop, WlOutput, _>(3, ());
            handle.insert_client(client, Arc::new(())).unwrap();
            let mut desktop = Desktop {
                scale: 1,
                bound: Vec::new(),
            };
            loop {
                let _ = display.dispatch_clients(&mut desktop);
                match rx.try_recv() {
                    Ok(scale) => {
                        desktop.scale = scale;
                        for output in &desktop.bound {
                            output.scale(scale);
                            output.done();
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => return,
                }
                let _ = display.flush_clients();
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        Compositor { scales }
    }

    /// The person scales the output.
    fn scale(&self, to: i32) {
        self.scales.send(to).unwrap();
    }
}

impl GlobalDispatch<WlOutput, ()> for Desktop {
    fn bind(
        desktop: &mut Desktop,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlOutput>,
        _: &(),
        init: &mut DataInit<'_, Desktop>,
    ) {
        let output = init.init(new, ());
        output.scale(desktop.scale);
        output.done();
        desktop.bound.push(output);
    }
}

impl Dispatch<WlOutput, ()> for Desktop {
    fn request(
        _: &mut Desktop,
        _: &Client,
        _: &WlOutput,
        _: wl_output::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Desktop>,
    ) {
    }
}

/// Waits for a change, for at most 5 s.
async fn changed(outputs: &mut Outputs) -> bool {
    tokio::time::timeout(Duration::from_secs(5), outputs.changed())
        .await
        .is_ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_told_after_the_compositor_went_and_came_back() {
    // A compositor for each time it is connected to.
    let (started, compositors) = mpsc::channel();
    let mut outputs = Outputs::new(move || {
        let (ours, theirs) = UnixStream::pair().unwrap();
        started.send(Compositor::start(ours)).unwrap();
        wayland_client::Connection::from_socket(theirs).map_err(|e| e.to_string())
    });

    outputs.watch().await.unwrap();
    let first = compositors.try_recv().unwrap();
    first.scale(2);
    assert!(changed(&mut outputs).await, "the change");
    // What is still watched is not watched anew.
    outputs.watch().await.unwrap();
    assert!(compositors.try_recv().is_err());

    // The compositor's outputs go with it.
    drop(first);
    assert!(changed(&mut outputs).await, "the compositor's end");

    outputs.watch().await.unwrap();
    let second = compositors.try_recv().expect("the outputs are watched anew");
    second.scale(2);
    assert!(changed(&mut outputs).await, "the change after it came back");
}
