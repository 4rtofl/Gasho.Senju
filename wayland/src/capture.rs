// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The ScreenCast's frames, by PipeWire (on the remote the portal opened): one stream for each screen, read on a
//! thread of its own. The desktop sends a frame whenever the screen changes, so the last one is what is there now.
//! Frames come in memory (no DMA-BUF: no modifier is offered), and are turned into RGB only when one is asked for.
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gasho_senju_core::image::Frame;
use pipewire as pw;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::Pod;

/// A frame as the desktop sent it.
struct Raw {
    width: u32,
    height: u32,
    stride: usize,
    format: VideoFormat,
    data: Vec<u8>,
    /// When it came.
    came: Instant,
}

#[derive(Default)]
struct Frames {
    raw: HashMap<u32, Raw>,
    /// A stream that failed, and why.
    failed: HashMap<u32, String>,
}

/// The last frame of each stream.
pub struct Capture {
    frames: Arc<(Mutex<Frames>, Condvar)>,
}

/// Where red, green and blue are in a pixel of a format, and its bytes.
fn layout(f: VideoFormat) -> Option<(usize, usize, usize, usize)> {
    Some(match f {
        VideoFormat::BGRx | VideoFormat::BGRA => (2, 1, 0, 4),
        VideoFormat::RGBx | VideoFormat::RGBA => (0, 1, 2, 4),
        VideoFormat::xRGB | VideoFormat::ARGB => (1, 2, 3, 4),
        VideoFormat::xBGR | VideoFormat::ABGR => (3, 2, 1, 4),
        VideoFormat::RGB => (0, 1, 2, 3),
        VideoFormat::BGR => (2, 1, 0, 3),
        _ => return None,
    })
}

impl Raw {
    fn rgb(&self) -> Result<Frame, String> {
        let (r, g, b, bpp) =
            layout(self.format).ok_or_else(|| format!("the desktop sends frames as {:?}", self.format))?;
        let (w, h) = (self.width as usize, self.height as usize);
        if self.stride < w * bpp || self.data.len() < self.stride * (h.max(1) - 1) + w * bpp {
            return Err("the desktop sent a frame smaller than its size".into());
        }
        let mut out = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            let row = &self.data[y * self.stride..y * self.stride + w * bpp];
            for px in row.chunks_exact(bpp) {
                out.extend_from_slice(&[px[r], px[g], px[b]]);
            }
        }
        Ok(Frame::new(self.width, self.height, out))
    }
}

/// The formats asked for (raw video of any size, in memory).
fn format_param() -> Vec<u8> {
    use pw::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
    let obj = pw::spa::pod::object!(
        pw::spa::utils::SpaTypes::ObjectParamFormat,
        pw::spa::param::ParamType::EnumFormat,
        pw::spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        pw::spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        pw::spa::pod::property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA,
            VideoFormat::xRGB,
            VideoFormat::ARGB,
            VideoFormat::xBGR,
            VideoFormat::ABGR,
            VideoFormat::RGB,
            VideoFormat::BGR
        ),
        pw::spa::pod::property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle {
                width: 1920,
                height: 1080
            },
            spa::utils::Rectangle { width: 1, height: 1 },
            spa::utils::Rectangle {
                width: 16384,
                height: 16384
            }
        ),
        pw::spa::pod::property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 30, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 240, denom: 1 }
        ),
    );
    pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &pw::spa::pod::Value::Object(obj),
    )
    .expect("the format serializes")
    .0
    .into_inner()
}

