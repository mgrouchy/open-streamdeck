use super::{library::child_label, model::Key, shortcut};
use open_streamdeck::{
    audio::Operation,
    layout::{Binding, Light, MODIFIERS, plugin_dir, slot_name},
};
use std::path::Path;

// macOS virtual key codes: the symbol used in captions and the spoken name.
const KEY_NAMES: &[(&str, &str, &str)] = &[
    ("0", "A", "A"),
    ("11", "B", "B"),
    ("8", "C", "C"),
    ("2", "D", "D"),
    ("14", "E", "E"),
    ("3", "F", "F"),
    ("5", "G", "G"),
    ("4", "H", "H"),
    ("34", "I", "I"),
    ("38", "J", "J"),
    ("40", "K", "K"),
    ("37", "L", "L"),
    ("46", "M", "M"),
    ("45", "N", "N"),
    ("31", "O", "O"),
    ("35", "P", "P"),
    ("12", "Q", "Q"),
    ("15", "R", "R"),
    ("1", "S", "S"),
    ("17", "T", "T"),
    ("32", "U", "U"),
    ("9", "V", "V"),
    ("13", "W", "W"),
    ("7", "X", "X"),
    ("16", "Y", "Y"),
    ("6", "Z", "Z"),
    ("29", "0", "0"),
    ("18", "1", "1"),
    ("19", "2", "2"),
    ("20", "3", "3"),
    ("21", "4", "4"),
    ("23", "5", "5"),
    ("22", "6", "6"),
    ("26", "7", "7"),
    ("28", "8", "8"),
    ("25", "9", "9"),
    ("36", "↩", "Return"),
    ("48", "⇥", "Tab"),
    ("49", "Space", "Space"),
    ("51", "⌫", "Delete"),
    ("53", "⎋", "Escape"),
    ("117", "⌦", "Forward Delete"),
    ("115", "↖", "Home"),
    ("119", "↘", "End"),
    ("116", "⇞", "Page Up"),
    ("121", "⇟", "Page Down"),
    ("123", "←", "Left Arrow"),
    ("124", "→", "Right Arrow"),
    ("125", "↓", "Down Arrow"),
    ("126", "↑", "Up Arrow"),
    ("122", "F1", "F1"),
    ("120", "F2", "F2"),
    ("99", "F3", "F3"),
    ("118", "F4", "F4"),
    ("96", "F5", "F5"),
    ("97", "F6", "F6"),
    ("98", "F7", "F7"),
    ("100", "F8", "F8"),
    ("101", "F9", "F9"),
    ("109", "F10", "F10"),
    ("103", "F11", "F11"),
    ("111", "F12", "F12"),
];

// Modifiers in the order macOS menus list them, with their symbols.
const HELD: [(&str, &str); 4] = [
    ("control", "⌃"),
    ("option", "⌥"),
    ("shift", "⇧"),
    ("command", "⌘"),
];

fn flag(modifier: &str) -> u64 {
    MODIFIERS
        .iter()
        .find(|(name, _)| *name == modifier)
        .map_or(0, |(_, flag)| *flag)
}

// A chord as symbols, "⌃←", and as words, "Control + Left Arrow".
fn chord(code: &str, flags: u64) -> (String, String) {
    let held = HELD.iter().filter(|(name, _)| flags & flag(name) != 0);
    let mut symbols: String = held.clone().map(|(_, symbol)| *symbol).collect();
    let mut words: Vec<String> = held.map(|(m, _)| m[..1].to_uppercase() + &m[1..]).collect();
    match KEY_NAMES.iter().find(|k| k.0 == code) {
        Some(&(_, symbol, word)) => {
            symbols.push_str(symbol);
            words.push(word.into())
        }
        None => {
            symbols.push_str(&format!("Key {code}"));
            words.push(format!("key code {code}"))
        }
    }
    (symbols, words.join(" + "))
}

// The glyph a keycap without artwork shows.
#[derive(Clone, Copy)]
pub enum Legend {
    Moon,
    Globe,
    Speaker,
    Mic,
    Next,
    Back,
    Command,
    Plus,
    Warning,
    Unmapped,
    Live,
}

// Elgato actions the importer keeps inactive: id, name, short name and glyph.
const ELGATO: &[(&str, &str, &str, Legend)] = &[
    (
        "com.elgato.streamdeck.system.sleep",
        "Deck sleep",
        "Sleep",
        Legend::Moon,
    ),
    (
        "com.elgato.volume-controller.output-device-control",
        "Output audio",
        "Output",
        Legend::Speaker,
    ),
    (
        "com.elgato.volume-controller.input-device-control",
        "Input audio",
        "Input",
        Legend::Mic,
    ),
    (
        "com.elgato.streamdeck.page.next",
        "Next page",
        "Next page",
        Legend::Next,
    ),
    (
        "com.elgato.streamdeck.page.previous",
        "Previous page",
        "Previous page",
        Legend::Back,
    ),
    ("com.nuagic.myip.action", "My IP", "My IP", Legend::Globe),
];

