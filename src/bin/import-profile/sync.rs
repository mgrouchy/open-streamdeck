use std::{
    collections::BTreeMap,
    env,
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
};

use open_streamdeck::layout::{REPORT, SOURCE_ID};

// The profile as it was before the latest sync. One generation is kept.
const BACKUP: &str = ".before-sync";

// (layout, slot) -> the Elgato position and action id an import recorded there.
fn origins(profile: &Path) -> BTreeMap<(String, String), String> {
    let mut found = BTreeMap::new();
    let mut layout = String::new();
    let report = fs::read_to_string(profile.join(REPORT)).unwrap_or_default();
    for line in report.lines() {
        if let Some((_, name)) = line
            .strip_prefix("Page ")
            .and_then(|l| l.split_once(" -> "))
        {
            layout = name.into();
        } else if let Some((slot, rest)) = line.split_once(" [")
            && slot.len() == 2
            && slot.bytes().all(|b| b.is_ascii_digit())
            && let Some((position, rest)) = rest.split_once("] ")
            && let Some((_, id)) = rest.split_once(": ")
        {
            let id = id.split([';', '|']).next().unwrap_or(id).trim_end();
            found.insert((layout.clone(), slot.into()), format!("{position} {id}"));
        }
    }
    found
}

fn layouts(profile: &Path) -> io::Result<Vec<String>> {
    let mut names = vec![".".to_string()];
    for entry in fs::read_dir(profile)? {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string()
            && !name.starts_with('.')
            && entry.file_type()?.is_dir()
        {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

// Elgato wins wherever it can express a key. A hand-made binding is carried only
// onto a slot that is provably unchanged: the same inactive Elgato key with the
// same settings, or a slot Elgato leaves empty.
fn carry(old: &Path, new: &Path, notes: &mut String) -> io::Result<()> {
    let (was, now) = (origins(old), origins(new));
    let fresh = layouts(new)?;
    for layout in layouts(old)? {
        if !fresh.contains(&layout) {
            writeln!(notes, "{layout}: no longer in Elgato; left in {BACKUP}").unwrap();
            continue;
        }
        let (from, to) = (old.join(&layout), new.join(&layout));
        for n in 1..=15 {
            let slot = format!("{n:02}");
            let file = |dir: &Path, part: &str| dir.join(format!("{slot}.{part}"));
            let Ok(mine) = fs::read(file(&from, "action")) else {
                continue;
            };
            let label = if layout == "." {
                slot.clone()
            } else {
                format!("{layout}/{slot}")
            };
            let key = (layout.clone(), slot.clone());
            match fs::read(file(&to, "action")) {
                Ok(theirs) if theirs == mine => {}
                Ok(_) => writeln!(
                    notes,
                    "{label}: now follows Elgato; your version is in {BACKUP}"
                )
                .unwrap(),
                Err(_) => {
                    let kept = fs::read(file(&from, "source.json")).ok();
                    let same = was.get(&key) == now.get(&key)
                        && (kept.is_none() || kept == fs::read(file(&to, "source.json")).ok());
                    if same {
                        fs::copy(file(&from, "action"), file(&to, "action"))?;
                        if file(&from, "jpg").is_file() {
                            fs::copy(file(&from, "jpg"), file(&to, "jpg"))?;
                        }
                        writeln!(notes, "{label}: kept your binding").unwrap();
                    } else {
                        writeln!(
                            notes,
                            "{label}: the Elgato key changed, so your binding was not kept; it is in {BACKUP}"
                        )
                        .unwrap();
                    }
                }
            }
        }
    }
    Ok(())
}

fn installed(profile: &Path) -> io::Result<PathBuf> {
    let id = fs::read_to_string(profile.join(SOURCE_ID)).map_err(|_| {
        io::Error::other("this profile does not record its Elgato source; pass SOURCE.sdProfile")
    })?;
    let home = env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
    let dir = Path::new(&home).join("Library/Application Support/com.elgato.StreamDeck/ProfilesV3");
    let wanted = format!("{}.sdProfile", id.trim());
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(&wanted))
        {
            return Ok(entry.path());
        }
    }
    Err(io::Error::other(format!(
        "{wanted} is not in {}",
        dir.display()
    )))
}

pub fn sync(profile: &Path, source: Option<&Path>) -> io::Result<String> {
    let profile = profile.canonicalize()?;
    if !profile.join(REPORT).is_file() {
        return Err(io::Error::other("not an imported profile"));
    }
    let source = match source {
        Some(path) => path.to_path_buf(),
        None => installed(&profile)?,
    };
    let name = profile
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("profile needs a plain name"))?;
    let fresh = profile.with_file_name(format!(".{name}.sync"));
    let mut text = super::import(&source, &fresh)
        .map_err(|e| io::Error::new(e.kind(), format!("{e} ({})", fresh.display())))?;
    let finish = || {
        let id = |dir: &Path| fs::read_to_string(dir.join(SOURCE_ID)).ok();
        if let (Some(a), Some(b)) = (id(&profile), id(&fresh))
            && a != b
        {
            return Err(io::Error::other(
                "this profile was imported from a different Elgato profile",
            ));
        }
        let mut notes = String::new();
        carry(&profile, &fresh, &mut notes)?;
        if notes.is_empty() {
            notes.push_str("No hand-made bindings to carry over.\n");
        }
        let notes = format!("\nSync:\n{notes}");
        fs::OpenOptions::new()
            .append(true)
            .open(fresh.join(REPORT))
            .and_then(|mut report| io::Write::write_all(&mut report, notes.as_bytes()))?;
        match fs::remove_dir_all(profile.join(BACKUP)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        // The fresh import is still hidden here, so undoing this rename restores everything.
        fs::rename(&profile, fresh.join(BACKUP))?;
        if let Err(e) = fs::rename(&fresh, &profile) {
            fs::rename(fresh.join(BACKUP), &profile)?;
            return Err(e);
        }
        Ok(notes)
    };
    match finish() {
        Ok(notes) => {
            text.push_str(&notes);
            Ok(text)
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&fresh);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_follows_elgato_and_keeps_bindings_on_unchanged_slots() {
        let root = env::temp_dir().join(format!("import-sync-{}", std::process::id()));
        let source = root.join("01234567-89AB-CDEF-0123-456789ABCDEF.sdProfile");
        fs::create_dir_all(source.join("Profiles/ABC")).unwrap();
        fs::write(
            source.join("manifest.json"),
            r#"{"Device":{"Model":"20GBA9901","UUID":"local"},"Pages":{"Current":"abc","Pages":["abc"]}}"#,
        )
        .unwrap();
        let page = |keys: &str| {
            fs::write(
                source.join("Profiles/ABC/manifest.json"),
                format!(r#"{{"Controllers":[{{"Type":"Keypad","Actions":{{{keys}}}}}]}}"#),
            )
            .unwrap()
        };
        let music = r#""0,1":{"UUID":"com.elgato.applemusic.next"}"#;
        page(&format!(
            r#""0,0":{{"UUID":"plugin.one"}},"4,0":{{"UUID":"plugin.two"}},{music}"#
        ));
        let dest = root.join("deck");
        super::super::import(&source, &dest).unwrap();
        let theirs = fs::read_to_string(dest.join("06.action")).unwrap();
        for (slot, action) in [("01", "a"), ("03", "b"), ("05", "c"), ("06", "d")] {
            fs::write(
                dest.join(format!("{slot}.action")),
                format!("/bin/{action}\n"),
            )
            .unwrap();
        }
        fs::write(dest.join("01.jpg"), "mine").unwrap();
        page(&format!(
            r#""0,0":{{"UUID":"plugin.one"}},"4,0":{{"UUID":"plugin.three"}},"3,0":{{"UUID":"plugin.one"}},{music}"#
        ));

        let text = sync(&dest, Some(&source)).unwrap();
        let read = |file: &str| fs::read_to_string(dest.join(file)).ok();
        assert_eq!(read("01.action").as_deref(), Some("/bin/a\n"), "{text}");
        assert_eq!(read("01.jpg").as_deref(), Some("mine"));
        assert_eq!(read("03.action").as_deref(), Some("/bin/b\n"));
        assert_eq!(read("05.action"), None);
        assert!(read("05.source.json").unwrap().contains("plugin.three"));
        assert!(read("04.source.json").is_some());
        assert_eq!(read("06.action"), Some(theirs));
        assert_eq!(read(".before-sync/06.action").as_deref(), Some("/bin/d\n"));
        for line in [
            "01: kept your binding",
            "03: kept your binding",
            "05: the Elgato key changed",
            "06: now follows Elgato",
        ] {
            assert!(read(REPORT).unwrap().contains(line), "{line}\n{text}");
        }

        // A key the user later removes in Elgato stays removed, and only one backup is kept.
        page(music);
        sync(&dest, Some(&source)).unwrap();
        assert_eq!(read("01.action"), None);
        assert_eq!(read("03.action").as_deref(), Some("/bin/b\n"));
        assert!(dest.join(".before-sync/01.action").is_file());
        assert!(!dest.join(".before-sync/.before-sync").exists());
        assert!(!root.join(".deck.sync").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
