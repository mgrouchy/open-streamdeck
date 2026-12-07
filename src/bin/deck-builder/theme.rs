use std::fmt::Write as _;

pub const CANVAS: &str = "\x1b[48;2;21;21;27m";
pub const BED: &str = "\x1b[48;2;34;35;43m";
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

pub fn at(out: &mut String, y: usize, x: usize) {
    write!(out, "\x1b[{y};{x}H").unwrap()
}
// Terminal cells per char. Approximate: combining marks, joiners and variation
// selectors take none; common East Asian wide, fullwidth and emoji blocks take two.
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
        (0x231A, 0x231B),
        (0x2614, 0x2615),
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
        (0x1F300, 0x1F64F),
        (0x1F680, 0x1F6FF),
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
pub fn text_width(text: &str) -> usize {
    text.chars().map(width).sum()
}
// Never splits a wide char; zero-width marks stay with the char they follow.
pub fn clipped(text: &str, max: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|&c| {
            used += width(c);
            used <= max
        })
        .map(|c| if c.is_control() { '�' } else { c })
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
fn controls<'a>(
    items: &'a [(char, &'a str)],
    w: usize,
) -> impl Iterator<Item = (usize, usize, char, &'a str)> {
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
pub fn all_fit(items: &[(char, &str)], w: usize) -> bool {
    controls(items, w).count() == items.len()
}
// One hint line format for every screen: "keys  action" pairs, five spaces apart.
pub fn hints(pairs: &[(&str, &str)]) -> String {
    let pairs: Vec<_> = pairs.iter().map(|(k, a)| format!("{k}  {a}")).collect();
    pairs.join("     ")
}
pub fn button_at(items: &[(char, &str)], w: usize, x: usize) -> Option<char> {
    controls(items, w)
        .find(|(start, n, ..)| (*start..start + n).contains(&x))
        .map(|c| c.2)
}
pub fn button_row(out: &mut String, y: usize, w: usize, items: &[(char, &str)]) {
    row(out, y, w, "");
    for (x, n, key, label) in controls(items, w) {
        let (bg, fg) = if key == 's' || key == 'n' {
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
        assert_eq!(clipped("日本語", 5), "日本");
        assert_eq!(clipped("a🎵b", 2), "a");
        assert_eq!(clipped("e\u{301}x", 1), "e\u{301}");
        assert_eq!(clipped("a\tb", 3), "a�b");
        let mut out = String::new();
        field(&mut out, 1, 1, 5, "日本語", "", "");
        assert!(out.ends_with("日本 "));
    }
}
