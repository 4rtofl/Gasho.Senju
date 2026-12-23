// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju's clipboards, on a compositor that runs in the test (fake_compositor): when Japanese is pasted, the app
//! it is pasted in gets it, and what a person copied stays on the clipboard, or comes back to it. It needs no desktop,
//! and reaches what the desktops of senju/tests/wayland.rs do not show: apps that are slow to paste, or never hand over
//! what was copied from them, programs that follow the clipboard, a compositor that starts again, and Hyprland's
//! data-control.
#![cfg(target_os = "linux")]

mod fake_compositor;

use std::thread::sleep;
use std::time::{Duration, Instant};

use fake_compositor::{Answer, FakeCompositor, Holder, read_each};
use gasho_senju_wayland::{APP_ID, clipboard, hyprland};

const TEXT: &str = "text/plain;charset=utf-8";
const PNG: &str = "image/png";
const JAPANESE: &str = "日本語";

/// What gasho-senju pastes with: `put`, then Ctrl+V, then `put_back`.
trait Pasting: Sync {
    fn put(&self, text: &str) -> Result<(), String>;
    fn put_back(&self) -> Result<(), String>;
}

macro_rules! pasting {
    ($($clipboard:ty),*) => {$(
        impl Pasting for $clipboard {
            fn put(&self, text: &str) -> Result<(), String> {
                <$clipboard>::put(self, text)
            }
            fn put_back(&self) -> Result<(), String> {
                <$clipboard>::put_back(self)
            }
        }
    )*};
}
pasting!(clipboard::Clipboard, hyprland::clipboard::Clipboard);

/// Runs `test` with each of the two clipboards, on a desktop of its own.
fn each(test: impl Fn(&FakeCompositor, &dyn Pasting)) {
    {
        eprintln!("the clipboard on GNOME and KDE (wl_data_device):");
        let desktop = FakeCompositor::start();
        let clip = clipboard::Clipboard::on(desktop.connector(), APP_ID).unwrap();
        test(&desktop, &clip);
    }
    {
        eprintln!("the clipboard on Hyprland (data-control):");
        let desktop = FakeCompositor::start();
        let clip = hyprland::clipboard::Clipboard::on(desktop.connector()).unwrap();
        test(&desktop, &clip);
    }
}

/// Pastes Japanese as a command does, in an app that reads it.
fn paste_japanese(desktop: &FakeCompositor, clip: &dyn Pasting) {
    clip.put(JAPANESE).unwrap();
    assert_eq!(desktop.paste(TEXT).as_deref(), Some(JAPANESE.as_bytes()));
    clip.put_back().unwrap();
}

#[test]
fn what_cannot_be_read_stays_on_the_clipboard_however_often_text_is_put_there() {
    each(|desktop, clip| {
        let types: Vec<String> = (0..10).map(|i| format!("image/x-{i}")).collect();
        let content: Vec<_> = types.iter().map(|t| (t.as_str(), Answer::Never)).collect();
        desktop.copy(&content);
        for time in 1..=2 {
            let began = Instant::now();
            assert!(clip.put(JAPANESE).is_err(), "time {time}");
            // All of the types together have 2 s, and the window that reads them a moment to come and go.
            assert!(began.elapsed() < Duration::from_secs(4), "{:?}", began.elapsed());
            assert_eq!(desktop.holder(), Holder::App, "time {time}");
            assert!(!desktop.has_window(), "the focus is given back");
        }
    });
}

#[test]
fn what_an_app_copies_while_japanese_is_pasted_is_not_overwritten() {
    each(|desktop, clip| {
        desktop.copy(&[(TEXT, Answer::Now("前".as_bytes()))]);
        clip.put(JAPANESE).unwrap();
        assert_eq!(desktop.paste(TEXT).as_deref(), Some(JAPANESE.as_bytes()));
        desktop.copy(&[(TEXT, Answer::Now("後".as_bytes()))]);
        clip.put_back().unwrap();
        assert_eq!(desktop.holder(), Holder::App);

        // The next time, that is what comes back.
        paste_japanese(desktop, clip);
        assert_eq!(desktop.paste(TEXT).as_deref(), Some("後".as_bytes()));
    });
}

#[test]
fn what_an_app_copies_stays_when_it_cannot_be_compared_with_the_pasted_text() {
    const PICTURE: &[(&str, Answer)] = &[(PNG, Answer::Now(b"\x89PNG\r\n\x1a\n"))];
    const NEVER_HANDED_OVER: &[(&str, Answer)] = &[(TEXT, Answer::Never)];
    each(|desktop, clip| {
        for copied in [PICTURE, NEVER_HANDED_OVER] {
            desktop.copy(&[(TEXT, Answer::Now("前".as_bytes()))]);
            clip.put(JAPANESE).unwrap();
            assert_eq!(desktop.paste(TEXT).as_deref(), Some(JAPANESE.as_bytes()));
            desktop.copy(copied);
            clip.put_back().unwrap();
            assert_eq!(desktop.holder(), Holder::App);
        }
    });
}

#[test]
fn what_an_app_copies_while_the_clipboard_is_read_is_not_replaced() {
    each(|desktop, clip| {
        desktop.copy(&[(TEXT, Answer::After(Duration::from_millis(300), "前".as_bytes()))]);
        std::thread::scope(|s| {
            let put = s.spawn(|| clip.put(JAPANESE));
            desktop.until_asked();
            desktop.copy(&[(TEXT, Answer::Now("後".as_bytes()))]);
            assert!(put.join().unwrap().is_err());
        });
        assert_eq!(desktop.holder(), Holder::App);
        assert_eq!(desktop.paste(TEXT).as_deref(), Some("後".as_bytes()));
    });
}

