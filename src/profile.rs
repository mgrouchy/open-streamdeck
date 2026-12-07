use open_streamdeck::layout::{
    KEYS, MUSIC_TOGGLE, REPORT, arguments, child_layout, plugin_dir, valid_jpeg,
};
use std::{
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
};

const BLANK: &[u8] = include_bytes!("../example/blank.jpg");
const MUSIC_PAUSE: &[u8] = include_bytes!("../assets/music-pause.jpg");

pub struct Key {
    action: Option<Vec<String>>,
    worker: Option<Child>,
    icon: Option<Vec<u8>>,
    drawn: Option<Vec<u8>>,
}

fn optional<T>(result: io::Result<T>, path: &Path) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn load(directory: &Path) -> Result<Vec<Key>, String> {
    if !directory.is_dir() {
        return Err(format!("not a profile directory: {}", directory.display()));
    }
    (1..=KEYS)
        .map(|i| {
            let path = directory.join(format!("{i:02}.action"));
            let action = optional(fs::read_to_string(&path), &path)?
                .map(|text| arguments(&text))
                .transpose()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let path = directory.join(format!("{i:02}.jpg"));
            let icon = optional(fs::read(&path), &path)?;
            if icon.as_deref().is_some_and(|v| !valid_jpeg(v)) {
                return Err(format!(
                    "{}: expected a 72x72 JPEG under 64 KiB",
                    path.display()
                ));
            }
            Ok(Key {
                action,
                icon,
                drawn: None,
                worker: None,
            })
        })
        .collect()
}

fn family_root(dir: &Path) -> &Path {
    match dir.parent() {
        Some(parent)
            if dir
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(child_layout)
                && parent.join(REPORT).is_file() =>
        {
            parent
        }
        _ => dir,
    }
}

// Offline validation only: the resident controller loads one page at a time.
pub fn check(directory: &Path) -> Result<usize, String> {
    let start = directory.canonicalize().map_err(|e| e.to_string())?;
    let root = family_root(&start).to_owned();
    let mut pages = vec![start];
    let mut next = 0;
    while let Some(page) = pages.get(next).cloned() {
        next += 1;
        for (i, key) in load(&page)?.iter().enumerate() {
            let slot = page.join(format!("{:02}.action", i + 1));
            if let Some((name, entry)) = key.plugin()
                && !plugin_dir(name).is_some_and(|dir| dir.join(entry).is_file())
            {
                return Err(format!(
                    "{}: plugin {name} is not installed (expected plugins/{name}/{entry})",
                    slot.display()
                ));
            }
            let Some([cmd, target]) = key.action.as_deref() else {
                continue;
            };
            if !matches!(cmd.as_str(), "deck:page" | "deck:folder") {
                continue;
            }
            let dir = root
                .join(target)
                .canonicalize()
                .map_err(|e| format!("{}: {target}: {e}", slot.display()))?;
            if !dir.starts_with(&root) {
                return Err(format!(
                    "{}: {target} is outside the profile",
                    slot.display()
                ));
            }
            if !pages.contains(&dir) {
                pages.push(dir);
            }
        }
    }
    Ok(pages.len())
}

pub struct Active {
    root: PathBuf,
    current: PathBuf,
    parents: Vec<PathBuf>,
    keys: Vec<Key>,
    orphans: Vec<Key>,
    blank: bool,
    playing: bool,
    generation: u32,
    outputs: Vec<Output>,
    pub changed: u16,
}

// A plugin's stdout, tagged with its key and the page generation that started it.
pub type Output = (usize, u32, ChildStdout);

impl Active {
    pub fn new(dir: &Path, keys: Vec<Key>) -> Result<Self, String> {
        let dir = dir.canonicalize().map_err(|e| e.to_string())?;
        let root = family_root(&dir).to_owned();
        let mut active = Self {
            root,
            current: dir,
            parents: Vec::new(),
            keys,
            orphans: Vec::new(),
            blank: false,
            playing: false,
            generation: 0,
            outputs: Vec::new(),
            changed: 0,
        };
        active.start_live();
        Ok(active)
    }

    fn start_live(&mut self) {
        for (i, key) in self.keys.iter_mut().enumerate() {
            if key.plugin().is_some_and(|(_, entry)| entry == "live")
                && let Some(output) = key.start(&self.root, i)
            {
                self.outputs.push((i, self.generation, output));
            }
        }
    }

