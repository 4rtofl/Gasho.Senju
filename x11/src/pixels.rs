// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The pixels of GetImage's ZPixmap as RGB, by the root window's visual (its masks), the bits a pixel takes at its depth,
//! the padding of a row, and the server's byte order.
use std::collections::HashMap;

use x11rb::protocol::xproto::{ImageOrder, Screen, Setup, VisualClass};

#[derive(Clone, Debug)]
pub struct PixelFormat {
    masks: [u32; 3],
    /// Bits a pixel and the padding of a row, by depth.
    formats: Vec<(u8, u8, u8)>,
    msb_first: bool,
}

fn channel(v: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let bits = mask.count_ones();
    let c = (v & mask) >> shift;
    if bits >= 8 {
        (c >> (bits - 8)) as u8
    } else {
        (c * 255 / ((1 << bits) - 1)) as u8
    }
}

fn place(c: u8, mask: u32) -> u32 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let bits = mask.count_ones();
    let v = if bits >= 8 {
        u32::from(c) << (bits - 8)
    } else {
        u32::from(c) * ((1 << bits) - 1) / 255
    };
    (v << shift) & mask
}

impl PixelFormat {
    pub fn of(setup: &Setup, screen: &Screen) -> Result<PixelFormat, String> {
        let visual = screen
            .allowed_depths
            .iter()
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.visual_id == screen.root_visual)
            .ok_or("the root window's visual is not listed")?;
        if visual.class != VisualClass::TRUE_COLOR && visual.class != VisualClass::DIRECT_COLOR {
            return Err(format!(
                "the root window's visual is {:?}: only TrueColor can be captured",
                visual.class
            ));
        }
        Ok(PixelFormat {
            masks: [visual.red_mask, visual.green_mask, visual.blue_mask],
            formats: setup
                .pixmap_formats
                .iter()
                .map(|f| (f.depth, f.bits_per_pixel, f.scanline_pad))
                .collect(),
            msb_first: setup.image_byte_order == ImageOrder::MSB_FIRST,
        })
    }

    /// Appends the RGB of `width` × `height` pixels of `data` (at `depth`) to `out`.
    pub fn to_rgb(&self, data: &[u8], width: u16, height: u16, depth: u8, out: &mut Vec<u8>) -> Result<(), String> {
        let (_, bpp, pad) = *self
            .formats
            .iter()
            .find(|f| f.0 == depth)
            .ok_or_else(|| format!("no pixmap format for depth {depth}"))?;
        if !matches!(bpp, 16 | 24 | 32) {
            return Err(format!("{bpp} bits a pixel cannot be read"));
        }
        let bytes = usize::from(bpp / 8);
        let pad = usize::from(pad.max(8));
        let stride = (usize::from(width) * usize::from(bpp)).div_ceil(pad) * pad / 8;
        if data.len() < stride * usize::from(height) {
            return Err(format!(
                "the image has {} bytes, not {} ({width}x{height})",
                data.len(),
                stride * usize::from(height)
            ));
        }
        for row in data.chunks(stride).take(usize::from(height)) {
            for px in row[..usize::from(width) * bytes].chunks_exact(bytes) {
                let v = if self.msb_first {
                    px.iter().fold(0u32, |v, b| (v << 8) | u32::from(*b))
                } else {
                    px.iter().rev().fold(0u32, |v, b| (v << 8) | u32::from(*b))
                };
                out.extend(self.masks.iter().map(|m| channel(v, *m)));
            }
        }
        Ok(())
    }

    /// The pixel value of a colour.
    pub fn pixel(&self, rgb: [u8; 3]) -> u32 {
        rgb.iter()
            .zip(self.masks)
            .map(|(c, m)| place(*c, m))
            .fold(0, |a, b| a | b)
    }
}

/// The mark's colours: green while ready, blue while working, red while stopped, orange while waiting for the person,
/// gray while not connected.
pub fn colors(f: &PixelFormat) -> HashMap<&'static str, u32> {
    HashMap::from([
        ("ready", f.pixel([0x2e, 0x7d, 0x32])),
        ("working", f.pixel([0x15, 0x65, 0xc0])),
        ("stopped", f.pixel([0xc6, 0x28, 0x28])),
        ("needsHuman", f.pixel([0xef, 0x6c, 0x00])),
        ("offline", f.pixel([0x75, 0x75, 0x75])),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bgrx() -> PixelFormat {
        PixelFormat {
            masks: [0xff0000, 0x00ff00, 0x0000ff],
            formats: vec![(24, 32, 32), (16, 16, 32)],
            msb_first: false,
        }
    }

    #[test]
    fn pixels_of_32_bits_read_by_their_masks() {
        let f = bgrx();
        // Two pixels: (10, 20, 30) and (255, 0, 128), as BGRX.
        let data = [30, 20, 10, 0, 128, 0, 255, 0];
        let mut out = Vec::new();
        f.to_rgb(&data, 2, 1, 24, &mut out).unwrap();
        assert_eq!(out, vec![10, 20, 30, 255, 0, 128]);
        assert_eq!(f.pixel([10, 20, 30]), 0x0a141e);
    }

    #[test]
    fn rows_are_padded_and_16_bits_widen() {
        let f = PixelFormat {
            masks: [0xf800, 0x07e0, 0x001f],
            ..bgrx()
        };
        // One white pixel a row, a row padded to 32 bits.
        let data = [0xff, 0xff, 0, 0, 0x00, 0xf8, 0, 0];
        let mut out = Vec::new();
        f.to_rgb(&data, 1, 2, 16, &mut out).unwrap();
        assert_eq!(out, vec![255, 255, 255, 255, 0, 0]);
        assert!(f.to_rgb(&data[..3], 1, 2, 16, &mut out).is_err());
    }
}
