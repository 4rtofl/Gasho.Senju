// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Screenshots: what a desktop's part captures (a [`Frame`] of RGB pixels), made smaller or larger, cut, compared, and
//! written as PNG.

/// An image of RGB pixels, row by row from the top left.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// 3 bytes a pixel.
    pub rgb: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{})", self.width, self.height)
    }
}

/// A rectangle of pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// The size that `width` × `height` gets to fit in `max` × `max`, keeping its shape: the same when it fits already.
pub fn fit(width: u32, height: u32, max: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= max || long == 0 {
        return (width, height);
    }
    let scale = |v: u32| ((u64::from(v) * u64::from(max) + u64::from(long) / 2) / u64::from(long)).max(1) as u32;
    (scale(width), scale(height))
}

/// The size `width` × `height` gets when made as large as fits in `max` × `max` (never smaller than it is).
pub fn enlarge(width: u32, height: u32, max: u32) -> (u32, u32) {
    let long = width.max(height).max(1);
    if long >= max {
        return fit(width, height, max);
    }
    let scale = |v: u32| ((u64::from(v) * u64::from(max)) / u64::from(long)).max(1) as u32;
    (scale(width), scale(height))
}

impl Frame {
    pub fn new(width: u32, height: u32, rgb: Vec<u8>) -> Frame {
        assert_eq!(
            rgb.len(),
            width as usize * height as usize * 3,
            "a frame of {width}x{height}"
        );
        Frame { width, height, rgb }
    }

    /// A frame of one colour.
    pub fn filled(width: u32, height: u32, rgb: [u8; 3]) -> Frame {
        Frame::new(width, height, rgb.repeat(width as usize * height as usize))
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y as usize * self.width as usize + x as usize) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    pub fn set(&mut self, x: u32, y: u32, rgb: [u8; 3]) {
        let i = (y as usize * self.width as usize + x as usize) * 3;
        self.rgb[i..i + 3].copy_from_slice(&rgb);
    }

    /// Part of it. `r` must lie within it.
    pub fn crop(&self, r: Rect) -> Frame {
        assert!(
            r.x + r.width <= self.width && r.y + r.height <= self.height,
            "{r:?} in {self:?}"
        );
        let mut rgb = Vec::with_capacity(r.width as usize * r.height as usize * 3);
        for y in r.y..r.y + r.height {
            let start = (y as usize * self.width as usize + r.x as usize) * 3;
            rgb.extend_from_slice(&self.rgb[start..start + r.width as usize * 3]);
        }
        Frame::new(r.width, r.height, rgb)
    }

    /// Takes the pixels of `r` from `other`, of the same size.
    pub fn copy_part(&mut self, other: &Frame, r: Rect) {
        for y in r.y..r.y + r.height {
            let start = (y as usize * self.width as usize + r.x as usize) * 3;
            let row = start..start + r.width as usize * 3;
            self.rgb[row.clone()].copy_from_slice(&other.rgb[row]);
        }
    }

