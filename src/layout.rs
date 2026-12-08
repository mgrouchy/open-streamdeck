use crate::audio::Control;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const COLS: usize = 5;
pub const ROWS: usize = 3;
pub const KEYS: usize = COLS * ROWS;
pub const SIDE: usize = 72;

// Everything that belongs to one key travels together.
pub const PARTS: [&str; 3] = ["action", "jpg", "source.json"];

// Key n's file with extension `ext`, such as "04.action".
pub fn slot_name(n: usize, ext: &str) -> String {
    format!("{n:02}.{ext}")
}

pub fn slot_file(dir: &Path, n: usize, ext: &str) -> PathBuf {
    dir.join(slot_name(n, ext))
}

fn numbered(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|n| n.len() >= 2 && n.bytes().all(|c| c.is_ascii_digit()))
}
pub fn child_layout(s: &str) -> bool {
    numbered(s, "page-") || numbered(s, "folder-")
}

// An imported page or folder belongs to the profile above it, which holds the report.
pub fn family_root(dir: &Path) -> &Path {
    match dir.parent() {
        Some(parent)
            if dir
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(child_layout)
                && parent.join(REPORT).is_file() =>
        {
            parent
        }
        _ => dir,
    }
}

// A bare file name's parent is the current directory.
pub fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub fn in_elgato_profile(path: &Path) -> bool {
    path.ancestors().any(|p| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("sdProfile"))
    })
}

pub const SOURCE_ID: &str = ".elgato-profile-id";
// Which Elgato page or folder a layout came from, so a later sync can match it
// even after pages are reordered or a different page becomes the root.
pub const PAGE_ID: &str = ".elgato-page-id";
pub const MARKER: &str = ".deck-profile";
pub const REPORT: &str = "MIGRATION.txt";
pub const UNSUPPORTED: &str = "UNSUPPORTED (inactive)";
pub const MAPPED: &str = "mapped";
// An id file such as SOURCE_ID or PAGE_ID, lowercased. Never read through a link, and
// small, because the controller reads every sibling profile's.
pub fn read_id(dir: &Path, name: &str) -> Option<String> {
    let file = dir.join(name);
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= 64) {
        return None;
    }
    let id = fs::read_to_string(file).ok()?;
    Some(id.trim().to_ascii_lowercase())
}

// Log text that doctor reads back. The controller logs LOG_STARTED at every start, so
// doctor looks only at the current run; deck-key logs LOG_KEYS_REFUSED.
pub const LOG_STARTED: &str = "Waiting for MK.2";
pub const LOG_KEYS_REFUSED: &str = "not allowed to send keys";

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
pub fn plugin_dir(name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("OPEN_STREAMDECK_PLUGINS")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                Path::new(&home).join("Library/Application Support/open-streamdeck/plugins")
            })
        })?;
    plugin_name(name).then(|| base.join(name))
}

// A backlight level in percent, or a signed step from the current one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Light {
    Set(u8),
    Step(i8),
}

impl Light {
    fn parse(text: &str) -> Option<Self> {
        if text.starts_with(['+', '-']) {
            let step: i8 = text.parse().ok()?;
            ((-100..=100).contains(&step) && step != 0).then_some(Self::Step(step))
        } else {
            let level: u8 = text.parse().ok()?;
            (level <= 100).then_some(Self::Set(level))
        }
    }

    pub fn apply(self, level: u8) -> u8 {
        match self {
            Self::Set(level) => level,
            Self::Step(step) => level.saturating_add_signed(step).min(100),
        }
    }
}

// Media key names and their macOS NX_KEYTYPE codes.
pub const MEDIA_KEYS: [(&str, u32); 6] = [
    ("play", 16),
    ("next", 17),
    ("previous", 18),
    ("volume-up", 0),
    ("volume-down", 1),
    ("mute", 7),
];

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

