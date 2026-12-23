// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Screen capture for Hyprland using `zwlr_screencopy_manager_v1` and `wl_shm` backed by a `memfd`.
//! Pixels are copied from the `memfd` with standard `File` reads so no `unsafe` `mmap` is required.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use gasho_senju_core::image::Frame;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_output::{Transform, WlOutput};
use wayland_client::protocol::wl_shm::{Format as ShmFormat, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1::{
    self, Flags as FrameFlags, ZwlrScreencopyFrameV1,
};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;

use crate::hyprland::is_rotated;

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(3);

/// A supported 32-bit `wl_shm` pixel format offered by the compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ShmSpec {
    format: ShmFormat,
    width: u32,
    height: u32,
    stride: u32,
}

fn supported_format(format: ShmFormat) -> bool {
    matches!(
        format,
        ShmFormat::Xrgb8888 | ShmFormat::Argb8888 | ShmFormat::Xbgr8888 | ShmFormat::Abgr8888
    )
}

/// Converts a single 32-bit little-endian `wl_shm` pixel row buffer into packed RGB bytes.
fn decode_to_rgb(data: &[u8], spec: ShmSpec, y_invert: bool) -> Result<Frame, String> {
    let min_row = spec
        .width
        .checked_mul(4)
        .ok_or_else(|| "frame width overflow".to_string())?;
    if spec.stride < min_row {
        return Err(format!(
            "invalid stride {} for {}px wide frame",
            spec.stride, spec.width
        ));
    }
    let expected = (spec.stride as usize)
        .checked_mul(spec.height as usize)
        .ok_or_else(|| "frame size overflow".to_string())?;
    if data.len() < expected {
        return Err(format!(
            "screencopy buffer too small: got {} bytes, expected {expected}",
            data.len()
        ));
    }
    let bgr = matches!(spec.format, ShmFormat::Xrgb8888 | ShmFormat::Argb8888);
    let width = spec.width as usize;
    let height = spec.height as usize;
    let stride = spec.stride as usize;
    let mut rgb = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        let src_y = if y_invert { height - 1 - y } else { y };
        let row = &data[src_y * stride..src_y * stride + width * 4];
        for px in row.as_chunks::<4>().0 {
            if bgr {
                // Little-endian XRGB/ARGB is [B, G, R, X/A].
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            } else {
                // Little-endian XBGR/ABGR is [R, G, B, X/A].
                rgb.extend_from_slice(&[px[0], px[1], px[2]]);
            }
        }
    }
    Ok(Frame::new(spec.width, spec.height, rgb))
}

/// The picture as the person sees the screen. Hyprland up to 0.56 hands over a screen that stands on its side as its
/// output's own pixels, `own` of them, and from 0.57 on upright: only how wide and high the picture is tells which.
/// The former is turned as `grim` does it. A square one is left as it is.
pub fn upright(frame: Frame, transform: Transform, own: (i32, i32)) -> Frame {
    let (w, h) = (frame.width, frame.height);
    let as_the_output_is = w.cmp(&h) == own.0.cmp(&own.1) && w != h;
    if !is_rotated(transform) || !as_the_output_is {
        return frame;
    }
    let mut rgb = Vec::with_capacity(frame.rgb.len());
    for y in 0..w {
        for x in 0..h {
            // The pixel that comes to (x, y).
            let (from_x, from_y) = match transform {
                Transform::_90 => (y, h - 1 - x),
                Transform::_270 => (w - 1 - y, x),
                Transform::Flipped90 => (y, x),
                _ => (w - 1 - y, h - 1 - x),
            };
            rgb.extend_from_slice(&frame.pixel(from_x, from_y));
        }
    }
    Frame::new(h, w, rgb)
}

#[derive(Default)]
struct CaptureState {
    chosen: Option<ShmSpec>,
    buffer_done: bool,
    y_invert: bool,
    ready: bool,
    failed: bool,
}

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for CaptureState {
            fn event(_: &mut CaptureState, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<CaptureState>) {}
        }
    )*};
}
ignore_events!(WlShmPool, WlBuffer);

impl Dispatch<ZwlrScreencopyFrameV1, ()> for CaptureState {
    fn event(
        state: &mut CaptureState,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<CaptureState>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                if let WEnum::Value(fmt) = format
                    && supported_format(fmt)
                    && width > 0
                    && height > 0
                {
                    let prefer = matches!(fmt, ShmFormat::Xrgb8888 | ShmFormat::Xbgr8888);
                    if state.chosen.is_none() || prefer {
                        state.chosen = Some(ShmSpec {
                            format: fmt,
                            width,
                            height,
                            stride,
                        });
                    }
                }
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                state.buffer_done = true;
            }
            zwlr_screencopy_frame_v1::Event::Flags { flags: WEnum::Value(f) } => {
                state.y_invert = f.contains(FrameFlags::YInvert);
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                state.ready = true;
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                state.failed = true;
            }
            _ => {}
        }
    }
}

