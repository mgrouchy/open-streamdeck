use std::path::Path;

pub const KEYS: usize = 15;
pub const SIDE: usize = 72;

fn numbered(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|n| n.len() >= 2 && n.bytes().all(|c| c.is_ascii_digit()))
}
pub fn child_layout(s: &str) -> bool {
    numbered(s, "page-") || numbered(s, "folder-")
}

pub const SOURCE_ID: &str = ".elgato-profile-id";
pub const MARKER: &str = ".deck-profile";
pub const REPORT: &str = "MIGRATION.txt";
pub const UNSUPPORTED: &str = "UNSUPPORTED (inactive)";
pub const MAPPED: &str = "mapped";
pub const MUSIC_TOGGLE: [&str; 3] = [
    "/usr/bin/osascript",
    "-e",
    "tell application \"Music\" to playpause",
];
pub fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub fn arguments(text: &str) -> Result<Vec<String>, &'static str> {
    let args: Vec<_> = text.lines().map(str::to_owned).collect();
    let valid = match args.as_slice() {
        [cmd] if matches!(cmd.as_str(), "deck:blank" | "deck:back") => true,
        [cmd, page] if cmd == "deck:page" => page == "." || numbered(page, "page-"),
        [cmd, id] if cmd == "deck:profile" => uuid(id),
        [cmd, folder] if cmd == "deck:folder" => numbered(folder, "folder-"),
        [cmd, rest @ ..] if cmd == "deck:audio" => crate::audio::Control::parse(rest).is_some(),
        [exe, ..] => Path::new(exe).is_absolute(),
        [] => false,
    };
    if valid && !text.contains('\0') {
        Ok(args)
    } else {
        Err("expected an absolute executable or a valid deck binding")
    }
}

// Walk the marker segments to the frame header; no pixel decoding.
fn jpeg_size(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut rest = bytes.get(2..)?;
    loop {
        let [0xff, marker, hi, lo, ..] = *rest else {
            return None;
        };
        let len = usize::from(hi) << 8 | usize::from(lo);
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let [_, h1, h0, w1, w0, ..] = *rest.get(4..)? else {
                return None;
            };
            return Some((
                usize::from(w1) << 8 | usize::from(w0),
                usize::from(h1) << 8 | usize::from(h0),
            ));
        }
        rest = rest.get(2 + len.max(2)..)?;
    }
}

pub fn valid_jpeg(bytes: &[u8]) -> bool {
    bytes.len() <= 65536
        && bytes.starts_with(&[0xff, 0xd8])
        && bytes.ends_with(&[0xff, 0xd9])
        && jpeg_size(bytes) == Some((SIDE, SIDE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_jpeg_must_declare_72_by_72() {
        let good = include_bytes!("../example/01.jpg");
        assert!(valid_jpeg(good));
        let at = good.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        let mut wide = good.to_vec();
        wide[at + 8] = 144;
        assert!(!valid_jpeg(&wide));
        assert!(!valid_jpeg(&good[..at + 6]));
        assert!(!valid_jpeg(&[0xff, 0xd8, 0xff, 0xd9]));
    }
}