// One parsed action file. Every deck binding borrows from the action's lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Binding<'a> {
    Blank,
    Back,
    // "." or a page-NN layout.
    Page(&'a str),
    // A folder-NN layout.
    Folder(&'a str),
    // A sibling profile's Elgato source id.
    Profile(&'a str),
    Audio(Control<'a>),
    Key {
        code: u16,
        flags: u64,
    },
    // Text to type: the lines after the command, joined by newlines, each typed as Return.
    Text(&'a [String]),
    // A system media key, one of MEDIA_KEYS.
    Media(&'a str),
    // The deck's backlight.
    Brightness(Light),
    // "deck:live" when live; args are the lines after the name.
    Plugin {
        name: &'a str,
        live: bool,
        args: &'a [String],
    },
    // An absolute executable and its arguments, all lines included.
    Exec(&'a [String]),
}

impl<'a> Binding<'a> {
    pub fn parse(args: &'a [String]) -> Option<Self> {
        Some(match args {
            [cmd] if cmd == "deck:blank" => Self::Blank,
            [cmd] if cmd == "deck:back" => Self::Back,
            [cmd, page] if cmd == "deck:page" && (page == "." || numbered(page, "page-")) => {
                Self::Page(page)
            }
            [cmd, id] if cmd == "deck:profile" && uuid(id) => Self::Profile(id),
            [cmd, folder] if cmd == "deck:folder" && numbered(folder, "folder-") => {
                Self::Folder(folder)
            }
            [cmd, rest @ ..] if cmd == "deck:audio" => Self::Audio(Control::parse(rest)?),
            [cmd, name, args @ ..]
                if matches!(cmd.as_str(), "deck:plugin" | "deck:live") && plugin_name(name) =>
            {
                Self::Plugin {
                    name,
                    live: cmd == "deck:live",
                    args,
                }
            }
            // The joined text, newlines included, must be 1 to 4096 bytes.
            [cmd, text @ ..]
                if cmd == "deck:text"
                    && (2..=4097).contains(&text.iter().map(|l| l.len() + 1).sum::<usize>()) =>
            {
                Self::Text(text)
            }
            [cmd, level] if cmd == "deck:brightness" => Self::Brightness(Light::parse(level)?),
            [cmd, key] if cmd == "deck:media" && MEDIA_KEYS.iter().any(|(k, _)| k == key) => {
                Self::Media(key)
            }
            [cmd, code, mods @ ..] if cmd == "deck:key" => {
                let (code, flags) = key_chord(code, mods)?;
                Self::Key { code, flags }
            }
            [exe, ..] if Path::new(exe).is_absolute() => Self::Exec(args),
            _ => return None,
        })
    }
}

pub fn arguments(text: &str) -> Result<Vec<String>, &'static str> {
    let args: Vec<_> = text.lines().map(str::to_owned).collect();
    if Binding::parse(&args).is_some() && !text.contains('\0') {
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
    use crate::{audio::Operation, testing::TempDir};

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn binding_parses_every_deck_command_and_absolute_executables() {
        let uid = "01234567-89AB-CDEF-0123-456789abcdef";
        let profile = lines(&format!("deck:profile\n{uid}"));
        let plugin = lines("deck:plugin\nmark\ntwo words\n");
        let live = lines("deck:live\nmark");
        let exec = lines("/bin/echo\nhello world\n");
        let audio = lines("deck:audio\noutput\nUSB:Speaker\nUSB Speaker\nadjust\n-4");
        let mute = lines("deck:audio\ninput\nUSB:Mic\nUSB Mic\nmute");
        for (text, expected) in [
            ("deck:blank", Binding::Blank),
            ("deck:back", Binding::Back),
            ("deck:page\n.", Binding::Page(".")),
            ("deck:page\npage-02", Binding::Page("page-02")),
            ("deck:page\npage-123", Binding::Page("page-123")),
            ("deck:folder\nfolder-01", Binding::Folder("folder-01")),
            (
                "deck:key\n124\ncontrol\nshift",
                Binding::Key {
                    code: 124,
                    flags: 0x4_0000 | 0x2_0000,
                },
            ),
            ("deck:key\n0", Binding::Key { code: 0, flags: 0 }),
            ("deck:media\nplay", Binding::Media("play")),
            ("deck:brightness\n0", Binding::Brightness(Light::Set(0))),
            ("deck:brightness\n100", Binding::Brightness(Light::Set(100))),
            ("deck:brightness\n+10", Binding::Brightness(Light::Step(10))),
            (
                "deck:brightness\n-25",
                Binding::Brightness(Light::Step(-25)),
            ),
            ("deck:media\nvolume-down", Binding::Media("volume-down")),
            (
                "deck:key\n127",
                Binding::Key {
                    code: 127,
                    flags: 0,
                },
            ),
        ] {
            assert_eq!(Binding::parse(&lines(text)), Some(expected), "{text}");
        }
        assert_eq!(Binding::parse(&profile), Some(Binding::Profile(uid)));
        assert_eq!(
            Binding::parse(&plugin),
            Some(Binding::Plugin {
                name: "mark",
                live: false,
                args: &plugin[2..],
            })
        );
        assert_eq!(
            Binding::parse(&live),
            Some(Binding::Plugin {
                name: "mark",
                live: true,
                args: &[],
            })
        );
        assert_eq!(Binding::parse(&exec), Some(Binding::Exec(&exec)));
        for (text, typed) in [
            ("deck:text\nhello", &["hello"][..]),
            ("deck:text\nhi there\n\n", &["hi there", ""]),
            ("deck:text\n\n\n", &["", ""]),
        ] {
            let args = lines(text);
            assert_eq!(
                Binding::parse(&args),
                Some(Binding::Text(&args[1..])),
                "{text}"
            );
            assert_eq!(args[1..], *typed);
        }
        let long = |n| lines(&format!("deck:text\n{}", "x".repeat(n)));
        assert!(Binding::parse(&long(4096)).is_some());
        assert!(Binding::parse(&long(4097)).is_none());
        let Some(Binding::Audio(control)) = Binding::parse(&audio) else {
            panic!("expected an audio binding");
        };
        assert_eq!(
            (control.input, control.uid, control.name, control.operation),
            (false, "USB:Speaker", "USB Speaker", Operation::Adjust(-4))
        );
        let Some(Binding::Audio(control)) = Binding::parse(&mute) else {
            panic!("expected an audio binding");
        };
        assert!(control.input && control.operation == Operation::ToggleMute);
    }

    #[test]
    fn light_steps_stay_between_off_and_full() {
        assert_eq!(Light::Set(40).apply(90), 40);
        assert_eq!(Light::Step(25).apply(90), 100);
        assert_eq!(Light::Step(-25).apply(10), 0);
        assert_eq!(Light::Step(-10).apply(50), 40);
    }

    #[test]
    fn binding_rejects_everything_else() {
        for bad in [
            "",
            "echo\nhi",
            "relative/tool",
            "deck:blank\nx",
            "deck:back\nx",
            "deck:page",
            "deck:page\n..",
            "deck:page\n../outside",
            "deck:page\npage-2",
            "deck:page\npage-0x",
            "deck:page\nfolder-01",
            "deck:page\npage-02\nextra",
            "deck:folder\n.",
            "deck:text",
            "deck:text\n\n",
            "deck:media",
            "deck:media\nstop",
            "deck:brightness",
            "deck:brightness\n101",
            "deck:brightness\n+0",
            "deck:brightness\n-101",
            "deck:brightness\nhalf",
            "deck:brightness\n50\n60",
            "deck:media\nplay\nnext",
            "deck:folder\npage-02",
            "deck:profile",
            "deck:profile\nnot-a-uuid",
            "deck:profile\n0123456789abcdef0123456789abcdef0123",
            "deck:audio",
            "deck:audio\nboth\nuid\nname\nmute",
            "deck:audio\noutput\n\nname\nmute",
            "deck:audio\noutput\nuid\nname\nadjust\n0",
            "deck:audio\noutput\nuid\nname\nadjust\n26",
            "deck:audio\noutput\nuid\nname\nmute\nextra",
            "deck:plugin",
            "deck:plugin\n../x",
            "deck:plugin\nUpper",
            "deck:live\n",
            "deck:key",
            "deck:key\n128",
            "deck:key\n-1",
            "deck:key\n4\nhyper",
            "deck:key\n4\nshift\nshift",
            "deck:unknown",
            "deck:exec\n/bin/true",
        ] {
            assert_eq!(Binding::parse(&lines(bad)), None, "{bad:?}");
            assert!(arguments(bad).is_err(), "{bad:?}");
        }
        assert!(arguments("/bin/echo\0bad").is_err());
        assert_eq!(
            arguments("deck:page\npage-02\n").unwrap(),
            ["deck:page", "page-02"]
        );
    }

    #[test]
    fn slot_files_and_path_rules() {
        assert_eq!((KEYS, PARTS.len()), (15, 3));
        assert_eq!(slot_name(4, "source.json"), "04.source.json");
        assert_eq!(
            slot_file(Path::new("/p"), 15, "jpg"),
            Path::new("/p/15.jpg")
        );
        assert_eq!(parent_dir(Path::new("name")), Path::new("."));
        assert_eq!(parent_dir(Path::new("a/b")), Path::new("a"));
        assert_eq!(parent_dir(Path::new("/")), Path::new("."));
        for inside in ["/x/A.sdProfile", "/x/a.SDPROFILE/Profiles/p", "b.sdprofile"] {
            assert!(in_elgato_profile(Path::new(inside)), "{inside}");
        }
        for outside in ["/x/sdProfile", "/x/a.sdProfiles/b", "/x/a/b"] {
            assert!(!in_elgato_profile(Path::new(outside)), "{outside}");
        }
    }

    #[test]
    fn family_root_and_ids() {
        let root = TempDir::new("layout-family");
        let page = root.join("page-02");
        let other = root.join("Other");
        fs::create_dir(&page).unwrap();
        fs::create_dir(&other).unwrap();
        assert_eq!(family_root(&page), page);
        fs::write(root.join(REPORT), "").unwrap();
        assert_eq!(family_root(&page), &*root);
        assert_eq!(family_root(&other), other);
        assert_eq!(family_root(&root), &*root);
        fs::write(page.join(PAGE_ID), " ABC-def\n").unwrap();
        assert_eq!(read_id(&page, PAGE_ID).as_deref(), Some("abc-def"));
        assert_eq!(read_id(&other, PAGE_ID), None);
        fs::write(other.join(PAGE_ID), "x".repeat(65)).unwrap();
        assert_eq!(read_id(&other, PAGE_ID), None);
        std::os::unix::fs::symlink(page.join(PAGE_ID), root.join(PAGE_ID)).unwrap();
        assert_eq!(read_id(&root, PAGE_ID), None);
    }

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
