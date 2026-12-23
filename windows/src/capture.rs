// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Captures with DXGI Desktop Duplication: one duplication of each output (a monitor of an adapter), kept while it
//! works, and the desktop's last image of it copied to a texture the CPU reads. A new frame is taken when there is one;
//! when the desktop has not changed, the last image is it.
//!
//! The duplication is lost when the desktop switches (the lock screen, the secure desktop of UAC, a full-screen app
//! changing the mode): it is made again, and cannot be while the secure desktop is the input desktop (E_ACCESSDENIED),
//! which is waiting for the person. The device is lost when the graphics driver is updated or reset, and stays lost:
//! after any other failure, the next capture makes the devices and the outputs again.
use std::collections::HashMap;
use std::thread::sleep;
use std::time::{Duration, Instant};

use gasho_senju_core::image::Frame;
use gasho_senju_core::platform::{Display, Failure, Result};
use windows::Win32::Foundation::{E_ACCESSDENIED, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_ROTATE90,
    DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_NOT_CURRENTLY_AVAILABLE, DXGI_ERROR_SESSION_DISCONNECTED,
    DXGI_ERROR_UNSUPPORTED, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1, IDXGIFactory1,
    IDXGIOutput1, IDXGIOutput5, IDXGIOutputDuplication, IDXGIResource,
};
use windows::core::Interface;

use crate::displays::{id_of, wide};

/// The duplication of one output.
pub(crate) struct Output {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output: IDXGIOutput1,
    dup: Option<IDXGIOutputDuplication>,
    rotation: DXGI_MODE_ROTATION,
    /// The desktop's last image, as the duplication gives it (not yet turned as the screen is).
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

/// Why a capture failed, and what the next one makes again.
pub(crate) enum Missed {
    /// The duplication only: no image came in time, or the desktop switched twice (DXGI_ERROR_ACCESS_LOST).
    Duplication(Failure),
    /// The device and the outputs too: any other failure may come of a lost device (the graphics driver updated or
    /// reset), which stays lost.
    Device(Failure),
}

/// The outputs that are captured: the screens' ([`Output`]), or a test's.
pub(crate) trait Shoot: Sized {
    /// Every output, by its screen's id.
    fn all() -> Result<HashMap<String, Self>>;
    /// The screen's image now, `width` × `height` (its size).
    fn shoot(&mut self, width: u32, height: u32) -> std::result::Result<Frame, Missed>;
}

/// The outputs, by their screens' ids. A D3D11 device may be used from any thread, and its immediate context and the
/// duplications from one at a time: the Windows part keeps this in a Mutex.
pub(crate) struct Capture<O = Output> {
    outputs: HashMap<String, O>,
}

impl<O> Default for Capture<O> {
    fn default() -> Capture<O> {
        Capture {
            outputs: HashMap::new(),
        }
    }
}

// The COM objects are used under the Windows part's Mutex only (see Capture).
unsafe impl Send for Capture<Output> {}

fn failed(what: &str, e: windows::core::Error) -> Failure {
    Failure::Failed(format!("画面を撮れませんでした（{what}: {e}）。"))
}

const SECURE_DESKTOP: &str =
    "ロック画面か、UAC の確認などの安全な画面が出ていて、画面を撮れません。人が済ませてください。";

impl Output {
    /// Starts duplicating the output: BGRA, which is what the screenshots are made of (an HDR screen too).
    fn duplicate(&mut self) -> Result<()> {
        let made = match self.output.cast::<IDXGIOutput5>() {
            Ok(o5) => unsafe {
                let formats: [DXGI_FORMAT; 1] = [DXGI_FORMAT_B8G8R8A8_UNORM];
                o5.DuplicateOutput1(&self.device, 0, &formats)
            },
            Err(_) => unsafe { self.output.DuplicateOutput(&self.device) },
        };
        let dup = made.map_err(|e| match e.code() {
            c if c == E_ACCESSDENIED => Failure::NeedsHuman(SECURE_DESKTOP.into()),
            c if c == DXGI_ERROR_SESSION_DISCONNECTED => Failure::NeedsHuman(
                "このセッションは画面につながっていません（リモート デスクトップが切れたなど）。人がつなぎ直してください。"
                    .into(),
            ),
            c if c == DXGI_ERROR_UNSUPPORTED => Failure::Failed(format!(
                "この画面では DXGI Desktop Duplication が使えません（DXGI_ERROR_UNSUPPORTED: {e}）。"
            )),
            c if c == DXGI_ERROR_NOT_CURRENTLY_AVAILABLE => Failure::Failed(format!(
                "ほかのアプリが画面の複製を使い切っていて、撮れません（DXGI_ERROR_NOT_CURRENTLY_AVAILABLE: {e}）。"
            )),
            _ => failed("DuplicateOutput", e),
        })?;
        self.rotation = unsafe { dup.GetDesc() }.Rotation;
        self.dup = Some(dup);
        Ok(())
    }

