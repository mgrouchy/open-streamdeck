use std::{
    collections::BTreeMap,
    fmt::{self, Write as _},
    fs, io,
    path::{Path, PathBuf},
};

use open_streamdeck::{
    layout::{
        Binding, KEYS, PAGE_ID, REPORT, SOURCE_ID, arguments, parent_dir, read_id, slot_file,
    },
    report,
};

// The profile as it was before the latest sync. One generation is kept.
const BACKUP: &str = ".before-sync";

type Rows = BTreeMap<usize, String>;

// Layout -> slot -> the Elgato position and action id an import recorded there.
fn origins(profile: &Path) -> BTreeMap<String, Rows> {
    let text = fs::read_to_string(profile.join(REPORT)).unwrap_or_default();
    let mut found: BTreeMap<String, Rows> = report::pages(&text)
        .map(|layout| (layout.to_owned(), Rows::new()))
        .collect();
    for (layout, row) in report::rows(&text) {
        found
            .entry(layout.to_owned())
            .or_default()
            .insert(row.slot, format!("{} {}", row.position, row.id));
    }
    found
}

// Slot -> fingerprint of the action the import wrote there, for one layout.
fn imported(layout: &Path) -> BTreeMap<usize, u64> {
    let text = fs::read_to_string(layout.join(super::IMPORTED)).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let (slot, hash) = line.split_once(' ')?;
            Some((slot.parse().ok()?, u64::from_str_radix(hash, 16).ok()?))
        })
        .collect()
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

// A key's settings as an import kept them in its source.json.
#[derive(Debug, PartialEq)]
enum Settings {
    Absent,
    Unreadable,
    // Empty when the key has no settings.
    Present(Vec<u8>),
}

// Only a key's settings identify it. The saved definition also holds the plugin's
// version and the key's current state, which change without the user touching it.
fn settings(file: &Path) -> Settings {
    if !file.is_file() {
        return Settings::Absent;
    }
    if let Some(out) = super::plutil(&["-extract", "Settings", "json", "-o", "-"], file) {
        Settings::Present(out)
    } else if super::plutil(&["-convert", "json", "-o", "/dev/null"], file).is_some() {
        Settings::Present(Vec::new())
    } else {
        Settings::Unreadable
    }
}

// Whether a slot's Elgato key provably has the settings it had at the last import. A slot
// without a kept source holds no inactive key to change. `identified` says the old layout
// records its Elgato page.
fn same_settings(old: &Path, new: &Path, identified: bool) -> bool {
    match settings(new) {
        Settings::Absent => true,
        Settings::Unreadable => false,
        theirs => match settings(old) {
            // Imports from before settings were kept have nothing to compare.
            Settings::Absent => !identified,
            Settings::Unreadable => false,
            mine => mine == theirs,
        },
    }
}

type Names = BTreeMap<String, String>;

enum Renamed {
    Action(String),
    TargetGone,
    Invalid,
}

// A page or folder binding names a layout directory, and those names can change.
fn renamed(action: &str, names: &Names) -> Renamed {
    let Ok(args) = arguments(action) else {
        return Renamed::Invalid;
    };
    let (cmd, target) = match Binding::parse(&args) {
        Some(Binding::Page(target)) => ("deck:page", target),
        Some(Binding::Folder(target)) => ("deck:folder", target),
        _ => return Renamed::Action(action.into()),
    };
    match names.get(target) {
        Some(name) => Renamed::Action(format!("{cmd}\n{name}\n")),
        None => Renamed::TargetGone,
    }
}

