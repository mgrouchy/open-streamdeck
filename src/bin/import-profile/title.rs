use super::Manifest;
use std::{fmt::Write as _, fs, io, path::Path};

// A key's Elgato title, ready to draw as SVG text over its 72x72 face.
#[derive(Debug, PartialEq)]
pub(super) struct Title {
    lines: Vec<String>,
    // "top", "middle" or "bottom".
    align: String,
    size: u32,
    color: String,
    outline: u32,
    family: String,
    bold: bool,
    italic: bool,
}

impl Title {
    // None when the state has no title or hides it. Every value is checked before it
    // reaches SVG markup; anything unexpected falls back to Elgato's default.
    pub(super) fn read(page: &Manifest, key: &str, state: usize) -> Option<Self> {
        let field = |name, kind| page.field(&format!("{key}.States.{state}.{name}"), kind);
        let text = field("Title", "string")?;
        if field("ShowTitle", "bool").as_deref() == Some("false") {
            return None;
        }
        let lines: Vec<_> = text
            .lines()
            .map(|l| l.chars().filter(|c| !c.is_control()).collect::<String>())
            .collect();
        if lines.iter().all(|l| l.trim().is_empty()) {
            return None;
        }
        let number = |name, default, max| {
            field(name, "integer")
                .and_then(|n| n.parse().ok())
                .filter(|n| *n <= max)
                .unwrap_or(default)
        };
        let style = field("FontStyle", "string").unwrap_or_default();
        Some(Self {
            lines,
            align: field("TitleAlignment", "string")
                .filter(|a| matches!(a.as_str(), "top" | "middle" | "bottom"))
                .unwrap_or_else(|| "bottom".into()),
            size: number("FontSize", 12, 40).max(6),
            color: field("TitleColor", "string")
                .filter(|c| hex_color(c))
                .unwrap_or_else(|| "#ffffff".into()),
            outline: number("OutlineThickness", 2, 6),
            family: field("FontFamily", "string")
                .filter(|f| {
                    !f.is_empty()
                        && f.len() <= 64
                        && f.chars()
                            .all(|c| c.is_ascii_alphanumeric() || " -".contains(c))
                })
                .unwrap_or_else(|| "Helvetica".into()),
            bold: style.contains("Bold"),
            italic: style.contains("Italic"),
        })
    }

