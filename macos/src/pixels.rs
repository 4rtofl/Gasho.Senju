// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The pixels of a CGImage (32 bits a pixel, 8 a component) as RGB. ScreenCaptureKit gives BGRA (32-bit little
//! endian, alpha first); the others are read too.

/// Where a CGImage keeps its components: CGImageAlphaInfo and CGImageByteOrderInfo of its bitmap info.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub alpha_info: u32,
    /// kCGImageByteOrder*: 0 default (big), 0x1000 16 little, 0x2000 32 little, 0x3000 16 big, 0x4000 32 big.
    pub byte_order: u32,
}

const ALPHA_PREMULTIPLIED_FIRST: u32 = 2;
const ALPHA_FIRST: u32 = 4;
const ALPHA_NONE_SKIP_FIRST: u32 = 6;
const ORDER_32_LITTLE: u32 = 0x2000;

impl Layout {
    /// The bytes of red, green and blue in a pixel of 4.
    pub fn rgb_at(&self) -> [usize; 3] {
        let alpha_first = matches!(
            self.alpha_info,
            ALPHA_PREMULTIPLIED_FIRST | ALPHA_FIRST | ALPHA_NONE_SKIP_FIRST
        );
        // As a 32-bit word, from its high byte: ARGB or RGBA.
        let word = if alpha_first { [1, 2, 3] } else { [0, 1, 2] };
        if self.byte_order == ORDER_32_LITTLE {
            word.map(|i| 3 - i)
        } else {
            word
        }
    }
}

/// `height` rows of `bytes_per_row` bytes, as RGB (3 bytes a pixel).
pub fn to_rgb(
    data: &[u8],
    width: usize,
    height: usize,
    bytes_per_row: usize,
    layout: Layout,
) -> Result<Vec<u8>, String> {
    if bytes_per_row < width * 4 || data.len() < bytes_per_row * height.saturating_sub(1) + width * 4 {
        return Err(format!(
            "the image's data is {} bytes, short for {width}x{height} at {bytes_per_row} bytes a row",
            data.len()
        ));
    }
    let [r, g, b] = layout.rgb_at();
    let mut out = Vec::with_capacity(width * height * 3);
    for row in data.chunks(bytes_per_row).take(height) {
        for p in row[..width * 4].as_chunks::<4>().0 {
            out.extend_from_slice(&[p[r], p[g], p[b]]);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_from_screencapturekit_is_read_as_rgb() {
        let bgra = Layout {
            alpha_info: ALPHA_PREMULTIPLIED_FIRST,
            byte_order: ORDER_32_LITTLE,
        };
        // 2x2, with 4 bytes of padding a row.
        let data = [
            0x00, 0x00, 0xdc, 0xff, 0x00, 0xa0, 0x00, 0xff, 9, 9, 9, 9, //
            0xff, 0xff, 0xff, 0xff, 0x30, 0x20, 0x10, 0xff, 9, 9, 9, 9,
        ];
        assert_eq!(
            to_rgb(&data, 2, 2, 12, bgra).unwrap(),
            vec![0xdc, 0, 0, 0, 0xa0, 0, 0xff, 0xff, 0xff, 0x10, 0x20, 0x30]
        );
    }

    #[test]
    fn the_other_orders_are_read_too() {
        let rgba = Layout {
            alpha_info: 1,
            byte_order: 0,
        };
        assert_eq!(to_rgb(&[1, 2, 3, 255], 1, 1, 4, rgba).unwrap(), vec![1, 2, 3]);
        let argb = Layout {
            alpha_info: ALPHA_NONE_SKIP_FIRST,
            byte_order: 0x4000,
        };
        assert_eq!(to_rgb(&[255, 1, 2, 3], 1, 1, 4, argb).unwrap(), vec![1, 2, 3]);
        let abgr = Layout {
            alpha_info: 1,
            byte_order: ORDER_32_LITTLE,
        };
        assert_eq!(to_rgb(&[255, 3, 2, 1], 1, 1, 4, abgr).unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn short_data_is_an_error() {
        let bgra = Layout {
            alpha_info: ALPHA_FIRST,
            byte_order: ORDER_32_LITTLE,
        };
        assert!(to_rgb(&[0; 7], 2, 1, 8, bgra).is_err());
    }
}