// Old layout name -> its layout in the new import. Notes every old page that has none.
fn match_layouts(
    old: &Path,
    new: &Path,
    was: &BTreeMap<String, Rows>,
    now: &BTreeMap<String, Rows>,
    notes: &mut String,
) -> io::Result<Names> {
    let fresh = layouts(new)?;
    let mut by_id = BTreeMap::new();
    for name in &fresh {
        if let Some(id) = read_id(&new.join(name), PAGE_ID) {
            by_id.entry(id).or_insert(name);
        }
    }
    let mut names = Names::new();
    let mut own = Vec::new();
    for layout in layouts(old)? {
        let target = match read_id(&old.join(&layout), PAGE_ID) {
            Some(id) => by_id.get(&id).copied(),
            // An import from before pages were identified: the same name counts
            // only when every key on the page is unchanged.
            None if was.contains_key(&layout) => fresh
                .iter()
                .find(|name| **name == layout && was.get(&layout) == now.get(&layout)),
            None => {
                own.push(layout);
                continue;
            }
        };
        match target {
            Some(target) => {
                names.insert(layout, target.clone());
            }
            None => writeln!(
                notes,
                "{layout}: this page could not be matched in Elgato; its keys are in {BACKUP}"
            )
            .unwrap(),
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
    Ok(names)
}

// What became of one hand-made binding.
enum Outcome<'a> {
    Kept { now_in: Option<&'a str> },
    FollowsElgato,
    TargetGone,
    KeyChanged,
    Invalid,
}

impl fmt::Display for Outcome<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Kept { now_in: None } => write!(f, "kept your binding"),
            Self::Kept {
                now_in: Some(target),
            } => write!(f, "kept your binding (now in {target})"),
            Self::FollowsElgato => {
                write!(f, "now follows Elgato; your version is in {BACKUP}")
            }
            Self::TargetGone => write!(
                f,
                "its target page is gone, so your binding was not kept; it is in {BACKUP}"
            ),
            Self::KeyChanged => write!(
                f,
                "the Elgato key changed, so your binding was not kept; it is in {BACKUP}"
            ),
            Self::Invalid => write!(
                f,
                "your binding is not a valid action, so it was not kept; it is in {BACKUP}"
            ),
        }
    }
}

// Carries slot n's binding from `from` to `to` when the slot is provably unchanged.
// None when there is no hand-made binding to report.
fn carry_slot<'a>(
    from: &Path,
    to: &Path,
    n: usize,
    names: &Names,
    now_in: Option<&'a str>,
    // The fingerprint of what the import wrote to this slot, if it wrote anything.
    wrote: Option<u64>,
    unchanged: impl FnOnce() -> bool,
) -> io::Result<Option<Outcome<'a>>> {
    let Ok(mine) = fs::read_to_string(slot_file(from, n, "action")) else {
        return Ok(None);
    };
    // Still the import's own action, so Elgato's current key replaces it without a note.
    if wrote == Some(super::fingerprint(mine.as_bytes())) {
        return Ok(None);
    }
    let action = renamed(&mine, names);
    if let Ok(theirs) = fs::read_to_string(slot_file(to, n, "action")) {
        let same = theirs == mine || matches!(&action, Renamed::Action(a) if *a == theirs);
        return Ok((!same).then_some(Outcome::FollowsElgato));
    }
    if !unchanged() {
        return Ok(Some(Outcome::KeyChanged));
    }
    Ok(Some(match action {
        Renamed::Action(action) => {
            fs::write(slot_file(to, n, "action"), action)?;
            if slot_file(from, n, "jpg").is_file() {
                fs::copy(slot_file(from, n, "jpg"), slot_file(to, n, "jpg"))?;
            }
            Outcome::Kept { now_in }
        }
        Renamed::TargetGone => Outcome::TargetGone,
        Renamed::Invalid => Outcome::Invalid,
    }))
}

// Elgato wins wherever it can express a key. A hand-made binding is carried only
// onto a slot that is provably unchanged: the same Elgato page, and either the
// same inactive key with the same settings or a slot Elgato leaves empty.
fn carry(old: &Path, new: &Path, notes: &mut String) -> io::Result<()> {
    let (was, now) = (origins(old), origins(new));
    let names = match_layouts(old, new, &was, &now, notes)?;
    let empty = Rows::new();
    for (layout, target) in &names {
        let (from, to) = (old.join(layout), new.join(target));
        let identified = read_id(&from, PAGE_ID).is_some();
        let wrote = imported(&from);
        let (before, after) = (
            was.get(layout).unwrap_or(&empty),
            now.get(target).unwrap_or(&empty),
        );
        let now_in = (layout != target).then_some(target.as_str());
        for n in 1..=KEYS {
            let unchanged = || {
                before.get(&n) == after.get(&n)
                    && same_settings(
                        &slot_file(&from, n, "source.json"),
                        &slot_file(&to, n, "source.json"),
                        identified,
                    )
            };
            let Some(outcome) = carry_slot(
                &from,
                &to,
                n,
                &names,
                now_in,
                wrote.get(&n).copied(),
                unchanged,
            )?
            else {
                continue;
            };
            if layout == "." {
                writeln!(notes, "{n:02}: {outcome}").unwrap();
            } else {
                writeln!(notes, "{layout}/{n:02}: {outcome}").unwrap();
            }
        }
    }
    Ok(())
}