    // SVG text elements: an outline pass, then the fill. CoreSVG ignores paint-order
    // and positioned tspans, so each line is its own element in each pass.
    fn svg(&self) -> String {
        // Positions in tenths of a pixel, so no float formatting is linked in.
        let size = self.size;
        let step = size * 12;
        let extra = (self.lines.len() as u32 - 1) * step;
        let first = match self.align.as_str() {
            "top" => 30 + size * 85 / 10,
            "middle" => (360 + size * 35 / 10).saturating_sub(extra / 2),
            _ => (690 - size * 2).saturating_sub(extra),
        };
        let px = |tenths: u32| format!("{}.{}", tenths / 10, tenths % 10);
        let mut out = format!(
            r#"<g font-family="{}" font-size="{}" font-weight="{}" font-style="{}" text-anchor="middle">"#,
            self.family,
            self.size,
            if self.bold { "bold" } else { "normal" },
            if self.italic { "italic" } else { "normal" },
        );
        let mut pass = |paint: &str| {
            for (i, line) in self.lines.iter().enumerate() {
                let y = px(first + i as u32 * step);
                write!(
                    out,
                    r#"<text x="36" y="{y}" {paint}>{}</text>"#,
                    escape(line)
                )
                .unwrap();
            }
        };
        if self.outline > 0 {
            let width = px(self.outline * 15);
            pass(&format!(
                r##"fill="none" stroke="#000000" stroke-width="{width}" stroke-linejoin="round""##
            ));
        }
        pass(&format!(r#"fill="{}""#, self.color));
        out.push_str("</g>");
        out
    }

    // Draw the title over the key's panel JPEG, or over black when it has none.
    pub(super) fn draw(&self, scratch: &Path, jpg: &Path) -> io::Result<()> {
        let base = match fs::read(jpg) {
            // Panel art is stored upside down; turn it upright to draw on.
            Ok(bytes) => format!(
                r#"<image width="72" height="72" transform="rotate(180 36 36)" href="data:image/jpeg;base64,{}"/>"#,
                base64(&bytes)
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                r##"<rect width="72" height="72" fill="#000000"/>"##.into()
            }
            Err(e) => return Err(e),
        };
        let svg = scratch.join("title.svg");
        fs::write(
            &svg,
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="72" height="72">{base}{}</svg>"#,
                self.svg()
            ),
        )?;
        let out = scratch.join("title.jpg");
        let _ = fs::remove_file(&out);
        open_streamdeck::artwork::panel_jpeg(&svg, &out)?;
        fs::rename(out, jpg)
    }
}

fn hex_color(c: &str) -> bool {
    c.strip_prefix('#')
        .is_some_and(|hex| matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_streamdeck::{layout::valid_jpeg, testing::TempDir};

    fn manifest(dir: &Path, state: &str) -> Manifest {
        let file = dir.join("manifest.json");
        fs::write(&file, format!(r#"{{"k":{{"States":[{state}]}}}}"#)).unwrap();
        Manifest::at(file)
    }

    #[test]
    fn base64_matches_the_standard_alphabet_and_padding() {
        for (input, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("\u{ff}", "w78="),
        ] {
            assert_eq!(base64(input.as_bytes()), encoded);
        }
    }

    #[test]
    fn titles_are_read_safely_and_hidden_titles_are_skipped() {
        let dir = TempDir::new("title-read");
        let read = |state: &str| Title::read(&manifest(&dir, state), "k", 0);
        assert_eq!(read(r#"{"Title":null}"#), None);
        assert_eq!(read(r#"{"Title":" \n "}"#), None);
        assert_eq!(read(r#"{"Title":"Hi","ShowTitle":false}"#), None);
        let t = read(
            r##"{"Title":"a<b>&\"c\"\nline\u0007","TitleColor":"red\" onload=\"x","FontFamily":"Bad\"Font","TitleAlignment":"left","FontSize":400,"FontStyle":"Bold Italic","OutlineThickness":0}"##,
        )
        .unwrap();
        assert_eq!(t.lines, ["a<b>&\"c\"", "line"]);
        assert_eq!(
            (
                t.align.as_str(),
                t.size,
                t.color.as_str(),
                t.family.as_str()
            ),
            ("bottom", 12, "#ffffff", "Helvetica")
        );
        assert!(t.bold && t.italic && t.outline == 0);
        let svg = t.svg();
        assert!(svg.contains("a&lt;b&gt;&amp;&quot;c&quot;"), "{svg}");
        assert!(!svg.contains("stroke="), "{svg}");
        let t = read(
            r##"{"Title":"Mute","TitleAlignment":"top","FontSize":9,"TitleColor":"#0f0","FontFamily":"Avenir Next"}"##,
        )
        .unwrap();
        let svg = t.svg();
        assert!(
            svg.contains(r#"font-family="Avenir Next" font-size="9""#),
            "{svg}"
        );
        assert!(svg.contains(r##"fill="#0f0""##) && svg.contains("stroke-width"));
    }

    #[test]
    fn a_title_draws_over_the_panel_or_over_black() {
        let dir = TempDir::new("title-draw");
        let t = Title::read(&manifest(&dir, r#"{"Title":"Two\nlines"}"#), "k", 0).unwrap();
        let jpg = dir.join("01.jpg");
        t.draw(&dir, &jpg).unwrap();
        let blank = fs::read(&jpg).unwrap();
        assert!(valid_jpeg(&blank));
        fs::write(&jpg, include_bytes!("../../../example/01.jpg")).unwrap();
        t.draw(&dir, &jpg).unwrap();
        let drawn = fs::read(&jpg).unwrap();
        assert!(valid_jpeg(&drawn) && drawn != blank);
    }
}