impl Capture {
    /// Reads `nodes` from the PipeWire remote `fd`, on a thread of its own.
    pub fn start(fd: OwnedFd, nodes: Vec<u32>) -> Result<Capture, String> {
        let frames: Arc<(Mutex<Frames>, Condvar)> = Arc::default();
        let to = frames.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("wayland-pipewire".into())
            .spawn(move || {
                if let Err(e) = run(fd, &nodes, &to, &ready_tx) {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        ready_rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "PipeWire did not answer".to_string())??;
        Ok(Capture { frames })
    }

    /// The last frame of `node`, waiting up to `wait` for the first one.
    pub fn frame(&self, node: u32, wait: Duration) -> Result<Frame, String> {
        self.frame_after(node, None, wait)
    }

    /// The last frame of `node`, waiting up to `wait` for one. With `after`, a frame that came before it is taken
    /// only once `wait` has gone: the stream sends a frame when the screen changes, and one that shows what an input
    /// did may come a while after it (later with a desktop that renders in software).
    pub fn frame_after(&self, node: u32, after: Option<Instant>, wait: Duration) -> Result<Frame, String> {
        let (lock, cv) = &*self.frames;
        let end = Instant::now() + wait;
        let mut f = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let over = Instant::now() >= end;
            if let Some(raw) = f.raw.get(&node)
                && (over || after.is_none_or(|a| raw.came > a))
            {
                return raw.rgb();
            }
            if let Some(why) = f.failed.get(&node) {
                return Err(why.clone());
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("the desktop has sent no frame of this screen yet".into());
            }
            f = cv.wait_timeout(f, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// The size of the last frame of `node`, if one came.
    pub fn size(&self, node: u32) -> Option<(u32, u32)> {
        let f = self.frames.0.lock().unwrap_or_else(|e| e.into_inner());
        f.raw.get(&node).map(|r| (r.width, r.height))
    }
}

fn run(
    fd: OwnedFd,
    nodes: &[u32],
    frames: &Arc<(Mutex<Frames>, Condvar)>,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| format!("PipeWire: {e}"))?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| format!("PipeWire: {e}"))?;
    let core = context
        .connect_fd_rc(fd, None)
        .map_err(|e| format!("PipeWire's remote: {e}"))?;
    let mut keep = Vec::new();
    for &node in nodes {
        let stream = pw::stream::StreamRc::new(
            core.clone(),
            "gasho-senju",
            pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )
        .map_err(|e| format!("PipeWire's stream: {e}"))?;
        let to = frames.clone();
        let failed_to = frames.clone();
        let listener = stream
            .add_local_listener_with_user_data(VideoInfoRaw::default())
            .state_changed(move |_, _, _, new| {
                if let pw::stream::StreamState::Error(why) = new {
                    let (lock, cv) = &*failed_to;
                    lock.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .failed
                        .insert(node, format!("the screen's stream failed: {why}"));
                    cv.notify_all();
                }
            })
            .param_changed(|_, info, id, param| {
                if id == pw::spa::param::ParamType::Format.as_raw()
                    && let Some(param) = param
                {
                    let _ = info.parse(param);
                }
            })
            .process(move |stream, info| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let datas = buffer.datas_mut();
                let Some(d) = datas.first_mut() else { return };
                let (offset, size, stride) = {
                    let c = d.chunk();
                    (c.offset() as usize, c.size() as usize, c.stride())
                };
                if size == 0 {
                    // Only the pointer moved, or the frame is corrupt.
                    return;
                }
                let size_ = info.size();
                let (w, h) = (size_.width, size_.height);
                let Some((_, _, _, bpp)) = layout(info.format()) else {
                    return;
                };
                let stride = if stride > 0 { stride as usize } else { w as usize * bpp };
                let Some(bytes) = d.data() else { return };
                let end = (offset + size).min(bytes.len());
                if offset >= end {
                    return;
                }
                let raw = Raw {
                    width: w,
                    height: h,
                    stride,
                    format: info.format(),
                    data: bytes[offset..end].to_vec(),
                    came: Instant::now(),
                };
                let (lock, cv) = &*to;
                let mut f = lock.lock().unwrap_or_else(|e| e.into_inner());
                f.failed.remove(&node);
                f.raw.insert(node, raw);
                cv.notify_all();
            })
            .register()
            .map_err(|e| format!("PipeWire's stream: {e}"))?;
        let values = format_param();
        let mut params = [Pod::from_bytes(&values).ok_or("the format does not read")?];
        stream
            .connect(
                spa::utils::Direction::Input,
                Some(node),
                pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
                &mut params,
            )
            .map_err(|e| format!("PipeWire: cannot connect to the screen's stream {node}: {e}"))?;
        keep.push((stream, listener));
    }
    let _ = ready.send(Ok(()));
    mainloop.run();
    drop(keep);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_turn_into_rgb_whatever_their_layout() {
        // Two pixels a row, two rows, with a row longer than its pixels.
        let bgrx = Raw {
            width: 2,
            height: 2,
            stride: 12,
            format: VideoFormat::BGRx,
            data: vec![
                1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9, //
                7, 8, 9, 0, 10, 11, 12, 0,
            ],
            came: Instant::now(),
        };
        let f = bgrx.rgb().unwrap();
        assert_eq!(f.pixel(0, 0), [3, 2, 1]);
        assert_eq!(f.pixel(1, 1), [12, 11, 10]);
        let xrgb = Raw {
            width: 1,
            height: 1,
            stride: 4,
            format: VideoFormat::xRGB,
            data: vec![0, 10, 20, 30],
            came: Instant::now(),
        };
        assert_eq!(xrgb.rgb().unwrap().pixel(0, 0), [10, 20, 30]);
        let short = Raw {
            width: 4,
            height: 4,
            stride: 16,
            format: VideoFormat::RGBA,
            data: vec![0; 20],
            came: Instant::now(),
        };
        assert!(short.rgb().is_err());
    }
}