fn installed(profile: &Path) -> io::Result<PathBuf> {
    let id = read_id(profile, SOURCE_ID).ok_or_else(|| {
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

// A sync imports into `fresh` beside the profile, then swaps the two. The profile
// as it was before is kept inside the new one at BACKUP.
struct Work {
    profile: PathBuf,
    fresh: PathBuf,
    // The profile while it sits in the work directory between the two renames.
    backup: PathBuf,
}

impl Work {
    fn new(profile: &Path) -> io::Result<Self> {
        let name = profile
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| io::Error::other("profile needs a plain name"))?;
        let library = parent_dir(profile).canonicalize()?;
        let fresh = library.join(format!(".{name}.sync"));
        Ok(Self {
            profile: library.join(name),
            backup: fresh.join(BACKUP),
            fresh,
        })
    }

    // A sync stopped between its two renames left the profile inside its work directory.
    fn recover(&self) -> io::Result<()> {
        if !self.profile.exists() && self.backup.is_dir() {
            fs::rename(&self.backup, &self.profile)?;
        }
        Ok(())
    }

    fn swap(&self) -> io::Result<()> {
        fs::rename(&self.profile, &self.backup)?;
        if let Err(e) = fs::rename(&self.fresh, &self.profile) {
            // Put the profile back. If that fails too it stays where it is, untouched,
            // and the next sync moves it back.
            return Err(match fs::rename(&self.backup, &self.profile) {
                Ok(()) => e,
                Err(_) => io::Error::new(
                    e.kind(),
                    format!("{e}; your profile is at {}", self.backup.display()),
                ),
            });
        }
        // Only now is the backup from the sync before this one no longer needed.
        let _ = fs::remove_dir_all(self.profile.join(BACKUP).join(BACKUP));
        Ok(())
    }

    // Carries the hand-made bindings into the fresh import and appends the notes to its report.
    fn prepare(&self) -> io::Result<String> {
        let mut notes = String::new();
        carry(&self.profile, &self.fresh, &mut notes)?;
        if notes.is_empty() {
            notes.push_str("No hand-made bindings to carry over.\n");
        }
        let notes = format!("\nSync:\n{notes}");
        fs::OpenOptions::new()
            .append(true)
            .open(self.fresh.join(REPORT))
            .and_then(|mut report| io::Write::write_all(&mut report, notes.as_bytes()))?;
        Ok(notes)
    }
}

pub fn sync(profile: &Path, source: Option<&Path>) -> io::Result<String> {
    let work = Work::new(profile)?;
    work.recover()?;
    if !fs::symlink_metadata(&work.profile)?.is_dir() || !work.profile.join(REPORT).is_file() {
        return Err(io::Error::other("not an imported profile"));
    }
    if work.backup.exists() {
        return Err(io::Error::other(format!(
            "{} holds an earlier copy of this profile; move it away first",
            work.backup.display()
        )));
    }
    match fs::remove_dir_all(&work.fresh) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let source = match source {
        Some(path) => path.to_path_buf(),
        None => installed(&work.profile)?,
    }
    .canonicalize()?;
    let mine = read_id(&work.profile, SOURCE_ID);
    if mine.is_some() && mine != super::source_id(&source) {
        return Err(io::Error::other(
            "the source is not the Elgato profile this one was imported from",
        ));
    }
    let mut text = super::import(&source, &work.fresh)?;
    let notes = match work.prepare() {
        Ok(notes) => notes,
        Err(e) => {
            // Nothing of the user's is in the work directory yet.
            let _ = fs::remove_dir_all(&work.fresh);
            return Err(e);
        }
    };
    work.swap()?;
    text.push_str(&notes);
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_streamdeck::testing::TempDir;

    struct Fixture {
        root: TempDir,
        source: PathBuf,
        dest: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = TempDir::new(&format!("sync-{name}"));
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
    fn elgato_changes_to_untouched_imported_keys_are_not_blamed_on_the_user() {
        let f = Fixture::new("imported");
        f.pages("abc", &["abc"]);
        let next = r#""1,0":{"UUID":"com.elgato.applemusic.next"}"#;
        f.page("abc", &format!("{MUSIC},{next}"));
        super::super::import(&f.source, &f.dest).unwrap();
        // Elgato changes one mapped key and deletes the other; neither was touched here.
        f.page("abc", r#""0,1":{"UUID":"com.elgato.applemusic.previous"}"#);
        let text = sync(&f.dest, Some(&f.source)).unwrap();
        assert!(
            text.contains("No hand-made bindings to carry over."),
            "{text}"
        );
        assert!(f.read("06.action").unwrap().contains("previous track"));
        assert_eq!(f.read("02.action"), None);
        // A rebound imported key is still the user's.
        f.bind("06.action", "/bin/mine\n");
        f.page("abc", MUSIC);
        let text = sync(&f.dest, Some(&f.source)).unwrap();
        assert!(text.contains("06: now follows Elgato"), "{text}");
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
        // The source is checked before any import work: this one could not even be imported.
        let empty = f.root.join("Empty.sdProfile");
        fs::create_dir(&empty).unwrap();
        let err = sync(&f.dest, Some(&empty)).unwrap_err().to_string();
        assert!(err.contains("not the Elgato profile"), "{err}");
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

    #[test]
    fn an_invalid_binding_is_not_carried_or_blamed_on_a_missing_page() {
        let f = Fixture::new("invalid");
        f.pages("abc", &["abc"]);
        f.page("abc", MUSIC);
        super::super::import(&f.source, &f.dest).unwrap();
        f.bind("02.action", "deck:page\npage-07\n");
        f.bind("03.action", "not an action\n");
        let text = sync(&f.dest, Some(&f.source)).unwrap();
        assert_eq!(f.read("02.action"), None);
        assert_eq!(f.read("03.action"), None);
        assert_eq!(
            f.read(".before-sync/03.action").as_deref(),
            Some("not an action\n")
        );
        assert!(text.contains("02: its target page is gone"), "{text}");
        assert!(
            text.contains("03: your binding is not a valid action, so it was not kept"),
            "{text}"
        );
    }

    #[test]
    fn unreadable_settings_never_count_as_unchanged() {
        let f = Fixture::new("unreadable");
        f.pages("abc", &["abc"]);
        f.page("abc", &format!(r#""0,0":{{"UUID":"plugin.bare"}},{MUSIC}"#));
        super::super::import(&f.source, &f.dest).unwrap();
        // A key without settings still matches itself.
        f.bind("01.action", "/bin/a\n");
        let text = sync(&f.dest, Some(&f.source)).unwrap();
        assert!(text.contains("01: kept your binding"), "{text}");
        f.bind("01.source.json", "{");
        let text = sync(&f.dest, Some(&f.source)).unwrap();
        assert!(text.contains("01: the Elgato key changed"), "{text}");
        assert_eq!(f.read("01.action"), None);

        let dir = TempDir::new("sync-settings");
        let file = |name: &str, text: &str| {
            let path = dir.join(name);
            fs::write(&path, text).unwrap();
            path
        };
        let (bad, worse) = (file("bad.json", "{"), file("worse.json", ""));
        let bare = file("bare.json", r#"{"UUID":"x"}"#);
        let one = file("one.json", r#"{"UUID":"x","Settings":{"n":1}}"#);
        let two = file("two.json", r#"{"UUID":"x","Settings":{"n":2}}"#);
        let missing = dir.join("missing.json");
        assert_eq!(settings(&missing), Settings::Absent);
        assert_eq!(settings(&bad), Settings::Unreadable);
        assert_eq!(settings(&bare), Settings::Present(Vec::new()));
        assert!(!same_settings(&bad, &worse, true));
        assert!(!same_settings(&bad, &one, false));
        assert!(!same_settings(&one, &bad, false));
        assert!(!same_settings(&one, &two, true));
        assert!(same_settings(&one, &one, true));
        assert!(same_settings(&bare, &bare, true));
        assert!(same_settings(&bad, &missing, true));
        assert!(same_settings(&missing, &one, false));
        assert!(!same_settings(&missing, &one, true));
    }
}
