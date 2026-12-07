use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use open_streamdeck::layout::{PAGE_ID, REPORT, SOURCE_ID, arguments};

// The profile as it was before the latest sync. One generation is kept.
const BACKUP: &str = ".before-sync";

type Rows = BTreeMap<String, String>;

// Layout -> slot -> the Elgato position and action id an import recorded there.
fn origins(profile: &Path) -> BTreeMap<String, Rows> {
    let mut found: BTreeMap<String, Rows> = BTreeMap::new();
    let mut layout = String::new();
    let report = fs::read_to_string(profile.join(REPORT)).unwrap_or_default();
    for line in report.lines() {
        if line == "Sync:" {
            break;
        }
        if let Some((_, name)) = line
            .strip_prefix("Page ")
            .and_then(|l| l.split_once(" -> "))
        {
            layout = name.into();
            found.entry(layout.clone()).or_default();
        } else if let Some((slot, rest)) = line.split_once(" [")
            && slot.len() == 2
            && slot.bytes().all(|b| b.is_ascii_digit())
            && let Some((position, rest)) = rest.split_once("] ")
            && let Some((_, id)) = rest.split_once(": ")
        {
            let id = id.split([';', '|']).next().unwrap_or(id).trim_end();
            found
                .entry(layout.clone())
                .or_default()
                .insert(slot.into(), format!("{position} {id}"));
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

fn marker(dir: &Path, name: &str) -> Option<String> {
    fs::read_to_string(dir.join(name))
        .ok()
        .map(|id| id.trim().to_ascii_lowercase())
}

// Only a key's settings identify it. The saved definition also holds the plugin's
// version and the key's current state, which change without the user touching it.
fn settings(file: &Path) -> Option<Vec<u8>> {
    if !file.is_file() {
        return None;
    }
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", "Settings", "json", "-o", "-"])
        .arg(file)
        .output()
        .ok()?;
    Some(if out.status.success() {
        out.stdout
    } else {
        Vec::new()
    })
}

// A page or folder binding names a layout directory, and those names can change.
fn renamed(action: &str, names: &BTreeMap<String, String>) -> Option<String> {
    match arguments(action).ok()?.as_slice() {
        [cmd, target] if matches!(cmd.as_str(), "deck:page" | "deck:folder") => {
            Some(format!("{cmd}\n{}\n", names.get(target)?))
        }
        _ => Some(action.into()),
    }
}

// Elgato wins wherever it can express a key. A hand-made binding is carried only
// onto a slot that is provably unchanged: the same Elgato page, and either the
// same inactive key with the same settings or a slot Elgato leaves empty.
fn carry(old: &Path, new: &Path, notes: &mut String) -> io::Result<()> {
    let (was, now) = (origins(old), origins(new));
    let fresh = layouts(new)?;
    let mut names = BTreeMap::new();
    let mut own = Vec::new();
    for layout in layouts(old)? {
        let id = marker(&old.join(&layout), PAGE_ID);
        let target = match &id {
            Some(id) => fresh
                .iter()
                .find(|name| marker(&new.join(name), PAGE_ID).as_ref() == Some(id)),
            // An import from before pages were identified: the same name counts
            // only when every key on the page is unchanged.
            None if was.contains_key(&layout) => fresh
                .iter()
                .find(|name| **name == layout && was.get(&layout) == now.get(&layout)),
            None => {
                own.push(layout.clone());
                None
            }
        };
        if let Some(target) = target {
            names.insert(layout, target.clone());
        } else if id.is_some() || was.contains_key(&layout) {
            writeln!(
                notes,
                "{layout}: this page could not be matched in Elgato; its keys are in {BACKUP}"
            )
            .unwrap();
        }
    }
    // Layouts made here, not in Elgato, come along whole when their name is free.
    for layout in own {
        if fresh.contains(&layout) {
            writeln!(
                notes,
                "{layout}: Elgato now uses this name; your layout is in {BACKUP}"
            )
            .unwrap();
            continue;
        }
        fs::create_dir(new.join(&layout))?;
        names.insert(layout.clone(), layout);
    }
    for (layout, target) in &names {
        let (from, to) = (old.join(layout), new.join(target));
        let empty = Rows::new();
        let (before, after) = (
            was.get(layout).unwrap_or(&empty),
            now.get(target).unwrap_or(&empty),
        );
        for n in 1..=15 {
            let slot = format!("{n:02}");
            let file = |dir: &Path, part: &str| dir.join(format!("{slot}.{part}"));
            let Ok(mine) = fs::read_to_string(file(&from, "action")) else {
                continue;
            };
            let label = if layout == "." {
                slot.clone()
            } else {
                format!("{layout}/{slot}")
            };
            if let Ok(theirs) = fs::read_to_string(file(&to, "action")) {
                if theirs != mine && renamed(&mine, &names).as_ref() != Some(&theirs) {
                    writeln!(
                        notes,
                        "{label}: now follows Elgato; your version is in {BACKUP}"
                    )
                    .unwrap();
                }
                continue;
            }
            let same = before.get(&slot) == after.get(&slot)
                && match settings(&file(&to, "source.json")) {
                    None => true,
                    // Imports from before settings were kept have nothing to compare.
                    theirs => match settings(&file(&from, "source.json")) {
                        None => marker(&from, PAGE_ID).is_none(),
                        mine => mine == theirs,
                    },
                };
            match renamed(&mine, &names).filter(|_| same) {
                Some(action) => {
                    fs::write(file(&to, "action"), action)?;
                    if file(&from, "jpg").is_file() {
                        fs::copy(file(&from, "jpg"), file(&to, "jpg"))?;
                    }
                    let place = if layout == target {
                        String::new()
                    } else {
                        format!(" (now in {target})")
                    };
                    writeln!(notes, "{label}: kept your binding{place}").unwrap();
                }
                None if same => writeln!(
                    notes,
                    "{label}: its target page is gone, so your binding was not kept; it is in {BACKUP}"
                )
                .unwrap(),
                None => writeln!(
                    notes,
                    "{label}: the Elgato key changed, so your binding was not kept; it is in {BACKUP}"
                )
                .unwrap(),
            }
        }
    }
    Ok(())
}

fn installed(profile: &Path) -> io::Result<PathBuf> {
    let id = marker(profile, SOURCE_ID).ok_or_else(|| {
        io::Error::other("this profile does not record its Elgato source; pass SOURCE.sdProfile")
    })?;
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
    let dir = Path::new(&home).join("Library/Application Support/com.elgato.StreamDeck/ProfilesV3");
    let wanted = format!("{id}.sdProfile");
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
    let name = profile
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("profile needs a plain name"))?;
    let library = profile
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let profile = library.join(name);
    let fresh = library.join(format!(".{name}.sync"));
    // A sync stopped between its two renames left the profile inside its work directory.
    if !profile.exists() && fresh.join(BACKUP).is_dir() {
        fs::rename(fresh.join(BACKUP), &profile)?;
    }
    if !fs::symlink_metadata(&profile)?.is_dir() || !profile.join(REPORT).is_file() {
        return Err(io::Error::other("not an imported profile"));
    }
    if fresh.join(BACKUP).exists() {
        return Err(io::Error::other(format!(
            "{} holds an earlier copy of this profile; move it away first",
            fresh.join(BACKUP).display()
        )));
    }
    match fs::remove_dir_all(&fresh) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let source = match source {
        Some(path) => path.to_path_buf(),
        None => installed(&profile)?,
    };
    let mut text = super::import(&source, &fresh)?;
    let prepare = || {
        let (mine, theirs) = (marker(&profile, SOURCE_ID), marker(&fresh, SOURCE_ID));
        if mine.is_some() && mine != theirs {
            return Err(io::Error::other(
                "the source is not the Elgato profile this one was imported from",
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
        Ok(notes)
    };
    let notes = match prepare() {
        Ok(notes) => notes,
        Err(e) => {
            // Nothing of the user's is in the work directory yet.
            let _ = fs::remove_dir_all(&fresh);
            return Err(e);
        }
    };
    fs::rename(&profile, fresh.join(BACKUP))?;
    if let Err(e) = fs::rename(&fresh, &profile) {
        // Put the profile back. If that fails too it stays where it is, untouched,
        // and the next sync moves it back.
        return Err(match fs::rename(fresh.join(BACKUP), &profile) {
            Ok(()) => e,
            Err(_) => io::Error::new(
                e.kind(),
                format!("{e}; your profile is at {}", fresh.join(BACKUP).display()),
            ),
        });
    }
    // Only now is the backup from the sync before this one no longer needed.
    let _ = fs::remove_dir_all(profile.join(BACKUP).join(BACKUP));
    text.push_str(&notes);
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        root: PathBuf,
        source: PathBuf,
        dest: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("sync-{name}-{}", std::process::id()));
            let source = root.join("01234567-89AB-CDEF-0123-456789ABCDEF.sdProfile");
            fs::create_dir_all(source.join("Profiles")).unwrap();
            let dest = root.join("deck");
            Self { root, source, dest }
        }

        fn pages(&self, current: &str, order: &[&str]) {
            let list = order
                .iter()
                .map(|p| format!("\"{p}\""))
                .collect::<Vec<_>>()
                .join(",");
            fs::write(
                self.source.join("manifest.json"),
                format!(
                    r#"{{"Device":{{"Model":"20GBA9901","UUID":"local"}},"Pages":{{"Current":"{current}","Pages":[{list}]}}}}"#
                ),
            )
            .unwrap();
        }

        fn page(&self, id: &str, keys: &str) {
            let dir = self.source.join("Profiles").join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("manifest.json"),
                format!(r#"{{"Controllers":[{{"Type":"Keypad","Actions":{{{keys}}}}}]}}"#),
            )
            .unwrap();
        }

        fn read(&self, file: &str) -> Option<String> {
            fs::read_to_string(self.dest.join(file)).ok()
        }

        fn bind(&self, file: &str, action: &str) {
            fs::write(self.dest.join(file), action).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    const MUSIC: &str = r#""0,1":{"UUID":"com.elgato.applemusic.next"}"#;

    #[test]
    fn sync_follows_elgato_and_keeps_bindings_on_unchanged_slots() {
        let f = Fixture::new("slots");
        f.pages("abc", &["abc"]);
        let one = |version: &str| {
            format!(
                r#""0,0":{{"UUID":"plugin.one","State":0,"Plugin":{{"Version":"{version}"}},"Settings":{{"city":"Ottawa"}}}}"#
            )
        };
        f.page(
            "abc",
            &format!(
                r#"{},"4,0":{{"UUID":"plugin.two"}},"1,1":{{"UUID":"plugin.four","Settings":{{"n":1}}}},{MUSIC}"#,
                one("1.0")
            ),
        );
        super::super::import(&f.source, &f.dest).unwrap();
        let theirs = f.read("06.action").unwrap();
        for (slot, action) in [
            ("01", "a"),
            ("03", "b"),
            ("05", "c"),
            ("06", "d"),
            ("07", "e"),
        ] {
            f.bind(&format!("{slot}.action"), &format!("/bin/{action}\n"));
        }
        f.bind("01.jpg", "mine");
        // A plugin update alone keeps the binding; a different key or settings do not.
        f.page(
            "abc",
            &format!(
                r#"{},"4,0":{{"UUID":"plugin.three"}},"1,1":{{"UUID":"plugin.four","Settings":{{"n":2}}}},"3,0":{{"UUID":"plugin.one"}},{MUSIC}"#,
                one("1.1")
            ),
        );
        let text = sync(&f.dest, Some(&f.source)).unwrap();
        assert_eq!(f.read("01.action").as_deref(), Some("/bin/a\n"), "{text}");
        assert_eq!(f.read("01.jpg").as_deref(), Some("mine"));
        assert_eq!(f.read("03.action").as_deref(), Some("/bin/b\n"));
        assert_eq!(f.read("05.action"), None);
        assert_eq!(f.read("07.action"), None);
        assert!(f.read("05.source.json").unwrap().contains("plugin.three"));
        assert!(f.read("04.source.json").is_some());
        assert_eq!(f.read("06.action"), Some(theirs));
        assert_eq!(
            f.read(".before-sync/06.action").as_deref(),
            Some("/bin/d\n")
        );
        let report = f.read(REPORT).unwrap();
        for line in [
            "01: kept your binding",
            "03: kept your binding",
            "05: the Elgato key changed",
            "06: now follows Elgato",
            "07: the Elgato key changed",
        ] {
            assert!(report.contains(line), "{line}\n{text}");
        }

        // A key later removed in Elgato stays removed, and only one backup is kept.
        f.page("abc", MUSIC);
        sync(&f.dest, Some(&f.source)).unwrap();
        assert_eq!(f.read("01.action"), None);
        assert_eq!(f.read("03.action").as_deref(), Some("/bin/b\n"));
        assert!(f.dest.join(".before-sync/01.action").is_file());
        assert!(!f.dest.join(".before-sync/.before-sync").exists());
        assert!(!f.root.join(".deck.sync").exists());
    }

    #[test]
    fn bindings_follow_their_elgato_page_and_own_layouts_come_along() {
        let f = Fixture::new("pages");
        f.pages("aaa", &["aaa", "bbb"]);
        f.page("aaa", MUSIC);
        f.page("bbb", MUSIC);
        super::super::import(&f.source, &f.dest).unwrap();
        f.bind("05.action", "/bin/on-a\n");
        f.bind("page-02/05.action", "/bin/on-b\n");
        f.bind("04.action", "deck:page\npage-02\n");
        fs::create_dir(f.dest.join("folder-09")).unwrap();
        f.bind("folder-09/01.action", "deck:back\n");
        f.bind("03.action", "deck:folder\nfolder-09\n");
        // Elgato rewrites Current whenever the user turns a page.
        f.pages("bbb", &["aaa", "bbb"]);
        let text = sync(&f.dest, Some(&f.source)).unwrap();
        assert_eq!(
            f.read("05.action").as_deref(),
            Some("/bin/on-b\n"),
            "{text}"
        );
        assert_eq!(f.read("page-01/05.action").as_deref(), Some("/bin/on-a\n"));
        assert_eq!(
            f.read("page-01/04.action").as_deref(),
            Some("deck:page\n.\n")
        );
        assert_eq!(
            f.read("page-01/03.action").as_deref(),
            Some("deck:folder\nfolder-09\n")
        );
        assert_eq!(
            f.read("folder-09/01.action").as_deref(),
            Some("deck:back\n")
        );

        // A removed page takes its keys, and bindings that led to it, into the backup.
        f.pages("bbb", &["bbb"]);
        fs::remove_dir_all(f.source.join("Profiles/aaa")).unwrap();
        f.bind("02.action", "deck:page\npage-01\n");
        let text = sync(&f.dest, Some(&f.source)).unwrap();
        assert!(!f.dest.join("page-01").exists(), "{text}");
        assert_eq!(f.read("02.action"), None);
        assert!(text.contains("02: its target page is gone"), "{text}");
        assert_eq!(f.read("05.action").as_deref(), Some("/bin/on-b\n"));
        assert_eq!(
            f.read(".before-sync/page-01/05.action").as_deref(),
            Some("/bin/on-a\n")
        );
    }

    #[test]
    fn a_foreign_source_or_an_interrupted_sync_loses_nothing() {
        let f = Fixture::new("safety");
        f.pages("abc", &["abc"]);
        f.page("abc", MUSIC);
        super::super::import(&f.source, &f.dest).unwrap();
        f.bind("01.action", "/bin/a\n");
        let other = f.root.join("Someone Else.sdProfile");
        fs::create_dir_all(other.join("Profiles/abc")).unwrap();
        for file in ["manifest.json", "Profiles/abc/manifest.json"] {
            fs::copy(f.source.join(file), other.join(file)).unwrap();
        }
        assert!(sync(&f.dest, Some(&other)).is_err());
        assert_eq!(f.read("01.action").as_deref(), Some("/bin/a\n"));
        assert!(f.read(SOURCE_ID).is_some());
        assert!(!f.root.join(".deck.sync").exists());

        // Stopped after the first rename: the profile is inside the work directory.
        let work = f.root.join(".deck.sync");
        fs::create_dir(&work).unwrap();
        fs::rename(&f.dest, work.join(BACKUP)).unwrap();
        sync(&f.dest, Some(&f.source)).unwrap();
        assert_eq!(f.read("01.action").as_deref(), Some("/bin/a\n"));
        assert!(!work.exists());
        // Stopped before it: only a stale work directory, which is ours to replace.
        fs::create_dir(&work).unwrap();
        sync(&f.dest, Some(&f.source)).unwrap();
        assert_eq!(f.read("01.action").as_deref(), Some("/bin/a\n"));
        assert!(!work.exists());
    }
}
