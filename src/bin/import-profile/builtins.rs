use super::{Manifest, Mapping};
use open_streamdeck::layout::plugin_dir;

// The Keynote plugin's own Action.scpt commands, one literal script line per argument.
fn keynote(id: &str) -> Option<String> {
    let jump = |slide| {
        format!(
            "tell application \"Keynote\" to tell front document to set the current slide to the {slide} slide whose skipped is false"
        )
    };
    let lines = match id.strip_prefix("com.elgato.keynote.")? {
        "next" => vec!["tell application \"Keynote\" to show next".to_owned()],
        "prev" => vec!["tell application \"Keynote\" to show previous".to_owned()],
        "first" => vec![jump("first")],
        "last" => vec![jump("last")],
        "play" => [
            "tell application \"Keynote\"",
            "activate",
            "if playing then",
            "stop the front document",
            "else",
            "start the front document",
            "end if",
            "end tell",
        ]
        .map(str::to_owned)
        .to_vec(),
        _ => return None,
    };
    let mut text = String::from("/usr/bin/osascript\n");
    for line in lines {
        text += &format!("-e\n{line}\n");
    }
    Some(text)
}

// Soundboard: play the saved file once at the saved volume. Fades and stop modes are dropped.
fn sound(page: &Manifest, key: &str) -> Option<Mapping> {
    let path = page.setting(key, "path", "string")?;
    let volume: u8 = page
        .setting(key, "volume", "integer")?
        .parse()
        .ok()
        .filter(|v| *v <= 100)?;
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return None;
    }
    let definition = format!(
        "/usr/bin/afplay\n-v\n{}.{:02}\n{path}\n",
        volume / 100,
        volume % 100
    );
    Some(Mapping::launching(definition, &path))
}

// Kolaborate's Meet and Zoom keys, run by the repository's meeting plugin. Only mapped
// when that plugin is installed, because check refuses a profile that names a missing one.
fn meeting(page: &Manifest, key: &str, id: &str, installed: bool) -> Option<Mapping> {
    let (verb, icon) = match id.strip_prefix("com.kolaborate.meeting-controls.")? {
        "microphone" => ("mic", "microphone/toggleMicrophone"),
        "camera" => ("camera", "camera/toggleCamera"),
        "hand" => ("hand", "hand/raiseHand"),
        "leave" => ("leave", "leave/leaveCall"),
        _ => return None,
    };
    let settings = page.field(&format!("{key}.Settings"), "dictionary");
    if !installed || settings.is_some_and(|keys| !keys.is_empty()) {
        return None;
    }
    Some(Mapping {
        icon: Some(format!(
            "com.kolaborate.meeting-controls.sdPlugin/imgs/actions/{icon}.svg"
        )),
        ..Mapping::plain(format!("deck:plugin\nmeeting\n{verb}\n"))
    })
}

pub(super) fn mapping(page: &Manifest, key: &str, id: &str) -> Option<Mapping> {
    if id == "com.elgato.streamdeck.soundboard.playaudio" {
        return sound(page, key);
    }
    if id.starts_with("com.kolaborate.meeting-controls.") {
        let installed = plugin_dir("meeting").is_some_and(|dir| dir.join("run").is_file());
        return meeting(page, key, id, installed);
    }
    if let Some(script) = keynote(id) {
        return Some(Mapping::plain(script));
    }
    if !matches!(
        id,
        "com.elgato.streamdeck.system.open" | "com.elgato.streamdeck.system.website"
    ) {
        return None;
    }
    let keys = page.field(&format!("{key}.Settings"), "dictionary")?;
    let mut keys: Vec<_> = keys.split('\n').collect();
    keys.sort_unstable();
    let setting = |name, kind| page.setting(key, name, kind);
    let path = setting("path", "string")?;
    match (id, keys.as_slice()) {
        ("com.elgato.streamdeck.system.open", ["path"]) => {
            let path = open_path(&path)?;
            Some(Mapping::launching(format!("/usr/bin/open\n{path}\n"), path))
        }
        (
            "com.elgato.streamdeck.system.website",
            ["openInBrowser", "path"] | ["browser", "openInBrowser", "path"],
        ) => {
            if setting("openInBrowser", "bool")? != "true"
                || (keys[0] == "browser" && !setting("browser", "string")?.is_empty())
                || !website(&path)
            {
                return None;
            }
            Some(Mapping::launching(
                format!("/usr/bin/open\n-u\n{path}\n"),
                &path,
            ))
        }
        _ => None,
    }
}

