use super::Manifest;

pub(super) fn definition(page: &Manifest, key: &str, id: &str) -> Option<String> {
    if !matches!(
        id,
        "com.elgato.streamdeck.system.open" | "com.elgato.streamdeck.system.website"
    ) {
        return None;
    }
    let settings = format!("{key}.Settings");
    let keys = page.field(&settings, "dictionary")?;
    let mut keys: Vec<_> = keys.split('\n').collect();
    keys.sort_unstable();
    let field = |name, kind| page.field(&format!("{settings}.{name}"), kind);
    let path = field("path", "string")?;
    match (id, keys.as_slice()) {
        ("com.elgato.streamdeck.system.open", ["path"]) => {
            let path = open_path(&path)?;
            Some(format!("/usr/bin/open\n{path}\n"))
        }
        (
            "com.elgato.streamdeck.system.website",
            ["openInBrowser", "path"] | ["browser", "openInBrowser", "path"],
        ) => {
            if field("openInBrowser", "bool")? != "true"
                || (keys[0] == "browser" && !field("browser", "string")?.is_empty())
                || !website(&path)
            {
                return None;
            }
            Some(format!("/usr/bin/open\n-u\n{path}\n"))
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
    use std::{fs, io::Write as _};

    fn fixture(name: &str, json: &str) -> Manifest {
        let path =
            std::env::temp_dir().join(format!("builtins-{name}-{}.json", std::process::id()));
        let mut file = fs::File::create_new(&path).unwrap();
        file.write_all(json.as_bytes()).unwrap();
        Manifest::at(path)
    }

    #[test]
    fn system_open_emits_one_literal_path() {
        let page = fixture(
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
        fs::remove_file(page.file).unwrap();
    }

    #[test]
    fn system_website_requires_default_browser_and_explicit_http_url() {
        let page = fixture(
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
        fs::remove_file(page.file).unwrap();
    }
}