    /// Takes the desktop's new image, if there is one, into `staging`. `wait`: how long to wait for one.
    fn take(&mut self, wait: Duration) -> Result<bool> {
        let dup = self.dup.as_ref().expect("duplicated");
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        match unsafe { dup.AcquireNextFrame(wait.as_millis() as u32, &mut info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
            Err(e) => return Err(lost(e)),
        }
        let copied = (|| {
            // Only the pointer moved: the image is the one before.
            if info.LastPresentTime == 0 && self.staging.is_some() {
                return Ok(false);
            }
            let texture: ID3D11Texture2D = resource
                .as_ref()
                .ok_or_else(|| Failure::Failed("画面の複製が画像を返しませんでした。".into()))?
                .cast()
                .map_err(|e| failed("ID3D11Texture2D", e))?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                return Err(Failure::Failed(format!(
                    "画面の画像の形（DXGI_FORMAT {}）を読めません。",
                    desc.Format.0
                )));
            }
            let fresh = match &self.staging {
                Some((t, w, h)) if (*w, *h) == (desc.Width, desc.Height) => t.clone(),
                _ => {
                    let d = D3D11_TEXTURE2D_DESC {
                        Width: desc.Width,
                        Height: desc.Height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: desc.Format,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                    };
                    let mut t = None;
                    unsafe { self.device.CreateTexture2D(&d, None, Some(&mut t)) }
                        .map_err(|e| failed("CreateTexture2D", e))?;
                    let t = t.ok_or_else(|| Failure::Failed("画像の置き場を作れませんでした。".into()))?;
                    self.staging = Some((t.clone(), desc.Width, desc.Height));
                    t
                }
            };
            unsafe { self.context.CopyResource(&fresh, &texture) };
            Ok(true)
        })();
        let _ = unsafe { dup.ReleaseFrame() };
        copied
    }

