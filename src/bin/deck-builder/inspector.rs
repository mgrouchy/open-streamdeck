use super::{describe, model::Key, screen::short, theme::*};

pub fn state(key: &Key) -> (&'static str, &'static str) {
    if key.invalid() {
        (ROSE, "Needs repair")
    } else if key.needs_replacement() {
        (AMBER, "Needs mapping")
    } else if !key.args.is_empty() {
        (MINT, "Assigned")
    } else {
        (MUTED, "Not assigned")
    }
}

// Rows of plain description, then the raw action in muted text, each wrapped to `w`.
// Compact rows drop the heading and spacing to keep more of the words.
fn body(key: &Key, n: usize, w: usize, compact: bool) -> Vec<(String, &'static str)> {
    let (heading, plain) = describe::explain(key, n);
    let mut rows = vec![];
    if !compact {
        rows.push((heading.to_owned(), MUTED))
    }
    for (i, paragraph) in plain.iter().enumerate() {
        if i > 0 && !compact {
            rows.push((String::new(), FG))
        }
        rows.extend(
            wrapped(paragraph, w, usize::MAX)
                .into_iter()
                .map(|l| (l, FG)),
        );
    }
    if !key.args.is_empty() {
        rows.push((String::new(), FG));
        rows.push(("RAW ACTION".into(), MUTED));
        for arg in &key.args {
            rows.extend(wrapped(arg, w, usize::MAX).into_iter().map(|l| (l, MUTED)));
        }
    }
    rows
}

// The side panel for key index `i`, from row `top` down to the keybed's `bottom`.
pub fn draw(f: &mut String, x: usize, w: usize, top: usize, bottom: usize, key: &Key, i: usize) {
    let n = i + 1;
    let (color, state) = state(key);
    let button = bottom >= top + 11;
    let last = if button { bottom - 3 } else { bottom };
    let room = (last + 1).saturating_sub(top + 1);
    let mut rows = vec![
        (
            format!("KEY  {n:02}     /     R{} C{}", i / 5 + 1, i % 5 + 1),
            MUTED,
        ),
        (String::new(), FG),
        (short(&key.caption(), w), TITLE),
        (format!("● {state}"), color),
        (String::new(), FG),
    ];
    // Short windows keep the description rather than the spacing.
    let compact = room < 16;
    if compact {
        rows.remove(1);
    }
    if room > rows.len() + 1 {
        let mut more = body(key, n, w, compact);
        let space = room - rows.len();
        if more.len() > space {
            more.truncate(space);
            more[space - 1] = ("…".into(), MUTED);
        }
        rows.extend(more);
    }
    for r in 0..room {
        let (text, fg) = rows.get(r).map_or(("", FG), |(t, c)| (t.as_str(), *c));
        field(f, top + 1 + r, x, w, text, CANVAS, fg)
    }
    if button {
        let verb = if key.args.is_empty() {
            "Assign command"
        } else {
            "Edit command"
        };
        field(f, bottom - 2, x, w, &format!(" a  {verb}  ↵"), FOCUS, LILAC)
    }
}

pub fn wrapped(text: &str, w: usize, limit: usize) -> Vec<String> {
    let mut lines = vec![];
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && text_width(&line) + 1 + text_width(word) > w {
            lines.push(std::mem::take(&mut line));
            if lines.len() >= limit {
                return lines;
            }
        }
        if !line.is_empty() {
            line.push(' ')
        }
        for c in word.chars() {
            if !line.is_empty() && text_width(&line) + width(c) > w {
                lines.push(std::mem::take(&mut line));
                if lines.len() >= limit {
                    return lines;
                }
            }
            line.push(c)
        }
    }
    if lines.len() < limit && !line.is_empty() {
        lines.push(line)
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_and_ellipsis_respect_wide_characters() {
        assert_eq!(short("日本語アプリ", 7), "日本語…");
        assert_eq!(short("🎵🎵🎵", 4), "🎵…");
        assert_eq!(
            wrapped("open 日本語の長いアプリ", 6, 9),
            ["open", "日本語", "の長い", "アプリ"]
        );
        assert_eq!(
            wrapped("e\u{301}e\u{301}e\u{301}", 2, 9),
            ["e\u{301}e\u{301}", "e\u{301}"]
        );
        for line in wrapped("🎵a🎵🎵 x", 3, 9) {
            assert!(text_width(&line) <= 3, "{line}");
        }
    }

    #[test]
    fn panel_puts_plain_words_before_raw_arguments_and_fits_its_rows() {
        let mut key = Key::default();
        key.args = [
            "deck:audio",
            "output",
            "AppleUSBAudioEngine:CalDigit,Inc.:CalDigit TS4 Audio - Rear:3111400:1",
            "CalDigit TS4 Audio - Rear",
            "adjust",
            "4",
        ]
        .map(String::from)
        .to_vec();
        let rows: Vec<_> = body(&key, 13, 30, false).into_iter().map(|r| r.0).collect();
        let raw = rows.iter().position(|r| r == "RAW ACTION").unwrap();
        assert_eq!(
            rows[..3],
            [
                "WHAT IT DOES",
                "Volume +4 on CalDigit TS4",
                "Audio - Rear output."
            ]
        );
        assert!(
            rows[raw + 1..]
                .iter()
                .any(|r| r.contains("AppleUSBAudioEngine"))
        );
        let mut f = String::new();
        draw(&mut f, 90, 30, 5, 16, &key, 12);
        assert!(f.contains("…") && f.contains("Edit command") && !f.contains("RAW"));
        assert!(!f.contains("WHAT IT DOES") && f.contains("Audio - Rear output."));
    }
}
