use crate::layout::valid_jpeg;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

// Inputs and --out follow these options.
fn sips(format: &str, quality: Option<&str>) -> Command {
    let mut sips = Command::new("/usr/bin/sips");
    sips.args(["-Z", "72", "-r", "180", "-s", "format", format]);
    if let Some(quality) = quality {
        sips.args(["-s", "formatOptions", quality]);
    }
    // Fit within 72x72 keeping the aspect ratio (-Z), then letterbox to a square.
    // The pad color is also the matte for transparent pixels. sips ignores options
    // that follow --padColor, so it stays last.
    sips.args(["-p", "72", "72", "--padColor", "181818"]);
    sips
}

fn convert(input: &Path, output: &Path, format: &str, quality: Option<&str>) -> io::Result<()> {
    let result = sips(format, quality)
        .arg(input.canonicalize()?)
        .arg("--out")
        .arg(output)
        .output()?;
    if result.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr).trim().to_owned(),
        ))
    }
}

fn encode(input: &Path, output: &Path) -> io::Result<()> {
    for quality in [None, Some("60"), Some("30")] {
        convert(input, output, "jpeg", quality)?;
        let bytes = fs::read(output)?;
        if valid_jpeg(&bytes) {
            return Ok(());
        }
        if bytes.len() <= 65536 {
            break;
        }
    }
    Err(io::Error::other(
        "expected a 72x72 JPEG no larger than 64 KiB",
    ))
}

// Only call with fresh output paths. Both conversions rotate: panel art is upside down on disk.
pub fn panel_jpeg(input: &Path, output: &Path) -> io::Result<()> {
    let result = encode(input, output);
    if result.is_err() {
        let _ = fs::remove_file(output);
    }
    result
}

pub fn preview_bmp(panel: &Path, output: &Path) -> io::Result<()> {
    convert(panel, output, "bmp", None)
}

// One sips run for many panels, which costs little more than one. Each output is named
// after its input with a .bmp extension; a panel sips could not convert has none, and
// its failure does not fail the others. Errors only when sips cannot run.
pub fn preview_bmps(panels: &[PathBuf], out_dir: &Path) -> io::Result<()> {
    sips("bmp", None)
        .args(panels)
        .arg("--out")
        .arg(out_dir)
        .output()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_jpeg_letterboxes_composites_and_rotates_a_transparent_glyph() {
        let dir = crate::testing::TempDir::new("panel-jpeg");
        let source = dir.join("glyph.tga");
        let panel = dir.join("panel.jpg");
        let bitmap = dir.join("decoded.bmp");

        // 12×8 uncompressed top-down BGRA TGA, with an asymmetric white L.
        let mut glyph = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 12, 0, 8, 0, 32, 0x28];
        for y in 0..8 {
            for x in 0..12 {
                glyph.extend(if (x < 2 && y < 5) || (x < 5 && (3..5).contains(&y)) {
                    [255, 255, 255, 255]
                } else if x >= 8 && y >= 5 {
                    [0, 0, 255, 128] // half-transparent red
                } else {
                    [255, 255, 255, 0]
                });
            }
        }
        fs::write(&source, &glyph).unwrap();
        panel_jpeg(&source, &panel).unwrap();
        assert_eq!(fs::read(&source).unwrap(), glyph);
        // Decode without resizing or rotating: inspect what the panel actually receives.
        assert!(
            Command::new("/usr/bin/sips")
                .args(["-s", "format", "bmp"])
                .arg(&panel)
                .arg("--out")
                .arg(&bitmap)
                .output()
                .unwrap()
                .status
                .success()
        );
        let bmp = fs::read(bitmap).unwrap();
        let int = |at| i32::from_le_bytes(bmp[at..at + 4].try_into().unwrap());
        assert_eq!((int(18), int(22).abs()), (72, 72));
        assert_eq!(&bmp[28..30], &[24, 0]);
        // Sample in upright coordinates: the glyph scales 6x to 72x48 between 12-pixel bands.
        let bgr = |x: usize, y: usize| {
            let (x, y) = (71 - x, 71 - y);
            let row = if int(22) < 0 { y } else { 71 - y };
            let i = int(10) as usize + (row * 72 + x) * 3;
            [bmp[i], bmp[i + 1], bmp[i + 2]]
        };
        let dark = |p: [u8; 3]| p.iter().all(|&v| v < 40);
        assert!(bgr(6, 24).iter().all(|&v| v > 230), "expected white glyph");
        assert!(dark(bgr(36, 24)), "expected dark matte");
        // A stretched glyph would put white and red here.
        assert!(dark(bgr(6, 4)), "expected top letterbox band");
        assert!(dark(bgr(60, 66)), "expected bottom letterbox band");
        let [blue, green, red] = bgr(60, 51);
        assert!(
            blue < 40 && green < 40 && (100..210).contains(&red),
            "expected blended red"
        );
    }
}