    /// The last image, as the screen shows it: turned back when the screen is rotated.
    fn read(&self, width: u32, height: u32) -> Result<Frame> {
        let (t, tw, th) = self.staging.as_ref().expect("an image");
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { self.context.Map(t, 0, D3D11_MAP_READ, 0, Some(&mut m)) }.map_err(|e| failed("Map", e))?;
        let (tw, th) = (*tw as usize, *th as usize);
        let pitch = m.RowPitch as usize;
        let bytes = unsafe { std::slice::from_raw_parts(m.pData as *const u8, pitch * th) };
        let turned = matches!(
            self.rotation,
            DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270
        );
        let (w, h) = if turned { (th, tw) } else { (tw, th) };
        let out = if (w as u32, h as u32) != (width, height) {
            Err(Failure::Failed(format!(
                "画面の大きさが変わる途中でした（{w}×{h} と {width}×{height}）。もう一度撮ってください。"
            )))
        } else {
            let mut rgb = Vec::with_capacity(w * h * 3);
            for y in 0..h {
                for x in 0..w {
                    // Where the screen's pixel (x, y) is in the duplication's image.
                    let (u, v) = match self.rotation {
                        DXGI_MODE_ROTATION_ROTATE90 => (y, th - 1 - x),
                        DXGI_MODE_ROTATION_ROTATE180 => (tw - 1 - x, th - 1 - y),
                        DXGI_MODE_ROTATION_ROTATE270 => (tw - 1 - y, x),
                        _ => (x, y),
                    };
                    let i = v * pitch + u * 4;
                    rgb.extend_from_slice(&[bytes[i + 2], bytes[i + 1], bytes[i]]);
                }
            }
            Ok(Frame::new(w as u32, h as u32, rgb))
        };
        unsafe { self.context.Unmap(t, 0) };
        out
    }
}

fn lost(e: windows::core::Error) -> Failure {
    if e.code() == DXGI_ERROR_ACCESS_LOST {
        Failure::Failed("ACCESS_LOST".into())
    } else if e.code() == E_ACCESSDENIED {
        Failure::NeedsHuman(SECURE_DESKTOP.into())
    } else {
        failed("AcquireNextFrame", e)
    }
}

/// Every output of every adapter, by its screen's id, with a D3D11 device on its adapter.
fn outputs() -> Result<HashMap<String, Output>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(|e| failed("CreateDXGIFactory1", e))?;
    let mut out = HashMap::new();
    let mut a = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(a) } {
        a += 1;
        let adapter: IDXGIAdapter1 = adapter;
        let mut device_of_adapter: Option<(ID3D11Device, ID3D11DeviceContext)> = None;
        let mut o = 0;
        while let Ok(output) = unsafe { adapter.EnumOutputs(o) } {
            o += 1;
            let Ok(desc) = (unsafe { output.GetDesc() }) else {
                continue;
            };
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            let Ok(output1) = output.cast::<IDXGIOutput1>() else {
                continue;
            };
            if device_of_adapter.is_none() {
                let (mut device, mut context) = (None, None);
                unsafe {
                    D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                }
                .map_err(|e| failed("D3D11CreateDevice", e))?;
                if let (Some(d), Some(c)) = (device, context) {
                    device_of_adapter = Some((d, c));
                }
            }
            let Some((device, context)) = device_of_adapter.clone() else {
                continue;
            };
            out.insert(
                id_of(&wide(&desc.DeviceName)),
                Output {
                    device,
                    context,
                    output: output1,
                    dup: None,
                    rotation: DXGI_MODE_ROTATION::default(),
                    staging: None,
                },
            );
        }
    }
    Ok(out)
}

impl Shoot for Output {
    fn all() -> Result<HashMap<String, Output>> {
        outputs()
    }

    fn shoot(&mut self, width: u32, height: u32) -> std::result::Result<Frame, Missed> {
        // Lost once (the desktop switched): duplicated again.
        for attempt in 0..2 {
            if self.dup.is_none() {
                self.staging = None;
                self.duplicate().map_err(Missed::Device)?;
            }
            // Whether an image came.
            let r = if self.staging.is_none() {
                // The first image: it comes at once, unless the screen has nothing to show yet.
                let end = Instant::now() + Duration::from_secs(2);
                loop {
                    match self.take(Duration::from_millis(100)) {
                        Ok(_) if self.staging.is_some() => break Ok(true),
                        Ok(_) if Instant::now() < end => sleep(Duration::from_millis(10)),
                        Ok(_) => break Ok(false),
                        Err(e) => break Err(e),
                    }
                }
            } else {
                self.take(Duration::ZERO).map(|_| true)
            };
            match r {
                Ok(true) => return self.read(width, height).map_err(Missed::Device),
                Ok(false) => {
                    self.dup = None;
                    return Err(Missed::Duplication(Failure::Failed(
                        "画面の複製から、2 秒待っても画像が来ませんでした。".into(),
                    )));
                }
                Err(Failure::Failed(why)) if why == "ACCESS_LOST" && attempt == 0 => self.dup = None,
                Err(Failure::Failed(why)) if why == "ACCESS_LOST" => {
                    self.dup = None;
                    return Err(Missed::Duplication(Failure::Failed(
                        "画面の複製が続けて切れました（DXGI_ERROR_ACCESS_LOST）。もう一度撮ってください。".into(),
                    )));
                }
                Err(e) => {
                    self.dup = None;
                    return Err(Missed::Device(e));
                }
            }
        }
        unreachable!("the loop returns")
    }
}

