use open_streamdeck::layout::SIDE;
use std::io;

pub struct Preview(Vec<[u8; 3]>);

impl Preview {
    pub fn paint(mut pixel: impl FnMut(usize, usize) -> [u8; 3]) -> Self {
        let mut rgb = Vec::with_capacity(SIDE * SIDE);
        for y in 0..SIDE {
            for x in 0..SIDE {
                rgb.push(pixel(x, y));
            }
        }
        Self(rgb)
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
        let mut rgb = Vec::with_capacity(SIDE * SIDE);
        for y in 0..SIDE {
            let row = if height < 0 { y } else { SIDE - 1 - y };
            for x in 0..SIDE {
                let i = (row * SIDE + x) * 3;
                rgb.push([pixels[i + 2], pixels[i + 1], pixels[i]]);
            }
        }
        Ok(Self(rgb))
    }

    /// Full resolution RGB24 pixels, row-major from the top left.
    pub fn pixels(&self) -> &[[u8; 3]] {
        &self.0
    }

    pub fn sample(&self, x: usize, y: usize, side: usize) -> [u8; 3] {
        let mut sum = [0u32; 3];
        let mut count = 0;
        for row in y * SIDE / side..(y + 1) * SIDE / side {
            for col in x * SIDE / side..(x + 1) * SIDE / side {
                for (s, c) in sum.iter_mut().zip(self.0[row * SIDE + col]) {
                    *s += u32::from(c);
                }
                count += 1;
            }
        }
        sum.map(|v| (v / count) as u8)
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
            assert_eq!(icon.sample(0, 0, 72), [255, 20, 10]);
            assert_eq!(icon.sample(0, 0, 36), [63, 5, 2]);
            assert!(Preview::decode(&b[..54]).is_err());
        }
    }
}