fn open_path(raw: &str) -> Option<&str> {
    let path = if let Some(quoted) = raw.strip_prefix('"') {
        let path = quoted.strip_suffix('"')?;
        if path.contains(['"', '\\', '`', '$']) || path.chars().any(char::is_control) {
            return None;
        }
        path
    } else {
        // Do not try to interpret a command line or expand shell syntax.
        if !raw
            .chars()
            .all(|c| c.is_alphanumeric() || "/-._".contains(c))
        {
            return None;
        }
        raw
    };
    (path.starts_with('/') && !path.starts_with("//")).then_some(path)
}

fn website(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    // Limit authority to a simple hostname (no credentials, port or IPv6).
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && rest.bytes().enumerate().all(|(i, b)| match b {
            b'%' => rest
                .as_bytes()
                .get(i + 1..i + 3)
                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)),
            _ => b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=".contains(&b),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_streamdeck::testing::TempDir;
    use std::{fs, io::Write as _};

    fn definition(page: &Manifest, key: &str, id: &str) -> Option<String> {
        mapping(page, key, id).map(|m| m.definition)
    }

    fn launches(page: &Manifest, key: &str, id: &str) -> Option<String> {
        mapping(page, key, id)?.launches
    }

    #[test]
    fn meeting_keys_map_only_when_the_plugin_is_installed() {
        let (_dir, page) = fixture(
            "meeting",
            r#"{"mic":{"Settings":{}},"bare":{},"set":{"Settings":{"x":1}},"react":{"Settings":{"reaction":"laugh"}}}"#,
        );
        let id = |name: &str| format!("com.kolaborate.meeting-controls.{name}");
        let m = meeting(&page, "mic", &id("microphone"), true).unwrap();
        assert_eq!(m.definition, "deck:plugin\nmeeting\nmic\n");
        assert!(open_streamdeck::layout::arguments(&m.definition).is_ok());
        assert_eq!(
            m.icon.as_deref(),
            Some(
                "com.kolaborate.meeting-controls.sdPlugin/imgs/actions/microphone/toggleMicrophone.svg"
            )
        );
        let verb = |key, name: &str| meeting(&page, key, &id(name), true).map(|m| m.definition);
        assert_eq!(
            verb("bare", "leave").as_deref(),
            Some("deck:plugin\nmeeting\nleave\n")
        );
        assert_eq!(verb("set", "camera"), None);
        assert_eq!(verb("react", "reaction"), None);
        assert!(meeting(&page, "mic", &id("microphone"), false).is_none());
    }

    fn fixture(name: &str, json: &str) -> (TempDir, Manifest) {
        let dir = TempDir::new(&format!("builtins-{name}"));
        let path = dir.join("manifest.json");
        let mut file = fs::File::create_new(&path).unwrap();
        file.write_all(json.as_bytes()).unwrap();
        (dir, Manifest::at(path))
    }

    #[test]
    fn keynote_and_soundboard_become_literal_commands_and_unmapped_keys_keep_their_source() {
        let (_dir, page) = fixture(
            "plugins",
            r#"{
            "sound":{"Settings":{"path":"/tmp/dun dun.mp3","volume":50,"actionType":1}},
            "loud":{"Settings":{"path":"/tmp/a.mp3","volume":100}},
            "relative":{"Settings":{"path":"a.mp3","volume":50}},
            "plugin":{"UUID":"com.example.plugin","Settings":{"token":"secret","n":3}}
        }"#,
        );
        let id = "com.elgato.streamdeck.soundboard.playaudio";
        assert_eq!(
            definition(&page, "sound", id).unwrap(),
            "/usr/bin/afplay\n-v\n0.50\n/tmp/dun dun.mp3\n"
        );
        assert_eq!(
            launches(&page, "sound", id).as_deref(),
            Some("/tmp/dun dun.mp3")
        );
        assert!(definition(&page, "loud", id).unwrap().contains("\n1.00\n"));
        assert_eq!(definition(&page, "relative", id), None);
        for action in ["play", "next", "prev", "first", "last"] {
            let text = definition(&page, "sound", &format!("com.elgato.keynote.{action}")).unwrap();
            let args = open_streamdeck::layout::arguments(&text).unwrap();
            assert_eq!(args[0], "/usr/bin/osascript");
            assert!(
                args[1..]
                    .chunks(2)
                    .all(|pair| pair[0] == "-e" && pair.len() == 2)
            );
        }
        assert_eq!(launches(&page, "sound", "com.elgato.keynote.next"), None);
        assert_eq!(definition(&page, "sound", "com.elgato.keynote.quit"), None);
        let kept = page.file.with_extension("source.json");
        page.keep_source("plugin", &kept);
        let text = fs::read_to_string(&kept).unwrap();
        assert!(text.contains("com.example.plugin") && text.contains("secret"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&kept).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn system_open_emits_one_literal_path() {
        let (_dir, page) = fixture(
            "open",
            r#"{
            "app":{"Settings":{"path":"\"/Applications/Elgato Stream Deck.app\""}},
            "folder":{"Settings":{"path":"/Library"}},
            "file":{"Settings":{"path":"\"/tmp/Research & design; notes.pdf\""}},
            "relative":{"Settings":{"path":"Notes.app"}},
            "command":{"Settings":{"path":"\"/Applications/Notes.app\" --args \"test\""}},
            "multiline":{"Settings":{"path":"\"/tmp/file\n--args\""}},
            "extra":{"Settings":{"path":"/Library","args":"-a"}},
            "type":{"Settings":{"path":123}}
        }"#,
        );
        let id = "com.elgato.streamdeck.system.open";
        for (key, path) in [
            ("app", "/Applications/Elgato Stream Deck.app"),
            ("folder", "/Library"),
            ("file", "/tmp/Research & design; notes.pdf"),
        ] {
            let text = definition(&page, key, id).unwrap();
            assert_eq!(
                open_streamdeck::layout::arguments(&text).unwrap(),
                ["/usr/bin/open", path]
            );
            assert_eq!(launches(&page, key, id).as_deref(), Some(path));
        }
        for key in ["relative", "command", "multiline", "extra", "type"] {
            assert_eq!(definition(&page, key, id), None, "{key}");
        }
        for id in [
            "com.elgato.streamdeck.system.openapp",
            "com.elgato.streamdeck.system.text",
        ] {
            assert_eq!(definition(&page, "app", id), None);
        }
    }

    #[test]
    fn system_website_requires_default_browser_and_explicit_http_url() {
        let (_dir, page) = fixture(
            "website",
            r#"{
            "mini":{"Settings":{"openInBrowser":true,"path":"http://twitch.tv"}},
            "xl":{"Settings":{"path":"https://youtu.be/video?a=1&b=x%20y","browser":"","openInBrowser":true}},
            "bare":{"Settings":{"path":"Discord.com","openInBrowser":true}},
            "file":{"Settings":{"path":"file:///etc/hosts","openInBrowser":true}},
            "nohost":{"Settings":{"path":"https:///","openInBrowser":true}},
            "newline":{"Settings":{"path":"https://example.com/\r--args","openInBrowser":true}},
            "browser":{"Settings":{"path":"https://example.com","openInBrowser":true,"browser":"Safari"}},
            "background":{"Settings":{"path":"https://example.com","openInBrowser":false}},
            "wrong":{"Settings":{"path":"https://example.com","openInBrowser":"true"}},
            "wrongBrowser":{"Settings":{"path":"https://example.com","openInBrowser":true,"browser":false}},
            "missing":{"Settings":{"path":"https://example.com"}},
            "extra":{"Settings":{"path":"https://example.com","openInBrowser":true,"mode":0}}
        }"#,
        );
        let id = "com.elgato.streamdeck.system.website";
        for (key, url) in [
            ("mini", "http://twitch.tv"),
            ("xl", "https://youtu.be/video?a=1&b=x%20y"),
        ] {
            let text = definition(&page, key, id).unwrap();
            assert_eq!(
                open_streamdeck::layout::arguments(&text).unwrap(),
                ["/usr/bin/open", "-u", url]
            );
            assert_eq!(launches(&page, key, id).as_deref(), Some(url));
        }
        for key in [
            "bare",
            "file",
            "nohost",
            "newline",
            "browser",
            "background",
            "wrong",
            "wrongBrowser",
            "missing",
            "extra",
        ] {
            assert_eq!(definition(&page, key, id), None, "{key}");
        }
    }
}