impl<O: Shoot> Capture<O> {
    pub fn capture(&mut self, d: &Display) -> Result<Frame> {
        if !self.outputs.contains_key(&d.id) {
            self.outputs = O::all()?;
        }
        let Some(o) = self.outputs.get_mut(&d.id) else {
            return Err(Failure::Failed(format!(
                "画面 {} を DXGI の出力に見つけられませんでした。",
                d.id
            )));
        };
        match o.shoot(d.width, d.height) {
            Ok(f) => Ok(f),
            Err(Missed::Duplication(f)) => Err(f),
            Err(Missed::Device(f)) => {
                self.outputs.clear();
                Err(f)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use super::*;

    thread_local! {
        /// How the test's outputs shoot, in turn.
        static SHOTS: RefCell<VecDeque<std::result::Result<(), Missed>>> = const { RefCell::new(VecDeque::new()) };
        /// How many times the test's outputs were made.
        static MADE: Cell<usize> = const { Cell::new(0) };
    }

    /// An output of the test's, without a device: it shoots as `SHOTS` tells it.
    struct TestOutput;

    impl Shoot for TestOutput {
        fn all() -> Result<HashMap<String, TestOutput>> {
            MADE.set(MADE.get() + 1);
            Ok(HashMap::from([("1".to_string(), TestOutput)]))
        }

        fn shoot(&mut self, width: u32, height: u32) -> std::result::Result<Frame, Missed> {
            SHOTS.with_borrow_mut(|s| s.pop_front().expect("told how to shoot"))?;
            Ok(Frame::new(width, height, vec![0; (width * height * 3) as usize]))
        }
    }

    fn screen() -> Display {
        Display {
            id: "1".into(),
            name: None,
            primary: true,
            x: 0,
            y: 0,
            width: 2,
            height: 2,
            scale: None,
        }
    }

    #[test]
    fn a_capture_after_a_failed_one_makes_the_device_and_the_outputs_again() {
        let mut c = Capture::<TestOutput>::default();
        SHOTS.with_borrow_mut(|s| s.push_back(Ok(())));
        c.capture(&screen()).unwrap();
        assert_eq!(MADE.get(), 1);
        // The graphics driver was updated: the device is lost, and what it does fails.
        let removed = Failure::Failed("画面を撮れませんでした（Map: DXGI_ERROR_DEVICE_REMOVED）。".into());
        SHOTS.with_borrow_mut(|s| s.extend([Err(Missed::Device(removed.clone())), Ok(())]));
        assert_eq!(c.capture(&screen()).err(), Some(removed));
        c.capture(&screen()).unwrap();
        assert_eq!(MADE.get(), 2, "the device and the outputs are made again");

        // The lock screen or UAC's (the secure desktop): it waits for the person, as before.
        let secure = Failure::NeedsHuman(SECURE_DESKTOP.into());
        SHOTS.with_borrow_mut(|s| s.extend([Err(Missed::Device(secure.clone())), Ok(())]));
        assert_eq!(c.capture(&screen()).err(), Some(secure));
        c.capture(&screen()).unwrap();
        assert_eq!(MADE.get(), 3);

        // No image in time: the duplication is made again, on the same device.
        let late = Failure::Failed("画面の複製から、2 秒待っても画像が来ませんでした。".into());
        SHOTS.with_borrow_mut(|s| s.extend([Err(Missed::Duplication(late.clone())), Ok(())]));
        assert_eq!(c.capture(&screen()).err(), Some(late));
        c.capture(&screen()).unwrap();
        assert_eq!(MADE.get(), 3);
    }
}