    pub fn take_outputs(&mut self) -> Vec<Output> {
        std::mem::take(&mut self.outputs)
    }

    // One stdout line from a plugin: "image PATH" draws a 72x72 panel JPEG on its key,
    // "image" alone restores the saved face. Output from an earlier page is ignored.
    pub fn plugin_line(&mut self, slot: usize, generation: u32, line: &str) -> u16 {
        if generation != self.generation {
            return 0;
        }
        let key = &mut self.keys[slot];
        let Some((name, _)) = key.plugin() else {
            return 0;
        };
        let drawn = match line.strip_prefix("image").map(str::trim) {
            Some("") => None,
            Some(path) => {
                let Some(file) = plugin_dir(name).map(|dir| dir.join(path)) else {
                    return 0;
                };
                match fs::read(&file) {
                    Ok(bytes) if valid_jpeg(&bytes) => Some(bytes),
                    Ok(_) => {
                        eprintln!("plugin {name}: {} is not a 72x72 JPEG", file.display());
                        return 0;
                    }
                    Err(e) => {
                        eprintln!("plugin {name}: {}: {e}", file.display());
                        return 0;
                    }
                }
            }
            None => return 0,
        };
        if key.drawn == drawn {
            return 0;
        }
        key.drawn = drawn;
        if self.blank { 0 } else { 1 << slot }
    }

