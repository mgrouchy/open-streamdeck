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
    process::Command,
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

// A change left in progress is rolled back first, so removing a scratch directory
// never loses a key.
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

// One sips run for many icons, which costs little more than one. sips names each output
// after its input. The options are artwork::preview_bmp's; any file without a usable
// output is converted again on its own, so one bad icon cannot fail the others.
fn previews(panels: &[PathBuf]) -> Vec<io::Result<Preview>> {
    if panels.is_empty() {
        return vec![];
    }
    let batch = Scratch::new(&env::temp_dir()).and_then(|out| {
        Command::new("/usr/bin/sips")
            .args(["-Z", "72", "-r", "180", "-s", "format", "bmp"])
            .args(["-p", "72", "72", "--padColor", "181818"])
            .args(panels)
            .arg("--out")
            .arg(&out.0)
            .output()?;
        Ok(out)
    });
    panels
        .iter()
        .map(|panel| {
            let converted = batch.as_ref().ok().and_then(|out| {
                let bmp = out.0.join(panel.file_stem()?).with_extension("bmp");
                Preview::decode(&fs::read(bmp).ok()?).ok()
            });
            converted.map_or_else(|| preview(panel), Ok)
        })
        .collect()
}

// Device, inode, modification time and length. Renames keep it, so moving or swapping
// a key never reconverts its icon.
type Stamp = (u64, u64, SystemTime, u64);

thread_local! {
    // Each conversion spawns sips, so previews live for the editor's lifetime.
    static PREVIEWS: RefCell<HashMap<Stamp, Rc<Preview>>> = RefCell::default();
}

