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
// Which Elgato page or folder a layout came from, so a later sync can match it
// even after pages are reordered or a different page becomes the root.
pub const PAGE_ID: &str = ".elgato-page-id";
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

pub fn plugin_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

// A user plugin is its own executable in its own directory, outside every profile.
pub fn plugin_dir(name: &str) -> Option<std::path::PathBuf> {
    let base = std::env::var_os("OPEN_STREAMDECK_PLUGINS")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                Path::new(&home).join("Library/Application Support/open-streamdeck/plugins")
            })
        })?;
    plugin_name(name).then(|| base.join(name))
}

pub const MODIFIERS: [(&str, u64); 4] = [
    ("command", 0x10_0000),
    ("control", 0x4_0000),
    ("option", 0x8_0000),
    ("shift", 0x2_0000),
];

// A macOS virtual key code and its CGEvent modifier flags.
pub fn key_chord(code: &str, mods: &[String]) -> Option<(u16, u64)> {
    let code = code.parse().ok().filter(|code| *code <= 127)?;
    let mut flags = 0;
    for name in mods {
        let (_, flag) = MODIFIERS.iter().find(|(known, _)| known == name)?;
        if flags & flag != 0 {
            return None;
        }
        flags |= flag;
    }
    Some((code, flags))
}

pub fn arguments(text: &str) -> Result<Vec<String>, &'static str> {
    let args: Vec<_> = text.lines().map(str::to_owned).collect();
    let valid = match args.as_slice() {
        [cmd] if matches!(cmd.as_str(), "deck:blank" | "deck:back") => true,
        [cmd, page] if cmd == "deck:page" => page == "." || numbered(page, "page-"),
        [cmd, id] if cmd == "deck:profile" => uuid(id),
        [cmd, folder] if cmd == "deck:folder" => numbered(folder, "folder-"),
        [cmd, rest @ ..] if cmd == "deck:audio" => crate::audio::Control::parse(rest).is_some(),
        [cmd, name, ..] if matches!(cmd.as_str(), "deck:plugin" | "deck:live") => plugin_name(name),
        [cmd, code, mods @ ..] if cmd == "deck:key" => key_chord(code, mods).is_some(),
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