    fn sibling(&self, id: &str) -> Result<PathBuf, String> {
        let library = self.root.parent().ok_or("no profile library")?;
        let mut matches = Vec::new();
        for entry in fs::read_dir(library).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            // Hidden directories are work in progress, such as an interrupted sync.
            if !entry.file_type().map_err(|e| e.to_string())?.is_dir()
                || entry.file_name().as_encoded_bytes().starts_with(b".")
            {
                continue;
            }
            let marker = entry.path().join(open_streamdeck::layout::SOURCE_ID);
            if fs::symlink_metadata(&marker).is_ok_and(|m| m.is_file() && m.len() <= 64)
                && fs::read_to_string(marker).is_ok_and(|s| s.trim().eq_ignore_ascii_case(id))
            {
                matches.push(entry.path());
            }
        }
        match matches.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err(format!(
                "target profile {id} not imported into this library"
            )),
            _ => Err(format!(
                "multiple imported copies of {id}; cannot choose a profile"
            )),
        }
    }

    fn load_page(&mut self, target: &Path) -> Result<(), String> {
        let mut next = load(target)?;
        self.generation += 1;
        self.outputs.clear();
        self.changed = 0;
        for (i, (a, b)) in self.keys.iter_mut().zip(&mut next).enumerate() {
            if a.artwork(self.playing) != b.artwork(self.playing) {
                self.changed |= 1 << i;
            }
            // The same binding stays single-flight across a page change.
            a.stop();
            if a.action == b.action && a.plugin().is_none_or(|(_, entry)| entry == "run") {
                b.worker = a.worker.take();
            }
        }
        let old = std::mem::replace(&mut self.keys, next);
        self.orphans
            .extend(old.into_iter().filter(|k| k.worker.is_some()));
        self.start_live();
        Ok(())
    }

    pub fn face(&self, i: usize) -> &[u8] {
        if self.blank {
            BLANK
        } else {
            self.keys[i].artwork(self.playing)
        }
    }

    // Re-read the active page after an edit; a broken page keeps the old one.
    pub fn reload(&mut self) -> Result<u16, String> {
        let target = self.current.clone();
        self.load_page(&target)?;
        Ok(if self.blank { 0 } else { self.changed })
    }

    pub fn music_state(&mut self, playing: bool) -> u16 {
        let previous = std::mem::replace(&mut self.playing, playing);
        if previous == playing || self.blank {
            return 0;
        }
        let mut changed = 0;
        for (i, key) in self.keys.iter().enumerate() {
            if key.music_toggle() && key.artwork(previous) != key.artwork(playing) {
                changed |= 1 << i;
            }
        }
        changed
    }

    fn toggle_blank(&mut self) {
        self.changed = 0;
        for (i, k) in self.keys.iter().enumerate() {
            if k.artwork(self.playing) != BLANK {
                self.changed |= 1 << i;
            }
        }
        self.blank = !self.blank;
    }

    // A transition consumes the remaining edges even when all faces are identical.
    pub fn press(&mut self, i: usize) -> Result<bool, String> {
        self.orphans.retain_mut(|k| !k.reap());
        for key in &mut self.keys {
            key.reap();
        }
        if self.blank {
            self.toggle_blank();
            return Ok(true);
        }
        match self.keys[i].action.as_deref().unwrap_or_default() {
            [cmd] if cmd == "deck:blank" => self.toggle_blank(),
            [cmd, id] if cmd == "deck:profile" => {
                let target = self.sibling(id)?;
                // Live keys start during the load and must see the new profile.
                let previous = std::mem::replace(&mut self.root, target.clone());
                if let Err(e) = self.load_page(&target) {
                    self.root = previous;
                    return Err(e);
                }
                self.current = target;
                self.parents.clear();
            }
            [cmd] if cmd == "deck:back" => {
                let target = self.parents.last().unwrap_or(&self.root).clone();
                self.load_page(&target)?;
                self.current = target;
                self.parents.pop();
            }
            [cmd, page] if matches!(cmd.as_str(), "deck:page" | "deck:folder") => {
                let target = self
                    .root
                    .join(page)
                    .canonicalize()
                    .map_err(|e| format!("page {page}: {e}"))?;
                if !target.starts_with(&self.root) {
                    return Err("page outside profile".into());
                }
                let folder = cmd == "deck:folder";
                if folder && (target == self.current || self.parents.contains(&target)) {
                    return Err("folder cycle".into());
                }
                self.load_page(&target)?;
                let from = std::mem::replace(&mut self.current, target);
                if folder {
                    self.parents.push(from);
                } else {
                    self.parents.clear();
                }
            }
            _ => {
                if let Some(output) = self.keys[i].press(&self.root, i) {
                    self.outputs.push((i, self.generation, output));
                }
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl Key {
    fn music_toggle(&self) -> bool {
        self.action.as_deref().is_some_and(|a| a == MUSIC_TOGGLE)
    }

    fn artwork(&self, playing: bool) -> &[u8] {
        if let Some(drawn) = &self.drawn {
            drawn
        } else if playing && self.music_toggle() {
            MUSIC_PAUSE
        } else {
            self.icon.as_deref().unwrap_or(BLANK)
        }
    }

    fn reap(&mut self) -> bool {
        let Some(child) = &mut self.worker else {
            return true;
        };
        let name = self.action.as_deref().map_or("action", |a| a[0].as_str());
        match child.try_wait() {
            Ok(None) => return false,
            Ok(Some(status)) if status.success() => (),
            Ok(Some(status)) => eprintln!("{name}: {status}"),
            Err(e) => eprintln!("{name}: {e}"),
        }
        self.worker = None;
        true
    }

    // "run" handles one press; "live" stays up while its page is shown.
    fn plugin(&self) -> Option<(&str, &str)> {
        match self.action.as_deref()? {
            [cmd, name, ..] if cmd == "deck:plugin" => Some((name, "run")),
            [cmd, name, ..] if cmd == "deck:live" => Some((name, "live")),
            _ => None,
        }
    }

    // No waiting thread: a finished child is reaped by a later press.
    fn start(&mut self, directory: &Path, slot: usize) -> Option<ChildStdout> {
        let args = self.action.as_ref()?;
        let mut home = directory.to_owned();
        let (exe, rest) = match (self.plugin(), args[0].strip_prefix("deck:")) {
            (Some((name, entry)), _) => match plugin_dir(name) {
                Some(dir) => {
                    home = dir;
                    (home.join(entry), &args[2..])
                }
                None => {
                    eprintln!("plugin {name}: no plugins directory");
                    return None;
                }
            },
            (None, Some(helper)) => match std::env::current_exe() {
                Ok(p) => (p.with_file_name(format!("deck-{helper}")), &args[1..]),
                Err(e) => {
                    eprintln!("{}: {e}", args[0]);
                    return None;
                }
            },
            (None, None) => (PathBuf::from(&args[0]), &args[1..]),
        };
        let live = args[0] == "deck:live";
        let mut command = Command::new(exe);
        command
            .args(rest)
            .current_dir(home)
            .env("DECK_KEY", (slot + 1).to_string())
            .env("DECK_PROFILE", directory)
            .stdin(if live { Stdio::piped() } else { Stdio::null() });
        if self.plugin().is_some() {
            command.stdout(Stdio::piped());
        }
        if live {
            // Its own group, so stopping it also stops helpers it left running.
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
        }
        #[cfg(debug_assertions)]
        let started = std::time::Instant::now();
        let output = match command.spawn() {
            Ok(mut child) => {
                let output = child.stdout.take();
                self.worker = Some(child);
                output
            }
            Err(e) => {
                eprintln!("{}: {e}", args[0]);
                None
            }
        };
        #[cfg(debug_assertions)]
        eprintln!("{}: spawned in {:?}", args[0], started.elapsed());
        output
    }

    pub fn press(&mut self, directory: &Path, slot: usize) -> Option<ChildStdout> {
        if !self.reap() {
            if let Some(input) = self.worker.as_mut().and_then(|c| c.stdin.as_mut()) {
                let _ = input.write_all(b"press\n");
            }
            return None;
        }
        self.start(directory, slot)
    }

    fn stop(&mut self) {
        if let Some(child) = &mut self.worker
            && child.stdin.take().is_some()
        {
            crate::hid::kill_group(child.id());
            let _ = child.kill();
            let _ = child.wait();
            self.worker = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigate_nested_folders_and_wake_without_dispatching_an_action() {
        let root = std::env::temp_dir().join(format!("mk2-navigation-{}", std::process::id()));
        for name in ["page-02", "folder-01", "folder-02"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join(REPORT), "").unwrap();
        for (file, binding) in [
            ("01.action", "deck:page\npage-02"),
            ("page-02/02.action", "deck:page\n."),
            ("page-02/03.action", "deck:blank"),
            ("page-02/04.action", "deck:folder\nfolder-01"),
            ("folder-01/04.action", "deck:folder\nfolder-02"),
            ("folder-01/05.action", "deck:back"),
            ("folder-02/05.action", "deck:back"),
            ("folder-02/06.action", "deck:page\npage-99"),
        ] {
            fs::write(root.join(file), binding).unwrap();
        }
        let art = include_bytes!("../example/01.jpg");
        for file in ["01.jpg", "page-02/01.jpg", "page-02/09.jpg"] {
            fs::write(root.join(file), art).unwrap();
        }
        assert!(check(&root).unwrap_err().contains("06.action: page-99"));
        fs::remove_file(root.join("folder-02/06.action")).unwrap();
        assert_eq!(check(&root.join("page-02")).unwrap(), 4);
        fs::write(root.join("folder-02/06.action"), "deck:page\npage-99").unwrap();
        let mut p = Active::new(&root, load(&root).unwrap()).unwrap();
        assert!(p.press(0).unwrap());
        assert_eq!(p.changed, 1 << 8); // Key 1 kept its artwork even though its binding changed.
        assert!(p.current.ends_with("page-02"));
        assert!(p.press(2).unwrap() && p.blank);
        assert_eq!(p.changed, 1 | 1 << 8);
        assert!(p.press(1).unwrap() && !p.blank);
        assert!(p.current.ends_with("page-02"));
        assert!(p.press(3).unwrap());
        assert!(p.press(3).unwrap());
        assert!(p.press(5).is_err());
        assert!(p.current.ends_with("folder-02"));
        assert!(p.press(4).unwrap());
        assert!(p.current.ends_with("folder-01"));
        assert!(p.press(4).unwrap());
        assert!(p.current.ends_with("page-02"));
        assert!(p.press(1).unwrap());
        assert_eq!(p.current, p.root);
        let child = root.join("page-02");
        let mut direct = Active::new(&child, load(&child).unwrap()).unwrap();
        assert!(direct.press(1).unwrap());
        assert_eq!(direct.current, p.root);
        assert!(arguments("deck:page\n../outside").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn profile_switch_requires_one_imported_sibling_and_preserves_the_current_page_on_error() {
        let lib = std::env::temp_dir().join(format!("mk2-switch-{}", std::process::id()));
        let src = lib.join("Source");
        let dest = lib.join("Destination");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir(&dest).unwrap();
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        fs::write(src.join("01.action"), format!("deck:profile\n{id}\n")).unwrap();
        let mut p = Active::new(&src, load(&src).unwrap()).unwrap();
        assert!(p.press(0).is_err());
        fs::write(
            dest.join(open_streamdeck::layout::SOURCE_ID),
            id.to_ascii_uppercase(),
        )
        .unwrap();
        fs::write(src.join(open_streamdeck::layout::SOURCE_ID), id).unwrap();
        assert!(p.press(0).is_err());
        assert_eq!(p.root, src.canonicalize().unwrap());
        fs::remove_file(src.join(open_streamdeck::layout::SOURCE_ID)).unwrap();
        assert!(p.press(0).unwrap());
        assert_eq!(p.root, dest.canonicalize().unwrap());
        fs::remove_dir_all(lib).unwrap();
    }

    #[test]
    fn music_notifications_repaint_only_visible_toggles() {
        let root = std::env::temp_dir().join(format!("mk2-playback-{}", std::process::id()));
        let page = root.join("page-02");
        fs::create_dir_all(&page).unwrap();
        let toggle = "/usr/bin/osascript\n-e\ntell application \"Music\" to playpause\n";
        for file in ["06.action", "07.action", "page-02/03.action"] {
            fs::write(root.join(file), toggle).unwrap();
        }
        fs::write(
            root.join("08.action"),
            toggle.replace("playpause", "next track"),
        )
        .unwrap();
        // Identical base images on both pages; only the effective playback faces differ.
        let art = include_bytes!("../example/01.jpg");
        for dir in [&root, &page] {
            for slot in [3, 6, 7, 8] {
                fs::write(dir.join(format!("{slot:02}.jpg")), art).unwrap();
            }
            fs::write(dir.join("01.action"), "deck:blank").unwrap();
        }
        fs::write(root.join("10.action"), "deck:page\npage-02").unwrap();
        let mut p = Active::new(&root, load(&root).unwrap()).unwrap();
        assert!(valid_jpeg(MUSIC_PAUSE));
        assert_eq!(p.face(5), art);
        assert_eq!(p.music_state(true), (1 << 5) | (1 << 6));
        assert_eq!(p.face(5), MUSIC_PAUSE);
        assert_eq!(p.face(7), art);
        assert_eq!(p.music_state(true), 0);
        assert!(p.press(9).unwrap());
        assert_eq!(p.changed, (1 << 2) | (1 << 5) | (1 << 6));
        assert_eq!(p.face(2), MUSIC_PAUSE);
        assert!(p.press(0).unwrap());
        assert_eq!(p.music_state(false), 0);
        assert_eq!(p.face(2), BLANK);
        assert!(p.press(2).unwrap()); // Wake only.
        assert_eq!(p.face(2), art);
        assert_eq!(p.music_state(true), 1 << 2);
        assert_eq!(p.music_state(false), 1 << 2);
        assert_eq!(p.face(2), art);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plugin_runs_in_its_own_directory_with_the_key_and_profile() {
        let base = std::env::temp_dir().join(format!("deck-plugins-{}", std::process::id()));
        let plugin = base.join("plugins/mark");
        let profile = base.join("profile");
        fs::create_dir_all(&plugin).unwrap();
        fs::create_dir(&profile).unwrap();
        let script = "#!/bin/sh\nprintf '%s|%s|%s' \"$1\" \"$DECK_KEY\" \"$DECK_PROFILE\" > out\n";
        fs::write(plugin.join("run"), script).unwrap();
        fs::set_permissions(
            plugin.join("run"),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        // No other test reads this variable.
        unsafe { std::env::set_var("OPEN_STREAMDECK_PLUGINS", base.join("plugins")) };
        fs::write(profile.join("03.action"), "deck:plugin\nmark\ntwo words\n").unwrap();
        fs::write(profile.join("04.action"), "deck:plugin\nabsent\n").unwrap();
        assert!(
            check(&profile)
                .unwrap_err()
                .contains("plugin absent is not installed")
        );
        fs::remove_file(profile.join("04.action")).unwrap();
        assert_eq!(check(&profile).unwrap(), 1);
        let mut keys = load(&profile).unwrap();
        keys[2].press(&profile, 2);
        keys[2].worker.as_mut().unwrap().wait().unwrap();
        assert_eq!(
            fs::read_to_string(plugin.join("out")).unwrap(),
            format!("two words|3|{}", profile.display())
        );
        let live = "#!/bin/sh\n/bin/sleep 300 &\necho $! > helper\necho 'image face.jpg'\nwhile read line; do echo \"$line\" >> presses; done\n";
        fs::write(plugin.join("live"), live).unwrap();
        fs::set_permissions(
            plugin.join("live"),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let art = include_bytes!("../example/01.jpg");
        fs::write(plugin.join("face.jpg"), art).unwrap();
        fs::write(plugin.join("big.jpg"), [0xff, 0xd8, 0xff, 0xd9]).unwrap();
        fs::write(profile.join("05.action"), "deck:live\nmark\n").unwrap();
        assert_eq!(check(&profile).unwrap(), 1);
        let mut p = Active::new(&profile, load(&profile).unwrap()).unwrap();
        let mut outputs = p.take_outputs();
        let (slot, generation, output) = outputs.pop().unwrap();
        assert!(outputs.is_empty() && slot == 4);
        let mut line = String::new();
        io::BufRead::read_line(&mut io::BufReader::new(output), &mut line).unwrap();
        assert_eq!(p.plugin_line(slot, generation + 1, &line), 0);
        assert_eq!(p.plugin_line(2, generation, &line), 1 << 2);
        assert_eq!(p.plugin_line(slot, generation, "image big.jpg"), 0);
        assert_eq!(p.plugin_line(slot, generation, line.trim_end()), 1 << 4);
        assert_eq!(p.plugin_line(slot, generation, &line), 0);
        assert_eq!(p.face(4), art);
        assert_eq!(p.plugin_line(slot, generation, "image"), 1 << 4);
        assert_eq!(p.face(4), BLANK);
        assert!(!p.press(4).unwrap() && p.take_outputs().is_empty());
        for _ in 0..200 {
            if plugin.join("presses").is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            fs::read_to_string(plugin.join("presses")).unwrap(),
            "press\n"
        );
        // Reloading stops the live plugin along with the helper it left running.
        let alive = |file: &str| {
            Command::new("/bin/kill")
                .args(["-0", fs::read_to_string(plugin.join(file)).unwrap().trim()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        fs::copy(plugin.join("helper"), plugin.join("first")).unwrap();
        assert!(alive("first"));
        p.reload().unwrap();
        assert!(!alive("first"));
        assert_eq!(p.take_outputs().len(), 1);
        assert_eq!(p.plugin_line(slot, generation, &line), 0);
        drop(p);
        for bad in [
            "deck:plugin",
            "deck:plugin\n../x",
            "deck:plugin\nUpper",
            "deck:plugin\n",
        ] {
            assert!(arguments(bad).is_err());
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn press_runs_configured_executable() {
        let output =
            std::env::temp_dir().join(format!("open-streamdeck-test-{}", std::process::id()));
        fs::create_dir(&output).unwrap();
        fs::write(output.join("15.action"), "/usr/bin/touch\nit worked\n").unwrap();
        let mut keys = load(&output).unwrap();
        keys[14].press(&output, 14);
        keys[14].worker.as_mut().unwrap().wait().unwrap();
        assert!(keys[14].reap() && keys[14].worker.is_none());
        assert!(output.join("it worked").is_file());
        keys[0].press(&output, 0);
        assert!(keys[0].worker.is_none());
        fs::remove_dir_all(output).unwrap();
    }

    #[test]
    fn literal_arguments_not_shell() {
        assert_eq!(
            arguments("/bin/echo\nhello world\n$HOME; ls\n").unwrap(),
            ["/bin/echo", "hello world", "$HOME; ls"]
        );
        assert!(arguments("").is_err());
        assert!(arguments("echo\nhi").is_err());
        assert!(arguments("/bin/echo\0bad").is_err());
        assert!(arguments("deck:key\n124\ncontrol\nshift\n").is_ok());
        for bad in [
            "deck:key",
            "deck:key\n200",
            "deck:key\n4\nhyper",
            "deck:key\n4\nshift\nshift",
        ] {
            assert!(arguments(bad).is_err());
        }
    }
}