#[test]
fn the_clipboard_has_again_what_it_had() {
    each(|desktop, clip| {
        paste_japanese(desktop, clip);
        assert_eq!(desktop.holder(), Holder::Nobody);

        let png = b"\x89PNG\r\n\x1a\n";
        desktop.copy(&[(TEXT, Answer::Now("前".as_bytes())), (PNG, Answer::Now(png))]);
        // The second time, it is gasho-senju that has what it put back.
        for _ in 0..2 {
            paste_japanese(desktop, clip);
            assert_eq!(desktop.paste(TEXT).as_deref(), Some("前".as_bytes()));
            assert_eq!(desktop.paste(PNG).as_deref(), Some(&png[..]));
        }
    });
}

/// An app copies in more types than gasho-senju writes at once, each longer than a pipe holds (64 KiB): it is written
/// only as it is read. The types, and what each has.
fn copy_in_many_types(desktop: &FakeCompositor) -> (Vec<String>, Vec<&'static [u8]>) {
    let types: Vec<String> = (0..20).map(|i| format!("image/x-{i}")).collect();
    let bytes: Vec<&'static [u8]> = (0..20u8)
        .map(|i| {
            let picture: &'static [u8] = vec![i; 200_000].leak();
            picture
        })
        .collect();
    let content: Vec<(&str, Answer)> = types
        .iter()
        .zip(bytes.iter().copied())
        .map(|(t, b)| (t.as_str(), Answer::Now(b)))
        .collect();
    desktop.copy(&content);
    (types, bytes)
}

#[test]
fn a_client_that_reads_every_type_at_once_gets_all_of_what_was_put_back() {
    each(|desktop, clip| {
        let (types, bytes) = copy_in_many_types(desktop);
        paste_japanese(desktop, clip);
        assert_eq!(desktop.holder(), Holder::Senju);
        let pipes = desktop.ask_for(&types);
        // gasho-senju is asked for all of them before the first is read.
        sleep(Duration::from_millis(200));
        for ((mime, bytes), got) in types.iter().zip(bytes).zip(read_each(pipes)) {
            assert!(got == bytes, "{mime}: {} bytes", got.len());
        }
    });
}

#[test]
fn clients_that_never_read_do_not_keep_others_from_what_was_put_back() {
    each(|desktop, clip| {
        let (types, bytes) = copy_in_many_types(desktop);
        paste_japanese(desktop, clip);
        let _never_read = desktop.ask_for(&types[..10]);
        let got = desktop.paste(&types[10]).unwrap();
        assert!(got == bytes[10], "{} bytes", got.len());
    });
}

#[test]
fn an_app_that_pastes_a_second_later_gets_the_text_though_the_desktop_read_it_at_once() {
    each(|desktop, clip| {
        desktop.read_at_once();
        desktop.copy(&[(TEXT, Answer::Now("前".as_bytes()))]);
        clip.put(JAPANESE).unwrap();
        std::thread::scope(|s| {
            let back = s.spawn(|| clip.put_back());
            sleep(Duration::from_secs(1));
            assert_eq!(desktop.paste(TEXT).as_deref(), Some(JAPANESE.as_bytes()));
            back.join().unwrap().unwrap();
        });
        assert_eq!(desktop.paste(TEXT).as_deref(), Some("前".as_bytes()));
    });
}

#[test]
fn what_was_copied_comes_back_when_nobody_reads_the_text() {
    each(|desktop, clip| {
        desktop.copy(&[(TEXT, Answer::Now("前".as_bytes()))]);
        clip.put(JAPANESE).unwrap();
        let began = Instant::now();
        clip.put_back().unwrap();
        // 2 s for somebody to read it, and the window that puts back what was there a moment to come and go.
        assert!(began.elapsed() < Duration::from_secs(4), "{:?}", began.elapsed());
        assert_eq!(desktop.paste(TEXT).as_deref(), Some("前".as_bytes()));
    });
}

#[test]
fn what_was_copied_comes_back_though_another_client_took_the_text_over() {
    each(|desktop, clip| {
        let png = b"\x89PNG\r\n\x1a\n";
        desktop.take_over_at_once();
        desktop.copy(&[(TEXT, Answer::Now("前".as_bytes())), (PNG, Answer::Now(png))]);
        clip.put(JAPANESE).unwrap();
        desktop.until_held_by(Holder::App);
        assert_eq!(desktop.paste(TEXT).as_deref(), Some(JAPANESE.as_bytes()));
        clip.put_back().unwrap();
        assert_eq!(desktop.paste(TEXT).as_deref(), Some("前".as_bytes()));
        assert_eq!(desktop.paste(PNG).as_deref(), Some(&png[..]));
    });
}

#[test]
fn japanese_is_pasted_after_the_compositor_started_again() {
    each(|desktop, clip| {
        paste_japanese(desktop, clip);
        desktop.restart();
        desktop.copy(&[(TEXT, Answer::Now("前".as_bytes()))]);
        paste_japanese(desktop, clip);
        assert_eq!(desktop.paste(TEXT).as_deref(), Some("前".as_bytes()));
    });
}
