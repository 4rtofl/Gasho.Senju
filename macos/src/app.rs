// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The app around gasho-senju on macOS: AppKit runs on the main thread (the mark in the menu bar, the callbacks of the
//! screens), with no window and no icon in the Dock, and gasho-senju's work on another thread. The program ends when
//! the work does, or when the person ends it from the mark.
use dispatch2::run_on_main;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSAlert, NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::NSString;

/// Runs `work` on a thread of its own and the app on this one (the main thread) until `work` ends: then the program
/// ends, with what `work` failed with on its standard error.
pub fn run(work: impl FnOnce() -> Result<(), String> + Send + 'static) -> ! {
    let mtm = MainThreadMarker::new().expect("the app runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    std::thread::Builder::new()
        .name("gasho-senju".into())
        .spawn(move || {
            let code = match work() {
                Ok(()) => 0,
                Err(e) => {
                    gasho_senju_core::log_error!("{e}");
                    1
                }
            };
            std::process::exit(code);
        })
        .expect("a thread starts");
    app.run();
    std::process::exit(0);
}

/// Shows why gasho-senju does not start or ended, when no terminal shows its standard error (it was opened from the
/// Finder), and waits until the person closes the window. On the main thread, or on another one while [`run`] runs.
pub fn alert(title: &str, text: &str) {
    run_on_main(|mtm| {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        let a: Retained<NSAlert> = NSAlert::new(mtm);
        a.setMessageText(&NSString::from_str(title));
        a.setInformativeText(&NSString::from_str(text));
        a.runModal();
    });
}