fn imported(id: &str) -> (&str, &str, Legend) {
    ELGATO
        .iter()
        .find(|e| e.0 == id)
        .map_or((id, id, Legend::Unmapped), |&(_, name, short, legend)| {
            (name, short, legend)
        })
}

pub fn legend(key: &Key) -> Legend {
    if key.invalid() {
        return Legend::Warning;
    }
    if let Some(id) = key.missing_import() {
        return imported(id).2;
    }
    match key.binding() {
        _ if key.args.is_empty() => Legend::Plus,
        Some(Binding::Plugin { live: true, .. }) => Legend::Live,
        _ => Legend::Command,
    }
}

// How one binding reads: the caption under its key, a shorter one for narrow keys,
// and plain sentences for the inspector.
pub struct Described {
    pub caption: String,
    pub short: String,
    pub sentences: Vec<String>,
}

fn said(
    caption: impl Into<String>,
    short: impl Into<String>,
    sentence: impl Into<String>,
) -> Described {
    Described {
        caption: caption.into(),
        short: short.into(),
        sentences: vec![sentence.into()],
    }
}

fn with(args: &[String]) -> String {
    match args {
        [] => String::new(),
        _ => format!(" with {}", args.join(" ")),
    }
}

pub fn describe(binding: &Binding) -> Described {
    let same = |caption: String, sentence: String| said(caption.clone(), caption, sentence);
    match *binding {
        Binding::Blank => said(
            "Deck sleep",
            "Sleep",
            "Turns the deck's screen off until the next key press.",
        ),
        Binding::Back => said("Back", "Back", "Returns to the page that opened this one."),
        Binding::Profile(_) => said(
            "Switch profile",
            "Profile",
            "Shows another imported profile on the deck.",
        ),
        Binding::Page(".") => said("Main page", "Main page", "Shows this profile's first page."),
        Binding::Page(page) => {
            let label = child_label(page).unwrap_or_else(|| page.into());
            let sentence = format!("Shows {label} of this profile.");
            same(label, sentence)
        }
        Binding::Folder(folder) => {
            let label = child_label(folder).unwrap_or_else(|| folder.into());
            let sentence = format!("Opens {label}; its Back key returns here.");
            same(label, sentence)
        }
        Binding::Key { code, flags } => {
            let (symbols, words) = chord(&code.to_string(), flags);
            let sentence = format!("Presses {words} ({symbols}) on this Mac.");
            same(symbols, sentence)
        }
        Binding::Text(lines) => {
            let text = lines.join("\n");
            let body = text.trim_end_matches('\n').replace('\n', " ⏎ ");
            let mut shown: String = body.chars().take(40).collect();
            if shown.len() < body.len() {
                shown.push('…');
            }
            let enter = if text.ends_with('\n') {
                ", then presses Return"
            } else {
                ""
            };
            said("Type text", "Text", format!("Types “{shown}”{enter}."))
        }
        Binding::Brightness(light) => {
            let (caption, sentence) = match light {
                Light::Set(level) => (
                    format!("Brightness {level}%"),
                    format!("Sets the deck's backlight to {level}%."),
                ),
                Light::Step(step) => (
                    format!("Brightness {step:+}"),
                    format!("Changes the deck's backlight by {step:+} percentage points."),
                ),
            };
            said(caption.clone(), caption, sentence)
        }
        Binding::Media(key) => {
            let caption = match key {
                "play" => "Play / pause",
                "next" => "Next track",
                "previous" => "Previous track",
                "volume-up" => "Volume up",
                "volume-down" => "Volume down",
                _ => "Mute",
            };
            said(
                caption,
                caption,
                format!("Sends the {caption} media key to whatever app is playing."),
            )
        }
        Binding::Audio(c) => {
            let side = if c.input { "input" } else { "output" };
            match c.operation {
                Operation::Adjust(step) => same(
                    format!("Volume {step:+}"),
                    format!("Volume {step:+} on {} {side}.", c.name),
                ),
                Operation::ToggleMute => said(
                    format!("Mute {side}"),
                    format!("Mute {}", if c.input { "in" } else { "out" }),
                    format!("Mute or unmute {} {side}.", c.name),
                ),
            }
        }
        Binding::Plugin {
            name,
            live: false,
            args,
        } => said(
            format!("Plugin: {name}"),
            name,
            format!("Runs plugins/{name}/run{} on each press.", with(args)),
        ),
        Binding::Plugin {
            name,
            live: true,
            args,
        } => Described {
            caption: format!("Live plugin: {name}"),
            short: name.into(),
            sentences: vec![
                format!(
                    "Runs plugins/{name}/live{} while this page is shown.",
                    with(args)
                ),
                "The plugin draws this key's face at runtime and is told about presses.".into(),
            ],
        },
        Binding::Exec(args) => program(args),
    }
}

