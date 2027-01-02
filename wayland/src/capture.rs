// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The ScreenCast's frames, by PipeWire (on the remote the portal opened): one stream for each screen, read on a
//! thread of its own. The desktop sends a frame whenever the screen changes, so the last one is what is there now, for
//! as long as the stream is there: the desktop ends it when the screen goes or changes, and its last frame goes with
//! it. That no frame comes says nothing: the screen may just be as it was.
//! Frames come in memory (no DMA-BUF: no modifier is offered), and are turned into RGB only when one is asked for.
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use gasho_senju_core::image::Frame;
use pipewire as pw;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::Pod;
use tokio::sync::mpsc::UnboundedSender;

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
    /// A stream that ended, and why: it has no frame any more.
    ended: HashMap<u32, String>,
}

/// The last frame of each stream, between PipeWire's thread and those who ask for them.
struct Shared {
    frames: Mutex<Frames>,
    changed: Condvar,
    /// Told when a stream ends.
    over: UnboundedSender<()>,
}

impl Shared {
    fn new(over: UnboundedSender<()>) -> Shared {
        Shared {
            frames: Mutex::default(),
            changed: Condvar::new(),
            over,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Frames> {
        self.frames.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keeps a frame of `node` that came. One of another size than the last ends the stream: the screen is not as
    /// large as the desktop said when the session started, and clicks would go elsewhere than the picture shows.
    fn put(&self, node: u32, raw: Raw) {
        let mut f = self.lock();
        // What comes after the end is not the screen's: PipeWire's session manager may link the stream to another.
        if f.ended.contains_key(&node) {
            return;
        }
        if let Some(last) = f.raw.get(&node)
            && (last.width, last.height) != (raw.width, raw.height)
        {
            drop(f);
            return self.end(node, "the screen's size changed");
        }
        f.raw.insert(node, raw);
        self.changed.notify_all();
    }

    fn end(&self, node: u32, why: &str) {
        let mut f = self.lock();
        if f.ended.contains_key(&node) {
            return;
        }
        f.raw.remove(&node);
        f.ended.insert(
            node,
            format!("この画面の映像が終わりました（{why}）。少し待って、今の画面を撮り直してください。"),
        );
        drop(f);
        gasho_senju_core::log_warn!("the stream {node} of a screen is over: {why}");
        self.changed.notify_all();
        let _ = self.over.send(());
    }
}

/// The last frame of each stream. PipeWire's thread ends when this is dropped.
pub struct Capture {
    shared: Arc<Shared>,
    quit: pw::channel::Sender<()>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.quit.send(());
    }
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
    /// Reads `nodes` from the PipeWire remote `fd`, on a thread of its own. `over` is told when one of them ends.
    pub fn start(fd: OwnedFd, nodes: Vec<u32>, over: UnboundedSender<()>) -> Result<Capture, String> {
        let shared = Arc::new(Shared::new(over));
        let (quit, asked) = pw::channel::channel();
        let capture = Capture {
            shared: shared.clone(),
            quit,
        };
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("wayland-pipewire".into())
            .spawn(move || {
                if let Err(e) = run(fd, &nodes, &shared, asked, &ready_tx) {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        ready_rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "PipeWire did not answer".to_string())??;
        Ok(capture)
    }

    /// The last frame of `node`, waiting up to `wait` for the first one.
    pub fn frame(&self, node: u32, wait: Duration) -> Result<Frame, String> {
        self.frame_after(node, None, wait)
    }

    /// The last frame of `node`, waiting up to `wait` for one. With `after` (an input), the frame once the screen
    /// has settled after it (`Settle`). None of a stream that ended.
    pub fn frame_after(&self, node: u32, after: Option<Instant>, wait: Duration) -> Result<Frame, String> {
        let cv = &self.shared.changed;
        let end = Instant::now() + wait;
        let mut f = self.shared.lock();
        loop {
            if let Some(why) = f.ended.get(&node) {
                return Err(why.clone());
            }
            let now = Instant::now();
            let raw = f.raw.get(&node);
            let wake = match after {
                Some(a) => SETTLE.decide(a, raw.map(|r| r.came), now).err(),
                None if raw.is_some() => None,
                None => Some(end),
            };
            match (wake, raw) {
                (None, Some(raw)) => return raw.rgb(),
                (Some(at), _) if at > now && now < end => {
                    f = cv
                        .wait_timeout(f, at.min(end) - now)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                (_, Some(raw)) => return raw.rgb(),
                (_, None) => {
                    if now >= end {
                        return Err("the desktop has sent no frame of this screen yet".into());
                    }
                    f = cv.wait_timeout(f, end - now).unwrap_or_else(|e| e.into_inner()).0;
                }
            }
        }
    }

    /// The size of the last frame of `node`, if one came.
    pub fn size(&self, node: u32) -> Option<(u32, u32)> {
        self.shared.lock().raw.get(&node).map(|r| (r.width, r.height))
    }
}

/// When the screen has settled after an input. The stream sends a frame when the screen changes, so one that came after
/// the input may show only its start: the pointer moved (kwin draws it in its frames on an output without a plane for
/// the pointer, as in the test's desktop, though it is asked not to), and the window's answer to the
/// click comes with the next frame, which a desktop that renders in software may send a few hundred milliseconds
/// later. Settled is when no frame has come for `quiet` since one came after the input; or `first` after the input,
/// if none came (the input changed nothing on the screen); and at most `most` after it (a screen that keeps changing).
#[derive(Clone, Copy, Debug)]
struct Settle {
    first: Duration,
    quiet: Duration,
    most: Duration,
}

const SETTLE: Settle = Settle {
    first: Duration::from_millis(500),
    quiet: Duration::from_millis(300),
    most: Duration::from_secs(2),
};

impl Settle {
    /// Settled (Ok), or when to look again: `last` is when the last frame came, if one did.
    fn decide(&self, input: Instant, last: Option<Instant>, now: Instant) -> Result<(), Instant> {
        let most = input + self.most;
        if now >= most {
            return Ok(());
        }
        let at = match last {
            Some(l) if l > input => l + self.quiet,
            _ => input + self.first,
        };
        if now >= at { Ok(()) } else { Err(at.min(most)) }
    }
}

fn run(
    fd: OwnedFd,
    nodes: &[u32],
    shared: &Arc<Shared>,
    quit: pw::channel::Receiver<()>,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| format!("PipeWire: {e}"))?;
    let quits = mainloop.clone();
    let _quit = quit.attach(mainloop.loop_(), move |()| quits.quit());
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| format!("PipeWire: {e}"))?;
    let core = context
        .connect_fd_rc(fd, None)
        .map_err(|e| format!("PipeWire's remote: {e}"))?;
    let (to, all) = (shared.clone(), nodes.to_vec());
    let _errors = core
        .add_listener_local()
        .error(move |id, _seq, res, message| {
            // The remote itself went, and every stream with it.
            if id == pw::core::PW_ID_CORE && res == -rustix::io::Errno::PIPE.raw_os_error() {
                for &node in &all {
                    to.end(node, &format!("PipeWire went: {message}"));
                }
            }
        })
        .register();
    // To a stream, its node's going looks the same as a screen that does not change. The registry tells it.
    let registry = core
        .get_registry_rc()
        .map_err(|e| format!("PipeWire's registry: {e}"))?;
    let (to, all) = (shared.clone(), nodes.to_vec());
    let _removed = registry
        .add_listener_local()
        .global_remove(move |id| {
            if all.contains(&id) {
                to.end(id, "the desktop ended it");
            }
        })
        .register();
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
        let to = shared.clone();
        let failed_to = shared.clone();
        let listener = stream
            .add_local_listener_with_user_data(VideoInfoRaw::default())
            .state_changed(move |_, _, _, new| {
                if let pw::stream::StreamState::Error(why) = new {
                    failed_to.end(node, &format!("it failed: {why}"));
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
                to.put(node, raw);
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
        // Dropped in this order: a listener is part of its stream.
        keep.push((listener, stream));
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
    fn after_an_input_the_screen_settles_when_no_frame_has_come_for_a_while() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        // The pointer's frame came 50 ms after the click: the window's may come yet.
        assert_eq!(SETTLE.decide(t, Some(ms(50)), ms(150)), Err(ms(350)));
        // The window's came at 300 ms: settled 300 ms after it.
        assert_eq!(SETTLE.decide(t, Some(ms(300)), ms(400)), Err(ms(600)));
        assert_eq!(SETTLE.decide(t, Some(ms(300)), ms(600)), Ok(()));
        // No frame since the input: what was there, after a while.
        assert_eq!(
            SETTLE.decide(t, Some(ms(0) - Duration::from_millis(10)), ms(100)),
            Err(ms(500))
        );
        assert_eq!(SETTLE.decide(t, None, ms(500)), Ok(()));
        // A screen that keeps changing: at most 2 s.
        assert_eq!(SETTLE.decide(t, Some(ms(1900)), ms(1950)), Err(ms(2000)));
        assert_eq!(SETTLE.decide(t, Some(ms(1990)), ms(2000)), Ok(()));
    }

    fn one_color(width: u32, height: u32) -> Raw {
        Raw {
            width,
            height,
            stride: width as usize * 4,
            format: VideoFormat::BGRx,
            data: vec![7; (width * height * 4) as usize],
            came: Instant::now(),
        }
    }

    #[test]
    fn a_stream_that_ended_or_changed_its_size_gives_no_picture() {
        let (over, mut said) = tokio::sync::mpsc::unbounded_channel();
        let (quit, _asked) = pw::channel::channel();
        let shared = Arc::new(Shared::new(over));
        let c = Capture {
            shared: shared.clone(),
            quit,
        };
        for node in [5, 6, 7] {
            shared.put(node, one_color(4, 2));
        }
        // A screen that does not change sends no frame: its last one is what is there.
        assert_eq!(c.frame(5, Duration::ZERO).unwrap().width, 4);
        assert!(said.try_recv().is_err());

        shared.end(5, "the desktop ended it");
        let Err(why) = c.frame(5, Duration::from_secs(9)) else {
            panic!("the last picture of a stream that ended");
        };
        assert!(why.contains("the desktop ended it"), "{why}");
        assert!(said.try_recv().is_ok());
        // Nor does a frame that comes after (the stream may be linked to something else).
        shared.put(5, one_color(4, 2));
        assert!(c.frame(5, Duration::ZERO).is_err());
        assert!(c.frame_after(5, Some(Instant::now()), Duration::from_secs(9)).is_err());

        // Of another size, the screen is not the one the desktop told of.
        shared.put(6, one_color(2, 4));
        assert!(c.frame(6, Duration::ZERO).is_err());
        assert!(said.try_recv().is_ok());
        // The other screens go on.
        assert!(c.frame(7, Duration::ZERO).is_ok());

        // Who waits for a frame hears of the end at once.
        let waits = std::thread::spawn(move || {
            let start = Instant::now();
            (c.frame(8, Duration::from_secs(60)).is_err(), start.elapsed())
        });
        std::thread::sleep(Duration::from_millis(50));
        shared.end(8, "the desktop ended it");
        let (failed, waited) = waits.join().unwrap();
        assert!(failed && waited < Duration::from_secs(30), "{waited:?}");
    }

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
