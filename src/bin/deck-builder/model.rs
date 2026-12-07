use super::{describe, library::child_label, preview::Preview, shortcut, slots, terminal};
use open_streamdeck::{
    artwork,
    layout::{KEYS, REPORT, UNSUPPORTED, arguments, valid_jpeg},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    env,
    fs::{self, File},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
    time::SystemTime,
};

#[derive(Default)]
pub struct Key {
    pub args: Vec<String>,
    pub icon: Option<Rc<Preview>>,
    action_error: Option<String>,
    icon_error: Option<String>,
    unsupported: Option<String>,
    // NN.source.json: the original Elgato settings kept for an inactive import.
    pub source: bool,
}

pub struct Scratch(pub PathBuf);

const SCRATCH: &str = ".deck-builder-";

impl Scratch {
    pub fn new(dir: &Path) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("{SCRATCH}{}-{id}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

// Slot files staged by an interrupted move go back to the layout first, so
// removing a scratch directory never loses a key.
fn discard(scratch: &Path) {
    if let Some(dir) = scratch.parent()
        && slots::recover(dir, scratch)
    {
        let _ = fs::remove_dir_all(scratch);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        discard(&self.0)
    }
}

// Leftovers from an editor that exited mid-save; live editors' scratch dirs are kept.
fn sweep(entry: fs::DirEntry) {
    let name = entry.file_name();
    if let Some(pid) = name
        .to_str()
        .and_then(|s| s.strip_prefix(SCRATCH))
        .and_then(|s| s.split_once('-'))
        .and_then(|(pid, _)| pid.parse().ok())
        && terminal::process_gone(pid)
        && entry.file_type().is_ok_and(|t| t.is_dir())
    {
        discard(&entry.path())
    }
}

pub fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

pub fn publish(dir: &Path, temp: &Path, destination: &Path) -> io::Result<()> {
    File::open(temp)?.sync_all()?;
    fs::rename(temp, destination)?;
    sync_dir(dir)
}

fn preview(panel: &Path) -> io::Result<Preview> {
    let scratch = Scratch::new(&env::temp_dir())?;
    let bmp = scratch.0.join("preview.bmp");
    artwork::preview_bmp(panel, &bmp)?;
    Preview::decode(&fs::read(bmp)?)
}

// Device, inode, modification time and length. Renames and hard links keep it,
// so moving, swapping or undoing a key never reconverts its icon.
type Stamp = (u64, u64, SystemTime, u64);

thread_local! {
    // Each conversion spawns sips, so previews live for the editor's lifetime.
    static PREVIEWS: RefCell<HashMap<Stamp, Rc<Preview>>> = RefCell::default();
}

fn stamp(path: &Path) -> io::Result<Stamp> {
    let meta = fs::metadata(path)?;
    Ok((meta.dev(), meta.ino(), meta.modified()?, meta.len()))
}

// Stamped before converting, so a file changed mid-conversion is reconverted next time.
fn cached_preview(panel: &Path) -> io::Result<Rc<Preview>> {
    let stamp = stamp(panel)?;
    if let Some(icon) = PREVIEWS.with_borrow(|p| p.get(&stamp).cloned()) {
        return Ok(icon);
    }
    let icon = Rc::new(preview(panel)?);
    PREVIEWS.with_borrow_mut(|p| p.insert(stamp, icon.clone()));
    Ok(icon)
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
    let local = dir.join(REPORT);
    let (report, layout) = if local.is_file() {
        (local, ".")
    } else if let (Some(parent), Some(page)) =
        (dir.parent(), dir.file_name().and_then(|s| s.to_str()))
        && open_streamdeck::layout::child_layout(page)
    {
        (parent.join(REPORT), page)
    } else {
        return unsupported;
    };
    // The report is historical context, not a prerequisite for editing a layout.
    if !report.is_file() {
        return unsupported;
    }
    let Ok(text) = fs::read_to_string(report) else {
        return unsupported;
    };
    let mut selected = false;
    for line in text.lines() {
        if let Some(header) = line.strip_prefix("Page ") {
            selected = header
                .split_once(" -> ")
                .is_some_and(|(_, path)| path == layout);
        } else if selected
            && let Some((slot, row)) = line.split_once(" [")
            && let Ok(n) = slot.parse::<usize>()
            && (1..=KEYS).contains(&n)
            && let Some((_, status)) = row.split_once("] ")
            && let Some(detail) = status
                .strip_prefix(UNSUPPORTED)
                .and_then(|s| s.strip_prefix(": "))
            && let Some((id, _)) = detail.rsplit_once(" | ")
        {
            unsupported[n - 1] = Some(id.to_owned());
        }
    }
    unsupported
}

fn load_icon(path: &Path) -> io::Result<Option<Rc<Preview>>> {
    let Some(bytes) = read_entry(path)? else {
        return Ok(None);
    };
    if !valid_jpeg(&bytes) {
        return Err(io::Error::other("invalid panel JPEG"));
    }
    cached_preview(path).map(Some)
}

pub fn load(dir: &Path) -> io::Result<Vec<Key>> {
    fs::read_dir(dir)?.filter_map(Result::ok).for_each(sweep);
    read(dir)
}

// Like load, but leaves a crashed editor's scratch directories in place.
pub fn read(dir: &Path) -> io::Result<Vec<Key>> {
    let mut keys = Vec::with_capacity(KEYS);
    for (index, unsupported) in migration(dir).into_iter().enumerate() {
        let n = index + 1;
        let mut key = Key {
            unsupported,
            ..Key::default()
        };
        if let Err(e) = key.load_action(&dir.join(format!("{n:02}.action"))) {
            key.action_error = Some(e.to_string());
        }
        match load_icon(&dir.join(format!("{n:02}.jpg"))) {
            Ok(icon) => key.icon = icon,
            Err(e) => key.icon_error = Some(e.to_string()),
        }
        key.source = dir.join(format!("{n:02}.source.json")).is_file();
        keys.push(key);
    }
    Ok(keys)
}

pub fn imported_name(id: &str) -> &str {
    match id {
        "com.elgato.streamdeck.system.sleep" => "Deck sleep",
        "com.elgato.volume-controller.output-device-control" => "Output audio",
        "com.elgato.volume-controller.input-device-control" => "Input audio",
        "com.elgato.streamdeck.page.next" => "Next page",
        "com.elgato.streamdeck.page.previous" => "Previous page",
        "com.nuagic.myip.action" => "My IP",
        other => other,
    }
}

// The same label for an osascript hotkey and a native deck:key chord.
pub fn chord(code: &str, held: impl Fn(&str) -> bool) -> String {
    let mut label: String = [
        ("control", "⌃"),
        ("option", "⌥"),
        ("shift", "⇧"),
        ("command", "⌘"),
    ]
    .into_iter()
    .filter(|(modifier, _)| held(modifier))
    .map(|(_, symbol)| symbol)
    .collect();
    match describe::key_symbol(code) {
        Some(symbol) => label.push_str(symbol),
        None => label.push_str(&format!("Key {code}")),
    }
    label
}

fn slot_path(dir: &Path, n: usize, extension: &str) -> io::Result<PathBuf> {
    if !(1..=KEYS).contains(&n) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid key number",
        ));
    }
    Ok(dir.join(format!("{n:02}.{extension}")))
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

    pub fn broken(&self) -> Option<&'static str> {
        if self.action_error.is_some() {
            Some("action")
        } else {
            self.icon_error.as_ref().map(|_| "icon")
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

    pub fn caption(&self) -> String {
        if self.invalid() {
            return "Repair key".into();
        }
        if let Some(id) = self.missing_import() {
            return imported_name(id).into();
        }
        let Some(exe) = self.args.first() else {
            return if self.icon.is_some() {
                "Artwork"
            } else {
                "Empty"
            }
            .into();
        };
        if let Some(name) = shortcut::name(&self.args) {
            return format!("Shortcut: {name}");
        }
        match self.args.as_slice() {
            [cmd] if cmd == "deck:blank" => "Deck sleep".into(),
            [cmd, _] if cmd == "deck:profile" => "Switch profile".into(),
            [cmd] if cmd == "deck:back" => "Back".into(),
            [cmd, name, ..] if cmd == "deck:plugin" => format!("Plugin: {name}"),
            [cmd, name, ..] if cmd == "deck:live" => format!("Live plugin: {name}"),
            [cmd, target] if cmd == "deck:page" && target == "." => "Main page".into(),
            [cmd, target] if cmd == "deck:page" || cmd == "deck:folder" => {
                child_label(target).unwrap_or_else(|| target.clone())
            }
            [cmd, code, mods @ ..] if cmd == "deck:key" => {
                chord(code, |m| mods.iter().any(|x| x == m))
            }
            [cmd, scope, _, _, op, rest @ ..] if cmd == "deck:audio" => {
                if op == "mute" {
                    format!("Mute {scope}")
                } else {
                    format!("Volume {:+}", rest[0].parse::<i8>().unwrap_or(0))
                }
            }
            [open, flag, app] if open == "/usr/bin/open" && flag == "-a" => app.clone(),
            [osa, flag, script] if osa == "/usr/bin/osascript" && flag == "-e" => {
                if let Some(command) = script.strip_prefix("tell application \"Music\" to ") {
                    return match command {
                        "playpause" => "Play / pause",
                        "next track" => "Next track",
                        "previous track" => "Previous track",
                        "set shuffle enabled to not (shuffle enabled)" => "Shuffle",
                        _ => "Music",
                    }
                    .into();
                }
                if let Some(keys) =
                    script.strip_prefix("tell application \"System Events\" to key code ")
                {
                    let (code, mods) = keys.split_once(" using ").unwrap_or((keys, ""));
                    return chord(code, |m| mods.contains(&format!("{m} down")));
                }
                "AppleScript".into()
            }
            _ => Path::new(exe)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        }
    }

    pub fn summary(&self) -> String {
        let action = if let Some(error) = &self.action_error {
            format!("Invalid action: {error}")
        } else if !self.args.is_empty() {
            self.args.join(" | ")
        } else if let Some(id) = &self.unsupported {
            let name = imported_name(id);
            format!("Needs replacement: {name} (imported). Press a to assign.")
        } else {
            "No action".to_owned()
        };
        match &self.icon_error {
            Some(error) => format!("Invalid icon: {error}; {action}"),
            None => action,
        }
    }

    pub fn save_action(&mut self, dir: &Path, n: usize, args: Vec<String>) -> io::Result<()> {
        let destination = slot_path(dir, n, "action")?;
        let text = format!("{}\n", args.join("\n"));
        if arguments(&text).map_err(io::Error::other)? != args {
            return Err(io::Error::other("expected one literal argument per line"));
        }
        let scratch = Scratch::new(dir)?;
        let temp = scratch.0.join("command");
        fs::write(&temp, text)?;
        publish(dir, &temp, &destination)?;
        self.args = args;
        self.action_error = None;
        Ok(())
    }

    pub fn save_icon(&mut self, dir: &Path, n: usize, path: &Path) -> io::Result<()> {
        let destination = slot_path(dir, n, "jpg")?;
        let scratch = Scratch::new(dir)?;
        let temp = scratch.0.join("icon.jpg");
        artwork::panel_jpeg(path, &temp)?;
        let icon = Rc::new(preview(&temp)?);
        // Rename keeps the stamp; taking it from the private temp file avoids racing other writers.
        let stamp = stamp(&temp)?;
        publish(dir, &temp, &destination)?;
        PREVIEWS.with_borrow_mut(|p| p.insert(stamp, icon.clone()));
        self.icon = Some(icon);
        self.icon_error = None;
        Ok(())
    }

    pub fn remove(&mut self, dir: &Path, n: usize, what: &str) -> io::Result<()> {
        match what {
            "action" => {
                fs::remove_file(slot_path(dir, n, "action")?)?;
                self.args.clear();
                self.action_error = None;
            }
            "icon" => {
                fs::remove_file(slot_path(dir, n, "jpg")?)?;
                self.icon = None;
                self.icon_error = None;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected action or icon",
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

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
        let mut keys = keys.unwrap();
        assert_eq!(keys.len(), KEYS);
        assert_eq!(keys[0].args, ["relative", "literal arg", ""]);
        assert!(keys[0].icon.is_some() && keys[0].summary().contains("Invalid action"));
        assert!(keys[1].icon.is_none() && keys[1].summary().contains("Invalid icon"));
        assert_eq!(keys[1].args, ["/bin/echo", "hello"]);
        assert!(!keys[2].invalid());
        keys[0].remove(dir, 1, "action").unwrap();
        keys[1].remove(dir, 2, "icon").unwrap();
        assert!(!keys[0].invalid() && !keys[1].invalid());
        assert!(!dir.join("01.action").exists() && !dir.join("02.jpg").exists());
    }

    #[test]
    fn migration_tracks_only_unassigned_actions_on_the_selected_page() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let page = dir.join("page-01");
        fs::create_dir(&page).unwrap();
        let report = "Page 1 -> page-01\n01 [0,0] UNSUPPORTED (inactive): plugin.other | blank icon\n\nPage 2 -> .\n01 [0,0] UNSUPPORTED (inactive): plugin.current | static icon\n02 [1,0] mapped: mapped.action | blank icon\n";
        fs::write(dir.join(REPORT), report).unwrap();
        assert!(load(&page).unwrap()[0].summary().contains("plugin.other"));
        let mut keys = load(dir).unwrap();
        assert!(
            keys[0]
                .summary()
                .contains("Needs replacement: plugin.current")
        );
        assert_eq!(keys[1].summary(), "No action");
        keys[0]
            .save_action(dir, 1, vec!["/bin/true".into()])
            .unwrap();
        assert_eq!(keys[0].summary(), "/bin/true");
        assert_eq!(load(dir).unwrap()[0].summary(), "/bin/true");
        keys[0].remove(dir, 1, "action").unwrap();
        assert!(keys[0].summary().contains("plugin.current"));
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
        let captions: Vec<_> = keys[..7].iter().map(Key::caption).collect();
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
        let stale = dir.join(format!("{SCRATCH}{dead}-0"));
        let live = dir.join(format!("{SCRATCH}{}-0", std::process::id()));
        fs::create_dir(&stale).unwrap();
        fs::write(stale.join("command"), "partial").unwrap();
        // A key staged by an interrupted move is put in place, not deleted.
        fs::write(stale.join("01-02.action"), "/bin/true\n").unwrap();
        fs::create_dir(&live).unwrap();
        let keys = load(dir).unwrap();
        assert!(!stale.exists() && live.exists());
        assert_eq!(keys[1].args, ["/bin/true"]);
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
        let mut key = load(dir).unwrap().pop().unwrap();
        assert!(
            key.save_action(dir, 15, vec!["/broken\narg".into()])
                .is_err()
        );
        assert!(key.save_icon(dir, 15, &dir.join("missing")).is_err());
        assert!(key.summary().contains("Invalid action") && key.summary().contains("Invalid icon"));
        assert_eq!(fs::read(&action).unwrap(), b"");
        assert_eq!(fs::read(&icon).unwrap(), b"broken");
        key.save_action(
            dir,
            15,
            vec!["/bin/echo".into(), "two words".into(), "".into()],
        )
        .unwrap();
        assert!(key.invalid()); // The icon still needs repair.
        key.save_icon(dir, 15, &source).unwrap();
        assert!(!key.invalid() && key.icon.is_some());
        assert_eq!(fs::read(&action).unwrap(), b"/bin/echo\ntwo words\n\n");
        assert!(valid_jpeg(&fs::read(&icon).unwrap()));
        assert_eq!(fs::read(dir.join("old-action")).unwrap(), b"");
        assert_eq!(fs::read(dir.join("old-icon")).unwrap(), b"broken");
        assert!(key.save_action(dir, 0, vec!["/bin/true".into()]).is_err());
        assert!(key.save_icon(dir, 16, &source).is_err());
    }

    #[test]
    fn previews_convert_once_until_the_icon_changes() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let icon = dir.join("01.jpg");
        fs::write(&icon, JPEG).unwrap();
        let first = |dir| load(dir).unwrap().swap_remove(0).icon.unwrap();
        let converted = first(dir);
        assert!(Rc::ptr_eq(&converted, &first(dir)));
        let file = File::options().write(true).open(&icon).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        let changed = first(dir);
        assert!(!Rc::ptr_eq(&converted, &changed));
        assert!(Rc::ptr_eq(&changed, &first(dir)));
        fs::write(dir.join("source.jpg"), JPEG).unwrap();
        let mut key = load(dir).unwrap().swap_remove(0);
        key.save_icon(dir, 1, &dir.join("source.jpg")).unwrap();
        let saved = key.icon.unwrap();
        assert!(!Rc::ptr_eq(&changed, &saved) && Rc::ptr_eq(&saved, &first(dir)));
    }
}
