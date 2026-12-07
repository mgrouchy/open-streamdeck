use super::{
    library::child_label,
    model::{Key, chord, imported_name},
    shortcut,
};
use open_streamdeck::{
    audio::{Control, Operation},
    layout::plugin_dir,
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

pub fn key_symbol(code: &str) -> Option<&'static str> {
    KEY_NAMES.iter().find(|k| k.0 == code).map(|k| k.1)
}

// "Control + Left Arrow", in the order macOS menus list modifiers.
fn chord_words(code: &str, held: impl Fn(&str) -> bool) -> String {
    let mut words: Vec<String> = ["control", "option", "shift", "command"]
        .into_iter()
        .filter(|m| held(m))
        .map(|m| m[..1].to_uppercase() + &m[1..])
        .collect();
    words.push(match KEY_NAMES.iter().find(|k| k.0 == code) {
        Some(k) => k.2.into(),
        None => format!("key code {code}"),
    });
    words.join(" + ")
}

const ASSIGN: &str =
    "Assign a command (a), app (o), shortcut (r) or plugin (a, then deck:plugin NAME).";

// A heading and plain sentences for the inspector; the first sentence also
// stands alone on narrow screens.
pub fn explain(key: &Key, n: usize) -> (&'static str, Vec<String>) {
    let kept = format!("The original Elgato settings are kept in {n:02}.source.json.");
    if key.invalid() {
        return (
            "NEEDS REPAIR",
            vec![
                key.summary(),
                "Fix it with a (command) or i (icon), or remove the broken part with d.".into(),
            ],
        );
    }
    if let Some(id) = key.missing_import() {
        let mut lines = vec![
            format!(
                "{} was imported from Elgato but cannot run here.",
                imported_name(id)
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
    ("WHAT IT DOES", action(&key.args))
}

fn plugin(name: &str, entry: &str) -> Option<String> {
    let dir = plugin_dir(name)?;
    (!dir.join(entry).is_file())
        .then(|| format!("Not installed: {}/{entry} is missing.", dir.display()))
}

fn action(args: &[String]) -> Vec<String> {
    if let Some(name) = shortcut::name(args) {
        return vec![format!(
            "Runs the shortcut “{name}” from the Shortcuts app."
        )];
    }
    let one = |s: String| vec![s];
    match args {
        [cmd] if cmd == "deck:blank" => {
            one("Turns the deck's screen off until the next key press.".into())
        }
        [cmd] if cmd == "deck:back" => one("Returns to the page that opened this one.".into()),
        [cmd, _] if cmd == "deck:profile" => {
            one("Shows another imported profile on the deck.".into())
        }
        [cmd, target] if cmd == "deck:page" && target == "." => {
            one("Shows this profile's first page.".into())
        }
        [cmd, target] if cmd == "deck:page" => one(format!(
            "Shows {} of this profile.",
            child_label(target).unwrap_or_else(|| target.clone())
        )),
        [cmd, target] if cmd == "deck:folder" => one(format!(
            "Opens {}; its Back key returns here.",
            child_label(target).unwrap_or_else(|| target.clone())
        )),
        [cmd, code, mods @ ..] if cmd == "deck:key" => one(format!(
            "Presses {} ({}) on this Mac.",
            chord_words(code, |m| mods.iter().any(|x| x == m)),
            chord(code, |m| mods.iter().any(|x| x == m))
        )),
        [cmd, rest @ ..] if cmd == "deck:audio" => {
            let Some(c) = Control::parse(rest) else {
                return one("Audio control".into());
            };
            let side = if c.input { "input" } else { "output" };
            one(match c.operation {
                Operation::Adjust(step) => format!("Volume {step:+} on {} {side}.", c.name),
                Operation::ToggleMute => format!("Mute or unmute {} {side}.", c.name),
            })
        }
        [cmd, name, rest @ ..] if cmd == "deck:plugin" => {
            let mut lines = vec![format!(
                "Runs plugins/{name}/run{} on each press.",
                with(rest)
            )];
            lines.extend(plugin(name, "run"));
            lines
        }
        [cmd, name, rest @ ..] if cmd == "deck:live" => {
            let mut lines = vec![
                format!(
                    "Runs plugins/{name}/live{} while this page is shown.",
                    with(rest)
                ),
                "The plugin draws this key's face at runtime and is told about presses.".into(),
            ];
            lines.extend(plugin(name, "live"));
            lines
        }
        [open, flag, app] if open == "/usr/bin/open" && flag == "-a" => {
            one(format!("Opens the app {app}."))
        }
        [osa, flag, script] if osa == "/usr/bin/osascript" && flag == "-e" => {
            if let Some(command) = script.strip_prefix("tell application \"Music\" to ") {
                return one(match command {
                    "playpause" => "Plays or pauses Music.",
                    "next track" => "Skips to the next track in Music.",
                    "previous track" => "Goes back a track in Music.",
                    "set shuffle enabled to not (shuffle enabled)" => {
                        "Turns shuffle on or off in Music."
                    }
                    _ => "Runs an AppleScript command for Music.",
                }
                .into());
            }
            if let Some(keys) =
                script.strip_prefix("tell application \"System Events\" to key code ")
            {
                let (code, mods) = keys.split_once(" using ").unwrap_or((keys, ""));
                let held = |m: &str| mods.contains(&format!("{m} down"));
                return one(format!(
                    "Presses {} ({}) through System Events.",
                    chord_words(code, held),
                    chord(code, held)
                ));
            }
            one("Runs an AppleScript.".into())
        }
        [exe, rest @ ..] => {
            let name = Path::new(exe)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            let count = match rest.len() {
                0 => String::new(),
                1 => " with 1 argument".into(),
                n => format!(" with {n} arguments"),
            };
            one(format!("Runs {name}{count}."))
        }
        [] => vec![],
    }
}

fn with(args: &[String]) -> String {
    match args {
        [] => String::new(),
        _ => format!(" with {}", args.join(" ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound(lines: &[&str]) -> Key {
        let mut key = Key::default();
        key.args = lines.iter().map(|&s| s.to_owned()).collect();
        key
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
                "AppleUSBAudioEngine:CalDigit,Inc.:CalDigit TS4 Audio - Rear:3111400:1",
                "CalDigit TS4 Audio - Rear",
                "adjust",
                "4"
            ]),
            "Volume +4 on CalDigit TS4 Audio - Rear output."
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
        assert!(said(&["deck:profile", "x"]).starts_with("Shows another imported profile"));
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
        let plugins = std::env::temp_dir().join(format!("deck-describe-{}", std::process::id()));
        std::fs::create_dir_all(plugins.join("notify")).unwrap();
        std::fs::write(plugins.join("notify/run"), "").unwrap();
        // SAFETY: tests in this module are the only readers of this variable.
        unsafe { std::env::set_var("OPEN_STREAMDECK_PLUGINS", &plugins) };
        let run = said(&["deck:plugin", "notify", "hello"]);
        let live = said(&["deck:live", "clock"]);
        std::fs::remove_dir_all(&plugins).unwrap();
        assert_eq!(run, "Runs plugins/notify/run with hello on each press.");
        assert!(live.starts_with("Runs plugins/clock/live while this page is shown."));
        assert!(live.contains("draws this key's face") && live.contains("Not installed"));
        assert_eq!(
            bound(&["deck:live", "clock"]).caption(),
            "Live plugin: clock"
        );
        assert_eq!(
            bound(&["deck:plugin", "notify"]).caption(),
            "Plugin: notify"
        );
    }

    #[test]
    fn unassigned_keys_explain_the_next_step() {
        let (heading, lines) = explain(&Key::default(), 4);
        assert_eq!(heading, "NOT ASSIGNED");
        assert!(lines[1].contains("or plugin (a, then deck:plugin NAME)"));
        let mut kept = Key::default();
        kept.source = true;
        assert!(
            explain(&kept, 4)
                .1
                .join(" ")
                .contains("kept in 04.source.json")
        );
    }
}