    /// Made `width` × `height`: smaller by the mean of the pixels each new one covers, larger by repeating pixels
    /// (so that text stays sharp when zoomed).
    pub fn resized(&self, width: u32, height: u32) -> Frame {
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let (sw, sh) = (self.width as u64, self.height as u64);
        let (dw, dh) = (width.max(1) as u64, height.max(1) as u64);
        let mut rgb = Vec::with_capacity((dw * dh * 3) as usize);
        for y in 0..dh {
            let (y0, y1) = (y * sh / dh, ((y + 1) * sh).div_ceil(dh).max(y * sh / dh + 1).min(sh));
            for x in 0..dw {
                let (x0, x1) = (x * sw / dw, ((x + 1) * sw).div_ceil(dw).max(x * sw / dw + 1).min(sw));
                let mut sum = [0u64; 3];
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let i = ((yy * sw + xx) * 3) as usize;
                        for (c, s) in sum.iter_mut().enumerate() {
                            *s += u64::from(self.rgb[i + c]);
                        }
                    }
                }
                let n = (y1 - y0) * (x1 - x0);
                rgb.extend(sum.iter().map(|s| ((s + n / 2) / n) as u8));
            }
        }
        Frame::new(width.max(1), height.max(1), rgb)
    }

    /// How many pixels of `r` differ from `other`'s (of the same size) by more than a little in some colour.
    pub fn changed_in(&self, other: &Frame, r: Rect) -> usize {
        if (self.width, self.height) != (other.width, other.height) {
            return (r.width * r.height) as usize;
        }
        let mut n = 0;
        for y in r.y..r.y + r.height {
            for x in r.x..r.x + r.width {
                let (a, b) = (self.pixel(x, y), other.pixel(x, y));
                if a.iter().zip(b).any(|(p, q)| p.abs_diff(q) > 24) {
                    n += 1;
                }
            }
        }
        n
    }

    /// How many of its pixels differ from `other`'s at all (any size counts as all of them).
    pub fn changed(&self, other: &Frame) -> usize {
        if (self.width, self.height) != (other.width, other.height) {
            return (self.width * self.height) as usize;
        }
        let (a, b) = (self.rgb.as_chunks::<3>().0, other.rgb.as_chunks::<3>().0);
        a.iter().zip(b).filter(|(p, q)| p != q).count()
    }

    /// As PNG.
    pub fn png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, self.width, self.height);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.set_compression(png::Compression::Fast);
            let mut w = e.write_header().expect("a PNG header in memory");
            w.write_image_data(&self.rgb).expect("a PNG in memory");
        }
        out
    }

    /// Read from PNG (RGB or RGBA, 8 bits): for tests and for whoever checks what gasho-senju sent.
    pub fn from_png(bytes: &[u8]) -> Result<Frame, String> {
        let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
        d.set_transformations(png::Transformations::EXPAND);
        let mut r = d.read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![0; r.output_buffer_size()];
        let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let rgb = match info.color_type {
            png::ColorType::Rgb => buf[..info.buffer_size()].to_vec(),
            png::ColorType::Rgba => buf[..info.buffer_size()]
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect(),
            other => return Err(format!("a PNG of {other:?}")),
        };
        Ok(Frame::new(info.width, info.height, rgb))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitting_keeps_the_shape_and_never_enlarges() {
        assert_eq!(fit(1440, 900, 1568), (1440, 900));
        assert_eq!(fit(3840, 2160, 1568), (1568, 882));
        assert_eq!(fit(2160, 3840, 1568), (882, 1568));
        assert_eq!(enlarge(200, 100, 1568), (1568, 784));
        assert_eq!(enlarge(4000, 1000, 1568), (1568, 392));
    }

    #[test]
    fn smaller_is_the_mean_and_larger_repeats() {
        let mut f = Frame::filled(4, 2, [0, 0, 0]);
        f.set(0, 0, [200, 100, 0]);
        f.set(1, 0, [200, 100, 0]);
        f.set(0, 1, [200, 100, 0]);
        f.set(1, 1, [200, 100, 0]);
        let half = f.resized(2, 1);
        assert_eq!(half.pixel(0, 0), [200, 100, 0]);
        assert_eq!(half.pixel(1, 0), [0, 0, 0]);
        let twice = half.resized(4, 2);
        assert_eq!(twice.pixel(1, 1), [200, 100, 0]);
        assert_eq!(twice.pixel(2, 0), [0, 0, 0]);
    }

    #[test]
    fn png_reads_back_as_it_was() {
        let mut f = Frame::filled(3, 2, [10, 20, 30]);
        f.set(2, 1, [255, 0, 128]);
        let back = Frame::from_png(&f.png()).unwrap();
        assert_eq!(back, f);
        assert_eq!(
            f.crop(Rect {
                x: 2,
                y: 1,
                width: 1,
                height: 1
            })
            .rgb,
            vec![255, 0, 128]
        );
    }

    #[test]
    fn changes_are_counted() {
        let a = Frame::filled(10, 10, [0, 0, 0]);
        let mut b = a.clone();
        b.set(5, 5, [255, 255, 255]);
        b.set(6, 5, [10, 0, 0]);
        assert_eq!(a.changed(&b), 2);
        let all = Rect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        };
        assert_eq!(a.changed_in(&b, all), 1);
    }
}
