use super::{
    icons,
    preview::Preview,
    scratch::{self, Scratch, publish},
    slots,
};
use open_streamdeck::{
    layout::{Binding, KEYS, REPORT, UNSUPPORTED, arguments, family_root, slot_file, valid_jpeg},
    report,
};
use std::{fmt, fs, io, path::Path, rc::Rc};

// The parts of a key the editor repairs and removes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Action,
    Icon,
}

impl Part {
    pub fn ext(self) -> &'static str {
        match self {
            Self::Action => "action",
            Self::Icon => "jpg",
        }
    }
}

impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Action => "action",
            Self::Icon => "icon",
        })
    }
}

#[derive(Default)]
pub struct Key {
    pub args: Vec<String>,
    pub icon: Option<Rc<Preview>>,
    pub action_error: Option<String>,
    pub icon_error: Option<String>,
    // The Elgato action id of an import that cannot run here.
    pub unsupported: Option<String>,
    // NN.source.json: the original Elgato settings kept for an inactive import.
    pub source: bool,
}

// A missing entry is empty; a dangling link or unreadable entry needs repair.
fn read_entry(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(_) => (),
    }
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    fs::read(path).map(Some)
}

fn migration(dir: &Path) -> Vec<Option<String>> {
    let mut unsupported = vec![None; KEYS];
    let profile = family_root(dir);
    let layout = if profile == dir {
        Some(".")
    } else {
        dir.file_name().and_then(|s| s.to_str())
    };
    // The report is historical context, not a prerequisite for editing a layout.
    let (Some(layout), Ok(text)) = (layout, fs::read_to_string(profile.join(REPORT))) else {
        return unsupported;
    };
    for (_, row) in report::rows(&text).filter(|(page, _)| *page == layout) {
        if row.status == UNSUPPORTED {
            unsupported[row.slot - 1] = Some(row.id.to_owned());
        }
    }
    unsupported
}

// Stamped before converting, so a file changed mid-conversion is reconverted next time.
fn icon_stamp(path: &Path) -> io::Result<Option<icons::Stamp>> {
    let Some(bytes) = read_entry(path)? else {
        return Ok(None);
    };
    if !valid_jpeg(&bytes) {
        return Err(io::Error::other("invalid panel JPEG"));
    }
    icons::stamp(path).map(Some)
}

pub fn load(dir: &Path) -> io::Result<Vec<Key>> {
    scratch::sweep(dir, |root| slots::recover(dir, root))?;
    read(dir)
}

// Like load, but leaves a crashed editor's scratch directories in place.
pub fn read(dir: &Path) -> io::Result<Vec<Key>> {
    let mut keys = Vec::with_capacity(KEYS);
    let mut convert = vec![];
    for (index, unsupported) in migration(dir).into_iter().enumerate() {
        let n = index + 1;
        let mut key = Key {
            unsupported,
            ..Key::default()
        };
        if let Err(e) = key.load_action(&slot_file(dir, n, Part::Action.ext())) {
            key.action_error = Some(e.to_string());
        }
        let icon = slot_file(dir, n, Part::Icon.ext());
        match icon_stamp(&icon) {
            Ok(None) => (),
            Ok(Some(stamp)) => match icons::cached(stamp) {
                Some(cached) => key.icon = Some(cached),
                None => convert.push((index, icon, stamp)),
            },
            Err(e) => key.icon_error = Some(e.to_string()),
        }
        key.source = slot_file(dir, n, "source.json").is_file();
        keys.push(key);
    }
    let (indexes, panels): (Vec<_>, Vec<_>) = convert
        .into_iter()
        .map(|(index, path, stamp)| (index, (path, stamp)))
        .unzip();
    for (index, icon) in indexes.into_iter().zip(icons::load(&panels)) {
        match icon {
            Ok(icon) => keys[index].icon = Some(icon),
            Err(e) => keys[index].icon_error = Some(e.to_string()),
        }
    }
    Ok(keys)
}

impl Key {
    fn load_action(&mut self, path: &Path) -> io::Result<()> {
        let Some(bytes) = read_entry(path)? else {
            return Ok(());
        };
        match std::str::from_utf8(&bytes)
            .map_err(|_| "expected UTF-8 text")
            .and_then(arguments)
        {
            Ok(args) => self.args = args,
            Err(error) => {
                self.args = String::from_utf8_lossy(&bytes)
                    .lines()
                    .map(str::to_owned)
                    .collect();
                return Err(io::Error::other(error));
            }
        }
        Ok(())
    }

    pub fn invalid(&self) -> bool {
        self.broken().is_some()
    }

    pub fn broken(&self) -> Option<Part> {
        if self.action_error.is_some() {
            Some(Part::Action)
        } else {
            self.icon_error.as_ref().map(|_| Part::Icon)
        }
    }

    pub fn missing_import(&self) -> Option<&str> {
        self.unsupported
            .as_deref()
            .filter(|_| self.args.is_empty() && self.action_error.is_none())
    }

    pub fn needs_replacement(&self) -> bool {
        self.missing_import().is_some()
    }