// The app an "open -a" action opens.
pub fn app(args: &[String]) -> Option<&str> {
    match args {
        [open, flag, app] if open == "/usr/bin/open" && flag == "-a" => Some(app),
        _ => None,
    }
}

fn program(args: &[String]) -> Described {
    if let Some(name) = shortcut::name(args) {
        return said(
            format!("Shortcut: {name}"),
            name,
            format!("Runs the shortcut “{name}” from the Shortcuts app."),
        );
    }
    if let Some(app) = app(args) {
        return said(app, app, format!("Opens the app {app}."));
    }
    match args {
        [osa, flag, script] if osa == "/usr/bin/osascript" && flag == "-e" => {
            if let Some(command) = script.strip_prefix("tell application \"Music\" to ") {
                let (caption, short, sentence) = match command {
                    "playpause" => ("Play / pause", "Play", "Plays or pauses Music."),
                    "next track" => ("Next track", "Next", "Skips to the next track in Music."),
                    "previous track" => {
                        ("Previous track", "Previous", "Goes back a track in Music.")
                    }
                    "set shuffle enabled to not (shuffle enabled)" => {
                        ("Shuffle", "Shuffle", "Turns shuffle on or off in Music.")
                    }
                    _ => ("Music", "Music", "Runs an AppleScript command for Music."),
                };
                return said(caption, short, sentence);
            }
            if let Some(keys) =
                script.strip_prefix("tell application \"System Events\" to key code ")
            {
                let (code, mods) = keys.split_once(" using ").unwrap_or((keys, ""));
                let flags = MODIFIERS
                    .iter()
                    .filter(|(m, _)| mods.contains(&format!("{m} down")))
                    .fold(0, |flags, (_, flag)| flags | flag);
                let (symbols, words) = chord(code, flags);
                let sentence = format!("Presses {words} ({symbols}) through System Events.");
                return said(symbols.clone(), symbols, sentence);
            }
            said("AppleScript", "AppleScript", "Runs an AppleScript.")
        }
        [exe, rest @ ..] => {
            let name = Path::new(exe)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let count = match rest.len() {
                0 => String::new(),
                1 => " with 1 argument".into(),
                n => format!(" with {n} arguments"),
            };
            let sentence = format!("Runs {name}{count}.");
            said(name.clone(), name, sentence)
        }
        [] => Described {
            caption: String::new(),
            short: String::new(),
            sentences: vec![],
        },
    }
}

// The binding a key describes. Every saved action parses; anything else reads as a
// plain program.
fn action(key: &Key) -> Binding<'_> {
    key.binding().unwrap_or(Binding::Exec(&key.args))
}

// The caption under a key in every state, and a shorter one for narrow keys.
pub fn names(key: &Key) -> (String, String) {
    let same = |s: &str| (s.to_owned(), s.to_owned());
    if key.invalid() {
        return same("Repair key");
    }
    if let Some(id) = key.missing_import() {
        let (name, short, _) = imported(id);
        return (name.into(), short.into());
    }
    if key.args.is_empty() {
        return same(if key.icon.is_some() {
            "Artwork"
        } else {
            "Empty"
        });
    }
    let described = describe(&action(key));
    (described.caption, described.short)
}

pub fn caption(key: &Key) -> String {
    names(key).0
}

pub fn summary(key: &Key) -> String {
    let action = if let Some(error) = &key.action_error {
        format!("Invalid action: {error}")
    } else if !key.args.is_empty() {
        key.args.join(" | ")
    } else if let Some(id) = &key.unsupported {
        let name = imported(id).0;
        format!("Needs replacement: {name} (imported). Press a to assign.")
    } else {
        "No action".to_owned()
    };
    match &key.icon_error {
        Some(error) => format!("Invalid icon: {error}; {action}"),
        None => action,
    }
}

const ASSIGN: &str =
    "Assign a command (a), app (o), shortcut (r) or plugin (a, then deck:plugin NAME).";

