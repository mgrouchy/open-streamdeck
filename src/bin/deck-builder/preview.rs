use open_streamdeck::layout::SIDE;
use std::io;

pub type Rgb = [u8; 3];

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0., 1.);
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

// A square RGB bitmap: panel icons are SIDE pixels, editor keycaps a multiple of it.
pub struct Preview {
    side: usize,
    rgb: Vec<Rgb>,
}

impl Preview {
    pub fn paint(side: usize, mut pixel: impl FnMut(usize, usize) -> Rgb) -> Self {
        let mut rgb = Vec::with_capacity(side * side);
        for y in 0..side {
            for x in 0..side {
                rgb.push(pixel(x, y));
            }
        }
        Self { side, rgb }
    }

    // sips emits uncompressed 24-bit BMP. A negative height means top-down rows.
    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let bad = || io::Error::other("unexpected preview bitmap");
        if bytes.len() < 54 || &bytes[..2] != b"BM" {
            return Err(bad());
        }
        let int = |at| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let offset = usize::try_from(int(10)).map_err(|_| bad())?;
        let height = int(22);
        if int(14) < 40
            || int(18) != SIDE as i32
            || height.unsigned_abs() != SIDE as u32
            || bytes[26..30] != [1, 0, 24, 0]
            || int(30) != 0
            || offset < 54
        {
            return Err(bad());
        }
        let pixels = bytes
            .get(offset..offset + SIDE * SIDE * 3)
            .ok_or_else(bad)?;
        Ok(Self::paint(SIDE, |x, y| {
            let row = if height < 0 { y } else { SIDE - 1 - y };
            let i = (row * SIDE + x) * 3;
            [pixels[i + 2], pixels[i + 1], pixels[i]]
        }))
    }

    pub fn side(&self) -> usize {
        self.side
    }

    /// Full resolution RGB24 pixels, row-major from the top left.
    pub fn pixels(&self) -> &[Rgb] {
        &self.rgb
    }

    // The average colour of cell (x, y) when the image is shown `cells` cells wide.
    pub fn sample(&self, x: usize, y: usize, cells: usize) -> Rgb {
        let span = |v: usize| {
            let start = v * self.side / cells;
            start..((v + 1) * self.side / cells).max(start + 1)
        };
        let mut sum = [0u32; 3];
        let mut count = 0;
        for row in span(y) {
            for col in span(x) {
                for (s, c) in sum.iter_mut().zip(self.rgb[row * self.side + col]) {
                    *s += u32::from(c);
                }
                count += 1;
            }
        }
        sum.map(|v| (v / count) as u8)
    }

    // Bilinear lookup at (x, y) in pixel units, where pixel i covers [i, i + 1).
    pub fn bilinear(&self, x: f32, y: f32) -> Rgb {
        let last = self.side - 1;
        let axis = |v: f32| {
            let v = (v - 0.5).clamp(0., last as f32);
            let lo = v as usize;
            (lo, (lo + 1).min(last), v - lo as f32)
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (axis(x), axis(y));
        let px = |x: usize, y: usize| self.rgb[y * self.side + x];
        let top = mix(px(x0, y0), px(x1, y0), fx);
        let bottom = mix(px(x0, y1), px(x1, y1), fx);
        mix(top, bottom, fy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pixels_are_rgb_and_upright_for_both_bitmap_orders() {
        for height in [72i32, -72] {
            let mut b = vec![0; 54 + 72 * 72 * 3];
            b[..2].copy_from_slice(b"BM");
            b[10] = 54;
            b[14] = 40;
            b[18] = 72;
            b[22..26].copy_from_slice(&height.to_le_bytes());
            b[26] = 1;
            b[28] = 24;
            let y = if height > 0 { 71 } else { 0 };
            b[54 + y * 216..57 + y * 216].copy_from_slice(&[10, 20, 255]);
            let icon = Preview::decode(&b).unwrap();
            assert_eq!(icon.side(), 72);
            assert_eq!(icon.sample(0, 0, 72), [255, 20, 10]);
            assert_eq!(icon.sample(0, 0, 36), [63, 5, 2]);
            assert!(Preview::decode(&b[..54]).is_err());
        }
    }

    #[test]
    fn sampling_covers_any_side_and_bilinear_blends_neighbours() {
        let checker = Preview::paint(216, |x, _| if x < 108 { [0; 3] } else { [200; 3] });
        assert_eq!(checker.sample(0, 0, 14), [0; 3]);
        assert_eq!(checker.sample(13, 13, 14), [200; 3]);
        // A cell straddling the edge averages both halves.
        assert_eq!(checker.sample(1, 0, 3), [100; 3]);
        let tiny = Preview::paint(2, |x, _| [x as u8 * 100; 3]);
        assert_eq!(tiny.sample(3, 3, 4), [100; 3]);
        assert_eq!(tiny.bilinear(0.5, 0.5), [0; 3]);
        assert_eq!(tiny.bilinear(1.0, 1.0), [50; 3]);
        assert_eq!(tiny.bilinear(9., -3.), [100; 3]);
    }
}