    pub fn binding(&self) -> Option<Binding<'_>> {
        Binding::parse(&self.args)
    }

    // This key as it reads once `args` is saved as its action.
    pub fn with_action(&self, args: Vec<String>) -> Key {
        Key {
            args,
            action_error: None,
            icon: self.icon.clone(),
            icon_error: self.icon_error.clone(),
            unsupported: self.unsupported.clone(),
            source: self.source,
        }
    }
}

// The command editor's lines as they are saved: trailing empty lines are dropped, and
// the rest must read back as the same arguments.
pub fn command(lines: &[String]) -> io::Result<Vec<String>> {
    let end = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    let args = lines[..end].to_vec();
    if arguments(&format!("{}\n", args.join("\n"))).map_err(io::Error::other)? != args {
        return Err(io::Error::other("expected one literal argument per line"));
    }
    Ok(args)
}

pub fn save_action(dir: &Path, n: usize, lines: &[String]) -> io::Result<()> {
    slots::check(n)?;
    let destination = slot_file(dir, n, "action");
    let args = command(lines)?;
    let scratch = Scratch::new(dir)?;
    let temp = scratch.0.join("command");
    fs::write(&temp, format!("{}\n", args.join("\n")))?;
    publish(dir, &temp, &destination)
}

pub fn remove(dir: &Path, n: usize, part: Part) -> io::Result<()> {
    slots::check(n)?;
    fs::remove_file(slot_file(dir, n, part.ext())).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => io::Error::new(e.kind(), format!("Key {n:02} has no {part}")),
        _ => e,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            describe::{caption, summary},
            icons::{convert_icon, save_icon},
            slots::{LIST, PENDING},
        },
        *,
    };
    use std::{env, os::unix::fs::PermissionsExt};

    const JPEG: &[u8] = include_bytes!("../../../example/01.jpg");

    #[test]
    fn loads_each_part_independently_from_read_only_layout() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        fs::write(dir.join("01.action"), "relative\nliteral arg\n\n").unwrap();
        fs::write(dir.join("01.jpg"), JPEG).unwrap();
        fs::write(dir.join("02.action"), "/bin/echo\nhello\n").unwrap();
        fs::write(dir.join("02.jpg"), "not jpeg").unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
        let keys = load(dir);
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        let keys = keys.unwrap();
        assert_eq!(keys.len(), KEYS);
        assert_eq!(keys[0].args, ["relative", "literal arg", ""]);
        assert!(keys[0].icon.is_some() && summary(&keys[0]).contains("Invalid action"));
        assert!(keys[1].icon.is_none() && summary(&keys[1]).contains("Invalid icon"));
        assert_eq!(keys[1].args, ["/bin/echo", "hello"]);
        assert!(!keys[2].invalid());
        remove(dir, 1, Part::Action).unwrap();
        remove(dir, 2, Part::Icon).unwrap();
        let keys = load(dir).unwrap();
        assert!(!keys[0].invalid() && !keys[1].invalid());
        assert!(!dir.join("01.action").exists() && !dir.join("02.jpg").exists());
        let missing = remove(dir, 2, Part::Icon).unwrap_err().to_string();
        assert_eq!(missing, "Key 02 has no icon");
    }

    #[test]
    fn migration_tracks_only_unassigned_actions_on_the_selected_page() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let page = dir.join("page-01");
        fs::create_dir(&page).unwrap();
        let report = "Page 1 -> page-01\n01 [0,0] UNSUPPORTED (inactive): plugin.other | blank icon\n\nPage 2 -> .\n01 [0,0] UNSUPPORTED (inactive): plugin.current | static icon\n02 [1,0] mapped: mapped.action | blank icon\n";
        fs::write(dir.join(REPORT), report).unwrap();
        assert!(summary(&load(&page).unwrap()[0]).contains("plugin.other"));
        let keys = load(dir).unwrap();
        assert!(summary(&keys[0]).contains("Needs replacement: plugin.current"));
        assert_eq!(summary(&keys[1]), "No action");
        assert_eq!(
            summary(&keys[0].with_action(vec!["/bin/true".into()])),
            "/bin/true"
        );
        save_action(dir, 1, &["/bin/true".into()]).unwrap();
        assert_eq!(summary(&load(dir).unwrap()[0]), "/bin/true");
        remove(dir, 1, Part::Action).unwrap();
        assert!(summary(&load(dir).unwrap()[0]).contains("plugin.current"));
        assert_eq!(fs::read_to_string(dir.join(REPORT)).unwrap(), report);
    }

    #[test]
    fn native_key_chords_read_like_imported_hotkeys() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let osascript =
            "tell application \"System Events\" to key code 123 using {control down, command down}";
        fs::write(dir.join("01.action"), "deck:key\n123\ncommand\ncontrol\n").unwrap();
        fs::write(
            dir.join("02.action"),
            format!("/usr/bin/osascript\n-e\n{osascript}\n"),
        )
        .unwrap();
        fs::write(dir.join("03.action"), "deck:key\n0\n").unwrap();
        fs::write(dir.join("04.action"), "deck:key\n49\nshift\noption\n").unwrap();
        fs::write(dir.join("05.action"), "deck:key\n128\n").unwrap();
        fs::write(dir.join("06.action"), "deck:page\npage-02\n").unwrap();
        fs::write(dir.join("07.action"), "deck:folder\nfolder-01\n").unwrap();
        let keys = load(dir).unwrap();
        let captions: Vec<_> = keys[..7].iter().map(caption).collect();
        assert_eq!(
            captions,
            [
                "⌃⌘←",
                "⌃⌘←",
                "A",
                "⌥⇧Space",
                "Repair key",
                "Page 2",
                "Folder 1"
            ]
        );
        assert!(keys[..4].iter().all(|k| !k.invalid()) && keys[4].invalid());
    }

    #[test]
    fn load_sweeps_only_scratch_dirs_of_exited_editors() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let stale = dir.join(format!("{}{dead}-0", scratch::PREFIX));
        let live = dir.join(format!("{}{}-0", scratch::PREFIX, std::process::id()));
        fs::create_dir(&stale).unwrap();
        fs::write(stale.join("command"), "partial").unwrap();
        // A change the editor left in progress is rolled back from its journal, not deleted.
        let pending = stale.join(PENDING);
        fs::create_dir(&pending).unwrap();
        fs::write(pending.join(LIST), "01\n02\n").unwrap();
        fs::write(pending.join("01.action"), "/bin/true\n").unwrap();
        fs::write(dir.join("01.action"), "/bin/half-moved\n").unwrap();
        fs::write(dir.join("02.action"), "/bin/half-moved\n").unwrap();
        fs::create_dir(&live).unwrap();
        fs::create_dir(live.join(PENDING)).unwrap();
        let keys = load(dir).unwrap();
        assert!(!stale.exists() && live.join(PENDING).exists());
        assert_eq!(
            (&keys[0].args[..], &keys[1].args[..]),
            (&["/bin/true".to_string()][..], &[][..])
        );
    }

    #[test]
    fn saves_validated_replacements_without_mutating_old_files() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let action = dir.join("15.action");
        let icon = dir.join("15.jpg");
        let source = dir.join("source.jpg");
        fs::write(&action, []).unwrap();
        fs::write(&icon, "broken").unwrap();
        fs::write(&source, JPEG).unwrap();
        fs::hard_link(&action, dir.join("old-action")).unwrap();
        fs::hard_link(&icon, dir.join("old-icon")).unwrap();
        let key = |dir| load(dir).unwrap().pop().unwrap();
        assert!(save_action(dir, 15, &["/broken\narg".into()]).is_err());
        assert!(convert_icon(dir, &dir.join("missing")).is_err());
        assert!(
            summary(&key(dir)).contains("Invalid action")
                && summary(&key(dir)).contains("Invalid icon")
        );
        assert_eq!(fs::read(&action).unwrap(), b"");
        assert_eq!(fs::read(&icon).unwrap(), b"broken");
        let lines = ["/bin/echo", "", "two words", "", ""].map(String::from);
        save_action(dir, 15, &lines).unwrap();
        assert!(key(dir).invalid()); // The icon still needs repair.
        save_icon(dir, 15, &convert_icon(dir, &source).unwrap()).unwrap();
        assert!(!key(dir).invalid() && key(dir).icon.is_some());
        assert_eq!(fs::read(&action).unwrap(), b"/bin/echo\n\ntwo words\n");
        assert!(valid_jpeg(&fs::read(&icon).unwrap()));
        assert_eq!(fs::read(dir.join("old-action")).unwrap(), b"");
        assert_eq!(fs::read(dir.join("old-icon")).unwrap(), b"broken");
        assert!(save_action(dir, 0, &["/bin/true".into()]).is_err());
        let converted = convert_icon(dir, &source).unwrap();
        assert!(save_icon(dir, 16, &converted).is_err());
    }

    // What the form accepts is exactly what is saved: trailing empty lines are dropped
    // before validating, so a binding with one never passes the form and then fails.
    #[test]
    fn command_lines_are_validated_as_saved() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let lines = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for (typed, saved) in [
            (&["deck:blank", ""][..], "deck:blank\n"),
            (&["deck:page", "page-02", "", ""], "deck:page\npage-02\n"),
            (&["/usr/bin/say", "hi", ""], "/usr/bin/say\nhi\n"),
            (&["/bin/echo", "", "x"], "/bin/echo\n\nx\n"),
        ] {
            let args = command(&lines(typed)).unwrap();
            assert_eq!(format!("{}\n", args.join("\n")), saved);
            save_action(dir, 1, &lines(typed)).unwrap();
            assert_eq!(fs::read_to_string(dir.join("01.action")).unwrap(), saved);
            assert_eq!(load(dir).unwrap()[0].args, args);
        }
        for invalid in [
            &["", ""][..],
            &["relative"],
            &["/bin/echo", "a\nb"],
            &["deck:blank", "", "x"],
        ] {
            assert!(command(&lines(invalid)).is_err(), "{invalid:?}");
            assert!(save_action(dir, 1, &lines(invalid)).is_err());
        }
        assert_eq!(
            fs::read_to_string(dir.join("01.action")).unwrap(),
            "/bin/echo\n\nx\n"
        );
    }
}