fn stamp(path: &Path) -> io::Result<Stamp> {
    let meta = fs::metadata(path)?;
    Ok((meta.dev(), meta.ino(), meta.modified()?, meta.len()))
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

// Stamped before converting, so a file changed mid-conversion is reconverted next time.
fn icon_stamp(path: &Path) -> io::Result<Option<Stamp>> {
    let Some(bytes) = read_entry(path)? else {
        return Ok(None);
    };
    if !valid_jpeg(&bytes) {
        return Err(io::Error::other("invalid panel JPEG"));
    }
    stamp(path).map(Some)
}

pub fn load(dir: &Path) -> io::Result<Vec<Key>> {
    fs::read_dir(dir)?.filter_map(Result::ok).for_each(sweep);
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
        if let Err(e) = key.load_action(&dir.join(format!("{n:02}.action"))) {
            key.action_error = Some(e.to_string());
        }
        let icon = dir.join(format!("{n:02}.jpg"));
        match icon_stamp(&icon) {
            Ok(None) => (),
            Ok(Some(stamp)) => match PREVIEWS.with_borrow(|p| p.get(&stamp).cloned()) {
                Some(cached) => key.icon = Some(cached),
                None => convert.push((index, icon, stamp)),
            },
            Err(e) => key.icon_error = Some(e.to_string()),
        }
        key.source = dir.join(format!("{n:02}.source.json")).is_file();
        keys.push(key);
    }
    let panels: Vec<_> = convert.iter().map(|(_, path, _)| path.clone()).collect();
    for ((index, _, stamp), icon) in convert.into_iter().zip(previews(&panels)) {
        match icon {
            Ok(icon) => {
                let icon = Rc::new(icon);
                PREVIEWS.with_borrow_mut(|p| p.insert(stamp, icon.clone()));
                keys[index].icon = Some(icon)
            }
            Err(e) => keys[index].icon_error = Some(e.to_string()),
        }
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
    let destination = slot_path(dir, n, "action")?;
    let args = command(lines)?;
    let scratch = Scratch::new(dir)?;
    let temp = scratch.0.join("command");
    fs::write(&temp, format!("{}\n", args.join("\n")))?;
    publish(dir, &temp, &destination)
}

// A panel JPEG converted from an image, ready to save.
pub struct Icon {
    _scratch: Scratch,
    temp: PathBuf,
    preview: Rc<Preview>,
    stamp: Stamp,
}

pub fn convert_icon(dir: &Path, image: &Path) -> io::Result<Icon> {
    let scratch = Scratch::new(dir)?;
    let temp = scratch.0.join("icon.jpg");
    artwork::panel_jpeg(image, &temp)?;
    let preview = Rc::new(preview(&temp)?);
    // Rename keeps the stamp; taking it from the private temp file avoids racing other writers.
    let stamp = stamp(&temp)?;
    Ok(Icon {
        _scratch: scratch,
        temp,
        preview,
        stamp,
    })
}

pub fn save_icon(dir: &Path, n: usize, icon: &Icon) -> io::Result<()> {
    publish(dir, &icon.temp, &slot_path(dir, n, "jpg")?)?;
    PREVIEWS.with_borrow_mut(|p| p.insert(icon.stamp, icon.preview.clone()));
    Ok(())
}

pub fn remove(dir: &Path, n: usize, what: &str) -> io::Result<()> {
    let extension = match what {
        "action" => "action",
        "icon" => "jpg",
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected action or icon",
            ));
        }
    };
    fs::remove_file(slot_path(dir, n, extension)?).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => io::Error::new(e.kind(), format!("Key {n:02} has no {what}")),
        _ => e,
    })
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
        let keys = keys.unwrap();
        assert_eq!(keys.len(), KEYS);
        assert_eq!(keys[0].args, ["relative", "literal arg", ""]);
        assert!(keys[0].icon.is_some() && keys[0].summary().contains("Invalid action"));
        assert!(keys[1].icon.is_none() && keys[1].summary().contains("Invalid icon"));
        assert_eq!(keys[1].args, ["/bin/echo", "hello"]);
        assert!(!keys[2].invalid());
        remove(dir, 1, "action").unwrap();
        remove(dir, 2, "icon").unwrap();
        let keys = load(dir).unwrap();
        assert!(!keys[0].invalid() && !keys[1].invalid());
        assert!(!dir.join("01.action").exists() && !dir.join("02.jpg").exists());
        let missing = remove(dir, 2, "icon").unwrap_err().to_string();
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
        assert!(load(&page).unwrap()[0].summary().contains("plugin.other"));
        let keys = load(dir).unwrap();
        assert!(
            keys[0]
                .summary()
                .contains("Needs replacement: plugin.current")
        );
        assert_eq!(keys[1].summary(), "No action");
        assert_eq!(
            keys[0].with_action(vec!["/bin/true".into()]).summary(),
            "/bin/true"
        );
        save_action(dir, 1, &["/bin/true".into()]).unwrap();
        assert_eq!(load(dir).unwrap()[0].summary(), "/bin/true");
        remove(dir, 1, "action").unwrap();
        assert!(load(dir).unwrap()[0].summary().contains("plugin.current"));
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
        // A change the editor left in progress is rolled back from its journal, not deleted.
        let pending = stale.join("pending");
        fs::create_dir(&pending).unwrap();
        fs::write(pending.join("keys"), "01\n02\n").unwrap();
        fs::write(pending.join("01.action"), "/bin/true\n").unwrap();
        fs::write(dir.join("01.action"), "/bin/half-moved\n").unwrap();
        fs::write(dir.join("02.action"), "/bin/half-moved\n").unwrap();
        fs::create_dir(&live).unwrap();
        fs::create_dir(live.join("pending")).unwrap();
        let keys = load(dir).unwrap();
        assert!(!stale.exists() && live.join("pending").exists());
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
            key(dir).summary().contains("Invalid action")
                && key(dir).summary().contains("Invalid icon")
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
        let icon = convert_icon(dir, &dir.join("source.jpg")).unwrap();
        save_icon(dir, 1, &icon).unwrap();
        let saved = first(dir);
        assert!(!Rc::ptr_eq(&changed, &saved) && Rc::ptr_eq(&saved, &icon.preview));
    }

    // One sips run converts a layout's icons; a bad one is reported on its own key.
    #[test]
    fn previews_convert_in_one_batch_and_fail_per_icon() {
        let profile = Scratch::new(&env::temp_dir()).unwrap();
        let dir = &profile.0;
        let eoi = JPEG.len() - 2;
        // Valid framing, but the scan data is gone: it passes the check, not the decoder.
        let mut corrupt = JPEG[..JPEG.windows(2).position(|w| w == [0xff, 0xda]).unwrap()].to_vec();
        corrupt.extend_from_slice(&JPEG[eoi..]);
        assert!(valid_jpeg(&corrupt));
        for n in [1, 2, 3, 4, 5, 6] {
            fs::write(
                dir.join(format!("{n:02}.jpg")),
                if n == 3 { &corrupt[..] } else { JPEG },
            )
            .unwrap();
        }
        // Distinct files, so none of them is cached already.
        let mut tweak = JPEG.to_vec();
        tweak.insert(eoi, 0);
        fs::write(dir.join("06.jpg"), &tweak).unwrap();
        let keys = read(dir).unwrap();
        for (i, key) in keys[..6].iter().enumerate() {
            assert_eq!(key.icon.is_some(), i != 2, "{}", key.summary());
            assert_eq!(key.invalid(), i == 2, "{}", key.summary());
        }
        let alone = preview(&dir.join("01.jpg")).unwrap();
        let batched = keys[0].icon.as_ref().unwrap();
        assert_eq!(alone.pixels(), batched.pixels());
    }
}