// A heading and plain sentences for the inspector; the first sentence also
// stands alone on narrow screens.
pub fn explain(key: &Key, n: usize) -> (&'static str, Vec<String>) {
    let kept = format!(
        "The original Elgato settings are kept in {}.",
        slot_name(n, "source.json")
    );
    if key.invalid() {
        return (
            "NEEDS REPAIR",
            vec![
                summary(key),
                "Fix it with a (command) or i (icon), or remove the broken part with d.".into(),
            ],
        );
    }
    if let Some(id) = key.missing_import() {
        let mut lines = vec![
            format!(
                "{} was imported from Elgato but cannot run here.",
                imported(id).0
            ),
            format!("Next: {}", ASSIGN.replacen("Assign", "assign", 1)),
        ];
        if key.source {
            lines.push(kept)
        }
        lines.push(format!("Elgato action: {id}"));
        return ("IMPORTED, INACTIVE", lines);
    }
    if key.args.is_empty() {
        let mut lines = vec![if key.icon.is_some() {
            "Shows its icon but does nothing when pressed.".into()
        } else {
            "Does nothing yet.".into()
        }];
        lines.push(ASSIGN.into());
        if key.source {
            lines.push(kept)
        }
        return ("NOT ASSIGNED", lines);
    }
    let binding = action(key);
    let mut lines = describe(&binding).sentences;
    if let Binding::Plugin { name, live, .. } = binding {
        lines.extend(installed(name, if live { "live" } else { "run" }));
    }
    ("WHAT IT DOES", lines)
}

fn installed(name: &str, entry: &str) -> Option<String> {
    let dir = plugin_dir(name)?;
    (!dir.join(entry).is_file())
        .then(|| format!("Not installed: {}/{entry} is missing.", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound(lines: &[&str]) -> Key {
        Key {
            args: lines.iter().map(|&s| s.to_owned()).collect(),
            ..Key::default()
        }
    }

    fn said(lines: &[&str]) -> String {
        explain(&bound(lines), 4).1.join(" ")
    }

    #[test]
    fn bindings_read_as_plain_words() {
        assert_eq!(
            said(&["/usr/bin/open", "-a", "Finder"]),
            "Opens the app Finder."
        );
        assert_eq!(
            said(&["/usr/bin/shortcuts", "run", "Lights off"]),
            "Runs the shortcut “Lights off” from the Shortcuts app."
        );
        assert_eq!(
            said(&["deck:key", "123", "control"]),
            "Presses Control + Left Arrow (⌃←) on this Mac."
        );
        assert_eq!(
            said(&["deck:key", "49", "shift", "command"]),
            "Presses Shift + Command + Space (⇧⌘Space) on this Mac."
        );
        assert_eq!(
            said(&[
                "deck:audio",
                "output",
                "USB:Speaker",
                "USB Speaker",
                "adjust",
                "4"
            ]),
            "Volume +4 on USB Speaker output."
        );
        assert_eq!(
            said(&["deck:audio", "input", "uid", "USB Mic", "mute"]),
            "Mute or unmute USB Mic input."
        );
        assert_eq!(
            said(&["deck:page", "page-02"]),
            "Shows Page 2 of this profile."
        );
        assert_eq!(
            said(&["deck:page", "."]),
            "Shows this profile's first page."
        );
        assert!(said(&["deck:folder", "folder-01"]).starts_with("Opens Folder 1; "));
        assert!(said(&["deck:back"]).starts_with("Returns to the page"));
        assert!(said(&["deck:blank"]).starts_with("Turns the deck's screen off"));
        let profile = said(&["deck:profile", "01234567-89ab-cdef-0123-456789abcdef"]);
        assert!(profile.starts_with("Shows another imported profile"));
        assert_eq!(
            said(&[
                "/usr/bin/osascript",
                "-e",
                "tell application \"Music\" to playpause"
            ]),
            "Plays or pauses Music."
        );
        assert_eq!(
            said(&["/bin/echo", "a", "b"]),
            "Runs echo with 2 arguments."
        );
    }

    #[test]
    fn plugins_say_what_runs_and_when() {
        let plugins = open_streamdeck::testing::TempDir::new("deck-describe");
        std::fs::create_dir(plugins.join("notify")).unwrap();
        std::fs::write(plugins.join("notify/run"), "").unwrap();
        // SAFETY: tests in this module are the only readers of this variable.
        unsafe { std::env::set_var("OPEN_STREAMDECK_PLUGINS", &*plugins) };
        let run = said(&["deck:plugin", "notify", "hello"]);
        let live = said(&["deck:live", "clock"]);
        assert_eq!(run, "Runs plugins/notify/run with hello on each press.");
        assert!(live.starts_with("Runs plugins/clock/live while this page is shown."));
        assert!(live.contains("draws this key's face") && live.contains("Not installed"));
        assert_eq!(
            caption(&bound(&["deck:live", "clock"])),
            "Live plugin: clock"
        );
        assert_eq!(
            caption(&bound(&["deck:plugin", "notify"])),
            "Plugin: notify"
        );
    }

    #[test]
    fn unassigned_keys_explain_the_next_step() {
        let (heading, lines) = explain(&Key::default(), 4);
        assert_eq!(heading, "NOT ASSIGNED");
        assert!(lines[1].contains("or plugin (a, then deck:plugin NAME)"));
        let kept = Key {
            source: true,
            ..Key::default()
        };
        assert!(
            explain(&kept, 4)
                .1
                .join(" ")
                .contains("kept in 04.source.json")
        );
    }
}
