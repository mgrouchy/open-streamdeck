use super::{graphics, preview::Rgb};
use std::fmt::Write as _;

pub const CANVAS: &str = "\x1b[48;2;21;21;27m";
// The keybed is both a terminal background and the corners of rendered keycaps.
macro_rules! background {
    ($r:literal, $g:literal, $b:literal) => {
        (
            [$r, $g, $b],
            concat!("\x1b[48;2;", $r, ";", $g, ";", $b, "m"),
        )
    };
}
const KEYBED: (Rgb, &str) = background!(34, 35, 43);
pub const BED_RGB: Rgb = KEYBED.0;
pub const BED: &str = KEYBED.1;
pub const TITLE: &str = "\x1b[38;2;249;246;255m";
pub const ACCENT_BG: &str = "\x1b[48;2;197;181;250m";
pub const INK: &str = "\x1b[38;2;32;28;41m";
pub const LILAC: &str = "\x1b[38;2;207;192;255m";
pub const PANEL: &str = "\x1b[48;2;37;37;47m";
pub const TILE: &str = "\x1b[48;2;25;31;41m";
pub const FG: &str = "\x1b[38;2;229;235;243m";
pub const MUTED: &str = "\x1b[38;2;155;169;187m";
pub const EDGE: &str = "\x1b[38;2;65;78;96m";
pub const MINT: &str = "\x1b[38;2;108;229;198m";
pub const AMBER: &str = "\x1b[38;2;245;195;116m";
pub const ROSE: &str = "\x1b[38;2;252;146;156m";
pub const FOCUS: &str = "\x1b[48;2;56;48;70m";

pub fn frame() -> String {
    let mut f = String::new();
    graphics::clear(&mut f);
    write!(f, "{CANVAS}{FG}\x1b[2J").unwrap();
    f
}
// Clipped to `w` cells, with an ellipsis when anything is cut.
pub fn short(s: &str, w: usize) -> String {
    if text_width(s) > w && w > 1 {
        format!("{}…", clipped(s, w - 1))
    } else {
        clipped(s, w)
    }
}

pub fn at(out: &mut String, y: usize, x: usize) {
    write!(out, "\x1b[{y};{x}H").unwrap()
}
// Terminal cells per char. Approximate: combining marks, joiners and variation
// selectors take none; common East Asian wide, fullwidth and emoji take two.
pub fn width(c: char) -> usize {
    const ZERO: &[(u32, u32)] = &[
        (0x0300, 0x036F),
        (0x1AB0, 0x1AFF),
        (0x1DC0, 0x1DFF),
        (0x200B, 0x200F),
        (0x2060, 0x2064),
        (0x20D0, 0x20FF),
        (0xFE00, 0xFE0F),
        (0xFE20, 0xFE2F),
        (0xFEFF, 0xFEFF),
        (0xE0100, 0xE01EF),
    ];
    const WIDE: &[(u32, u32)] = &[
        (0x1100, 0x115F),
        // Symbols drawn as emoji by default, such as ⌛ ⏰ ⚡ ✅ ✨ ❌ ⭐.
        (0x231A, 0x231B),
        (0x23E9, 0x23EC),
        (0x23F0, 0x23F0),
        (0x23F3, 0x23F3),
        (0x25FD, 0x25FE),
        (0x2614, 0x2615),
        (0x2648, 0x2653),
        (0x267F, 0x267F),
        (0x2693, 0x2693),
        (0x26A1, 0x26A1),
        (0x26AA, 0x26AB),
        (0x26BD, 0x26BE),
        (0x26C4, 0x26C5),
        (0x26CE, 0x26CE),
        (0x26D4, 0x26D4),
        (0x26EA, 0x26EA),
        (0x26F2, 0x26F3),
        (0x26F5, 0x26F5),
        (0x26FA, 0x26FA),
        (0x26FD, 0x26FD),
        (0x2705, 0x2705),
        (0x270A, 0x270B),
        (0x2728, 0x2728),
        (0x274C, 0x274C),
        (0x274E, 0x274E),
        (0x2753, 0x2755),
        (0x2757, 0x2757),
        (0x2795, 0x2797),
        (0x27B0, 0x27B0),
        (0x27BF, 0x27BF),
        (0x2B1B, 0x2B1C),
        (0x2B50, 0x2B50),
        (0x2B55, 0x2B55),
        (0x2E80, 0x303E),
        (0x3041, 0x33FF),
        (0x3400, 0x4DBF),
        (0x4E00, 0x9FFF),
        (0xA000, 0xA4CF),
        (0xAC00, 0xD7A3),
        (0xF900, 0xFAFF),
        (0xFE30, 0xFE4F),
        (0xFF00, 0xFF60),
        (0xFFE0, 0xFFE6),
        (0x1F004, 0x1F004),
        (0x1F0CF, 0x1F0CF),
        (0x1F18E, 0x1F18E),
        (0x1F191, 0x1F19A),
        (0x1F200, 0x1F2FF),
        (0x1F300, 0x1F64F),
        (0x1F680, 0x1F6FF),
        (0x1F7E0, 0x1F7F0),
        (0x1F900, 0x1F9FF),
        (0x1FA70, 0x1FAFF),
        (0x20000, 0x3FFFD),
    ];
    let has = |table: &[(u32, u32)]| {
        table
            .iter()
            .any(|&(lo, hi)| (lo..=hi).contains(&u32::from(c)))
    };
    if has(ZERO) {
        0
    } else if has(WIDE) {
        2
    } else {
        1
    }
}
// Cells for `c` followed by `next`: emoji presentation (U+FE0F) makes a narrow symbol wide.
pub fn cells(c: char, next: Option<char>) -> usize {
    match width(c) {
        1 if next == Some('\u{FE0F}') => 2,
        w => w,
    }
}
fn each_cells(text: &str) -> impl Iterator<Item = (char, usize)> + '_ {
    let mut chars = text.chars().peekable();
    std::iter::from_fn(move || {
        let c = chars.next()?;
        Some((c, cells(c, chars.peek().copied())))
    })
}
pub fn text_width(text: &str) -> usize {
    each_cells(text).map(|(_, n)| n).sum()
}
// Never splits a wide char; zero-width marks stay with the char they follow.
pub fn clipped(text: &str, max: usize) -> String {
    let mut used = 0;
    each_cells(text)
        .take_while(|&(_, n)| {
            used += n;
            used <= max
        })
        .map(|(c, _)| if c.is_control() { '�' } else { c })
        .collect()
}
pub fn field(out: &mut String, y: usize, x: usize, width: usize, text: &str, bg: &str, fg: &str) {
    at(out, y, x);
    let s = clipped(text, width);
    let pad = width - text_width(&s);
    write!(out, "{bg}{fg}{s}{:pad$}", "").unwrap()
}
pub fn row(out: &mut String, y: usize, w: usize, text: &str) {
    at(out, y, 1);
    write!(
        out,
        "{CANVAS}{FG}\x1b[2K{}",
        clipped(text, w.saturating_sub(1))
    )
    .unwrap()
}
pub fn header(out: &mut String, w: usize, section: &str) {
    field(out, 1, 1, w.saturating_sub(1), "", PANEL, FG);
    at(out, 1, 3);
    write!(
        out,
        "{LILAC}◈  \x1b[1mDeck Studio\x1b[22m  {EDGE}/  {MUTED}{}",
        clipped(section, w.saturating_sub(23))
    )
    .unwrap();
    if w >= 62 {
        field(out, 1, w - 17, 15, "○  Offline edit", PANEL, MUTED);
    }
}