fn dispatch_until(
    conn: &Connection,
    queue: &mut EventQueue<CaptureState>,
    state: &mut CaptureState,
    deadline: Instant,
    done: impl Fn(&CaptureState) -> bool,
) -> Result<(), String> {
    while !done(state) {
        queue.dispatch_pending(state).map_err(|e| e.to_string())?;
        if done(state) {
            return Ok(());
        }
        conn.flush().map_err(|e| e.to_string())?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("screencopy timed out".into());
        }
        let ts = Timespec {
            tv_sec: remaining.as_secs() as i64,
            tv_nsec: remaining.subsec_nanos() as i64,
        };
        let conn_fd = guard.connection_fd();
        let mut pfd = [PollFd::new(&conn_fd, PollFlags::IN)];
        match poll(&mut pfd, Some(&ts)) {
            Ok(0) => return Err("screencopy timed out".into()),
            Ok(_) => {
                guard.read().map_err(|e| e.to_string())?;
            }
            Err(e) if e == rustix::io::Errno::INTR => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

/// Captures a single output frame without the cursor overlay (`overlay_cursor = 0`).
pub fn capture_output(
    conn: &Connection,
    manager: &ZwlrScreencopyManagerV1,
    shm: &WlShm,
    output: &WlOutput,
) -> Result<Frame, String> {
    let mut queue = conn.new_event_queue::<CaptureState>();
    let qh = queue.handle();
    let mut state = CaptureState::default();
    let deadline = Instant::now() + CAPTURE_TIMEOUT;
    let frame = manager.capture_output(0, output, &qh, ());
    let wait_buffer_done = manager.version() >= 3;

    let result = (|| {
        dispatch_until(conn, &mut queue, &mut state, deadline, |s| {
            s.failed
                || if wait_buffer_done {
                    s.buffer_done
                } else {
                    s.chosen.is_some()
                }
        })?;
        if state.failed {
            return Err("compositor refused screencopy frame".into());
        }
        let spec = state
            .chosen
            .ok_or_else(|| "compositor offered no supported 32-bit wl_shm format".to_string())?;
        let byte_len = (spec.stride as usize)
            .checked_mul(spec.height as usize)
            .ok_or_else(|| "screencopy buffer size overflow".to_string())?;
        let size_i32 = i32::try_from(byte_len).map_err(|_| "screencopy buffer too large for wl_shm".to_string())?;

        let fd = memfd_create("gasho-senju-screencopy", MemfdFlags::CLOEXEC)
            .map_err(|e| format!("memfd_create failed: {e}"))?;
        ftruncate(&fd, byte_len as u64).map_err(|e| format!("ftruncate failed: {e}"))?;
        let pool = shm.create_pool(fd.as_fd(), size_i32, &qh, ());
        let buffer = pool.create_buffer(
            0,
            spec.width as i32,
            spec.height as i32,
            spec.stride as i32,
            spec.format,
            &qh,
            (),
        );
        frame.copy(&buffer);

        let copied = dispatch_until(conn, &mut queue, &mut state, deadline, |s| s.ready || s.failed);
        buffer.destroy();
        pool.destroy();
        copied?;
        if state.failed {
            return Err("compositor failed to copy output frame".into());
        }

        let mut file = File::from(fd);
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let mut data = vec![0u8; byte_len];
        file.read_exact(&mut data).map_err(|e| e.to_string())?;
        decode_to_rgb(&data, spec, state.y_invert)
    })();

    frame.destroy();
    let _ = conn.flush();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_xrgb_and_xbgr_with_stride_and_y_invert() {
        let spec = ShmSpec {
            format: ShmFormat::Xrgb8888,
            width: 2,
            height: 2,
            stride: 12,
        };
        // Row 0: red, green (+ 4 bytes padding)
        // Row 1: blue, white (+ 4 bytes padding)
        let data = vec![
            0x00, 0x00, 0xff, 0xff, 0x00, 0xff, 0x00, 0xff, 0xaa, 0xaa, 0xaa, 0xaa, 0xff, 0x00, 0x00, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xbb, 0xbb, 0xbb, 0xbb,
        ];
        let normal = decode_to_rgb(&data, spec, false).unwrap();
        assert_eq!(normal.pixel(0, 0), [255, 0, 0]);
        assert_eq!(normal.pixel(1, 0), [0, 255, 0]);
        assert_eq!(normal.pixel(0, 1), [0, 0, 255]);
        assert_eq!(normal.pixel(1, 1), [255, 255, 255]);

        let flipped = decode_to_rgb(&data, spec, true).unwrap();
        assert_eq!(flipped.pixel(0, 0), [0, 0, 255]);
        assert_eq!(flipped.pixel(1, 1), [0, 255, 0]);

        let bgr_spec = ShmSpec {
            format: ShmFormat::Xbgr8888,
            width: 1,
            height: 1,
            stride: 4,
        };
        let bgr = decode_to_rgb(&[10, 20, 30, 255], bgr_spec, false).unwrap();
        assert_eq!(bgr.pixel(0, 0), [10, 20, 30]);
    }

    /// Rows of pixels, each of the grey its letter is.
    fn rows(rows: &[&str]) -> Frame {
        let rgb = rows.iter().flat_map(|r| r.bytes()).flat_map(|c| [c; 3]).collect();
        Frame::new(rows[0].len() as u32, rows.len() as u32, rgb)
    }

    #[test]
    fn a_picture_of_a_turned_screen_is_made_upright_as_grim_does() {
        // What Hyprland up to 0.56 hands over: the output's own 3x2 pixels, of a screen that is 2x3.
        let as_the_output_is = rows(&["abc", "def"]);
        for (transform, upright_) in [
            (Transform::_90, ["da", "eb", "fc"]),
            (Transform::_270, ["cf", "be", "ad"]),
            (Transform::Flipped90, ["ad", "be", "cf"]),
            (Transform::Flipped270, ["fc", "eb", "da"]),
        ] {
            assert_eq!(
                upright(as_the_output_is.clone(), transform, (3, 2)).rgb,
                rows(&upright_).rgb,
                "{transform:?}"
            );
            // From 0.57 on, it is upright already.
            let already = rows(&upright_);
            assert_eq!(upright(already.clone(), transform, (3, 2)), already, "{transform:?}");
        }
        // A screen that is not on its side is handed over as it is shown.
        for transform in [Transform::Normal, Transform::_180, Transform::Flipped] {
            assert_eq!(upright(as_the_output_is.clone(), transform, (3, 2)), as_the_output_is);
        }
    }
}