// Same button extents for drawing and hit testing.
fn controls<'a, T: Copy>(
    items: &'a [(T, &'a str)],
    w: usize,
) -> impl Iterator<Item = (usize, usize, T, &'a str)> {
    let mut x = 2;
    items
        .iter()
        .map(move |&(key, label)| {
            let start = x;
            let width = text_width(label) + 2;
            x += width + 1;
            (start, width, key, label)
        })
        .take_while(move |(x, n, ..)| x + n <= w)
}
pub fn all_fit<T: Copy>(items: &[(T, &str)], w: usize) -> bool {
    controls(items, w).count() == items.len()
}
// One hint line format for every screen: "keys  action" pairs, five spaces apart.
pub fn hints(pairs: &[(&str, &str)]) -> String {
    let pairs: Vec<_> = pairs.iter().map(|(k, a)| format!("{k}  {a}")).collect();
    pairs.join("     ")
}
pub fn button_at<T: Copy>(items: &[(T, &str)], w: usize, x: usize) -> Option<T> {
    controls(items, w)
        .find(|(start, n, ..)| (*start..start + n).contains(&x))
        .map(|c| c.2)
}
// `accent` marks the screen's main button.
pub fn button_row<T: Copy + PartialEq>(
    out: &mut String,
    y: usize,
    w: usize,
    items: &[(T, &str)],
    accent: Option<T>,
) {
    row(out, y, w, "");
    for (x, n, key, label) in controls(items, w) {
        let (bg, fg) = if Some(key) == accent {
            (ACCENT_BG, INK)
        } else {
            (PANEL, FG)
        };
        field(out, y, x, n, &format!(" {label}"), bg, fg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_and_padding_count_terminal_cells() {
        assert_eq!(text_width("日本語"), 6);
        assert_eq!(text_width("ｆｕｌｌ"), 8);
        assert_eq!(text_width("🎵 Music"), 8);
        assert_eq!(text_width("Cafe\u{301}"), 4);
        assert_eq!(text_width("👍\u{FE0F}\u{200D}"), 2);
        for emoji in [
            "⚡",
            "✅",
            "⭐",
            "❌",
            "✨",
            "🟢",
            "⏰",
            "❤\u{FE0F}",
            "☀\u{FE0F}",
            "🀄",
            "🈁",
            "🇨🇦",
        ] {
            assert_eq!(text_width(emoji), 2, "{emoji}");
        }
        assert_eq!(text_width("❤ ☀ → ✓"), 7);
        assert_eq!(clipped("a❤\u{FE0F}b", 2), "a");
        assert_eq!(clipped("a❤\u{FE0F}b", 3), "a❤\u{FE0F}");
        assert_eq!(clipped("日本語", 5), "日本");
        assert_eq!(clipped("a🎵b", 2), "a");
        assert_eq!(clipped("e\u{301}x", 1), "e\u{301}");
        assert_eq!(clipped("a\tb", 3), "a�b");
        let mut out = String::new();
        field(&mut out, 1, 1, 5, "日本語", "", "");
        assert!(out.ends_with("日本 "));
    }
}
