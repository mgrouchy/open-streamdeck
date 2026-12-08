use open_streamdeck::layout::{
    Binding, KEYS, MUSIC_TOGGLE, SOURCE_ID, arguments, family_root, plugin_dir, read_id, slot_file,
    valid_jpeg,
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
            let path = slot_file(directory, i, "action");
            let action = optional(fs::read_to_string(&path), &path)?
                .map(|text| arguments(&text))
                .transpose()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let path = slot_file(directory, i, "jpg");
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

// A plugin's executable: "run" handles one press; "live" stays up while its page is shown.
fn entry(live: bool) -> &'static str {
    if live { "live" } else { "run" }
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
            let slot = slot_file(&page, i + 1, "action");
            let target = match key.binding() {
                Some(Binding::Plugin { name, live, .. }) => {
                    let entry = entry(live);
                    if !plugin_dir(name).is_some_and(|dir| dir.join(entry).is_file()) {
                        return Err(format!(
                            "{}: plugin {name} is not installed (expected plugins/{name}/{entry})",
                            slot.display()
                        ));
                    }
                    continue;
                }
                Some(Binding::Page(target) | Binding::Folder(target)) => target,
                _ => continue,
            };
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
    // Backlight percent while awake, and whether the deck still has to be told.
    brightness: u8,
    relight: bool,
    playing: bool,
    generation: u32,
    outputs: Vec<Output>,
}

// A plugin's stdout, tagged with its key and the page generation that started it.
pub type Output = (usize, u32, ChildStdout);

// Where a navigation key leads.
struct Place {
    root: PathBuf,
    current: PathBuf,
    parents: Vec<PathBuf>,
}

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
            brightness: 100,
            relight: false,
            playing: false,
            generation: 0,
            outputs: Vec::new(),
        };
        active.start_live();
        Ok(active)
    }

    fn start_live(&mut self) {
        for (i, key) in self.keys.iter_mut().enumerate() {
            if key.live()
                && let Some(output) = key.start(&self.root, i)
            {
                self.outputs.push((i, self.generation, output));
            }
        }
    }

    pub fn take_outputs(&mut self) -> Vec<Output> {
        std::mem::take(&mut self.outputs)
    }

    // A blank deck shows none of the key faces, so none of them needs a repaint.
    fn shown(&self, changed: u16) -> u16 {
        if self.blank { 0 } else { changed }
    }

    // One stdout line from a plugin: "image PATH" draws a 72x72 panel JPEG on its key,
    // "image" alone restores the saved face. Output from an earlier page is ignored.
    pub fn plugin_line(&mut self, slot: usize, generation: u32, line: &str) -> u16 {
        if generation != self.generation {
            return 0;
        }
        let key = &mut self.keys[slot];
        let Some(Binding::Plugin { name, .. }) = key.binding() else {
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
        self.shown(1 << slot)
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
            if read_id(&entry.path(), SOURCE_ID).is_some_and(|s| s.eq_ignore_ascii_case(id)) {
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

    // Where a navigation binding leads, or None for any other binding. Changes nothing.
    fn destination(&self, binding: Option<Binding>) -> Result<Option<Place>, String> {
        let within = |current, parents| Place {
            root: self.root.clone(),
            current,
            parents,
        };
        Ok(Some(match binding {
            Some(Binding::Profile(id)) => {
                let root = self.sibling(id)?;
                Place {
                    current: root.clone(),
                    root,
                    parents: Vec::new(),
                }
            }
            Some(Binding::Back) => {
                let mut parents = self.parents.clone();
                let current = parents.pop().unwrap_or_else(|| self.root.clone());
                within(current, parents)
            }
            Some(Binding::Page(page)) => within(self.page(page)?, Vec::new()),
            Some(Binding::Folder(folder)) => {
                let target = self.page(folder)?;
                if target == self.current || self.parents.contains(&target) {
                    return Err("folder cycle".into());
                }
                let mut parents = self.parents.clone();
                parents.push(self.current.clone());
                within(target, parents)
            }
            _ => return Ok(None),
        }))
    }

    fn page(&self, name: &str) -> Result<PathBuf, String> {
        let target = self
            .root
            .join(name)
            .canonicalize()
            .map_err(|e| format!("page {name}: {e}"))?;
        if !target.starts_with(&self.root) {
            return Err("page outside profile".into());
        }
        Ok(target)
    }

    // Nothing changes unless the destination page loads.
    fn go(&mut self, place: Place) -> Result<u16, String> {
        let next = load(&place.current)?;
        self.root = place.root;
        self.current = place.current;
        self.parents = place.parents;
        Ok(self.show(next))
    }

    // Replace the page's keys and start its live plugins. Returns the faces that changed.
    fn show(&mut self, mut next: Vec<Key>) -> u16 {
        self.generation += 1;
        self.outputs.clear();
        let mut changed = 0;
        for (i, (a, b)) in self.keys.iter_mut().zip(&mut next).enumerate() {
            if a.artwork(self.playing) != b.artwork(self.playing) {
                changed |= 1 << i;
            }
            // The same binding stays single-flight across a page change.
            a.stop();
            if a.action == b.action && !a.live() {
                b.worker = a.worker.take();
            }
        }
        let old = std::mem::replace(&mut self.keys, next);
        self.orphans
            .extend(old.into_iter().filter(|k| k.worker.is_some()));
        self.start_live();
        changed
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
        let next = load(&self.current)?;
        let changed = self.show(next);
        Ok(self.shown(changed))
    }

    pub fn music_state(&mut self, playing: bool) -> u16 {
        let previous = std::mem::replace(&mut self.playing, playing);
        if previous == playing {
            return 0;
        }
        let mut changed = 0;
        for (i, key) in self.keys.iter().enumerate() {
            if key.music_toggle() && key.artwork(previous) != key.artwork(playing) {
                changed |= 1 << i;
            }
        }
        self.shown(changed)
    }

    // Every face that is not already blank changes, in either direction.
    fn toggle_blank(&mut self) -> u16 {
        let mut changed = 0;
        for (i, k) in self.keys.iter().enumerate() {
            if k.artwork(self.playing) != BLANK {
                changed |= 1 << i;
            }
        }
        self.blank = !self.blank;
        self.relight = true;
        changed
    }

    // The backlight the deck should have: off while blank.
    pub fn light(&self) -> u8 {
        if self.blank { 0 } else { self.brightness }
    }

    // The backlight to send after a press that changed it.
    pub fn take_light(&mut self) -> Option<u8> {
        std::mem::take(&mut self.relight).then(|| self.light())
    }

    // Some(faces that changed) when the key changed the layout, None when it ran its
    // action. A layout change consumes the report's remaining edges even when all faces
    // are identical.
    pub fn press(&mut self, i: usize) -> Result<Option<u16>, String> {
        self.orphans.retain_mut(|k| !k.reap());
        for key in &mut self.keys {
            key.reap();
        }
        let binding = self.keys[i].binding();
        if self.blank || binding == Some(Binding::Blank) {
            return Ok(Some(self.toggle_blank()));
        }
        if let Some(Binding::Brightness(light)) = binding {
            self.brightness = light.apply(self.brightness);
            self.relight = true;
            return Ok(None);
        }
        let Some(place) = self.destination(binding)? else {
            if let Some(output) = self.keys[i].press(&self.root, i) {
                self.outputs.push((i, self.generation, output));
            }
            return Ok(None);
        };
        self.go(place).map(Some)
    }
}

// Live plugins and the helpers they started end with the controller.
impl Drop for Active {
    fn drop(&mut self) {
        for key in &mut self.keys {
            key.stop();
        }
    }
}

// How a started key talks to the controller.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    // Runs and exits; its output is not read.
    Action,
    // May draw its key through stdout.
    Plugin,
    // Also reads presses on stdin, and owns a process group stopped with its page.
    Live,
}

impl Key {
    fn binding(&self) -> Option<Binding<'_>> {
        Binding::parse(self.action.as_deref()?)
    }

    fn live(&self) -> bool {
        matches!(self.binding(), Some(Binding::Plugin { live: true, .. }))
    }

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

    // No waiting thread: a finished child is reaped by a later press.
    fn start(&mut self, profile: &Path, slot: usize) -> Option<ChildStdout> {
        let action = self.action.as_deref()?;
        let helper = |name: &str| match std::env::current_exe() {
            Ok(p) => Some(p.with_file_name(name)),
            Err(e) => {
                eprintln!("{}: {e}", action[0]);
                None
            }
        };
        let (exe, args, cwd, mode) = match Binding::parse(action)? {
            Binding::Plugin { name, live, args } => {
                let Some(dir) = plugin_dir(name) else {
                    eprintln!("plugin {name}: no plugins directory");
                    return None;
                };
                let mode = if live { Mode::Live } else { Mode::Plugin };
                (dir.join(entry(live)), args, dir, mode)
            }
            Binding::Audio(_) => (
                helper("deck-audio")?,
                &action[1..],
                profile.into(),
                Mode::Action,
            ),
            // deck-key reads the whole action with the shared grammar.
            Binding::Key { .. } | Binding::Text(_) | Binding::Media(_) => {
                (helper("deck-key")?, action, profile.into(), Mode::Action)
            }
            Binding::Exec(args) => (
                PathBuf::from(&args[0]),
                &args[1..],
                profile.into(),
                Mode::Action,
            ),
            // Navigation belongs to the page.
            _ => return None,
        };
        let live = mode == Mode::Live;
        let mut command = Command::new(exe);
        command
            .args(args)
            .current_dir(cwd)
            .env("DECK_KEY", (slot + 1).to_string())
            .env("DECK_PROFILE", profile)
            .stdin(if live { Stdio::piped() } else { Stdio::null() });
        if mode != Mode::Action {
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
                eprintln!("{}: {e}", action[0]);
                None
            }
        };
        #[cfg(debug_assertions)]
        eprintln!("{}: spawned in {:?}", action[0], started.elapsed());
        output
    }

    pub fn press(&mut self, profile: &Path, slot: usize) -> Option<ChildStdout> {
        if !self.reap() {
            if let Some(input) = self.worker.as_mut().and_then(|c| c.stdin.as_mut()) {
                let _ = input.write_all(b"press\n");
            }
            return None;
        }
        self.start(profile, slot)
    }

    // Only a live plugin is stopped; anything else finishes on its own.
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
    use open_streamdeck::{layout::REPORT, testing::TempDir};

    #[test]
    fn navigate_nested_folders_and_wake_without_dispatching_an_action() {
        let root = TempDir::new("mk2-navigation");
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
        // Key 1 kept its artwork even though its binding changed.
        assert_eq!(p.press(0).unwrap(), Some(1 << 8));
        assert!(p.current.ends_with("page-02"));
        assert_eq!(p.press(2).unwrap(), Some(1 | 1 << 8));
        assert!(p.blank);
        assert_eq!(p.press(1).unwrap(), Some(1 | 1 << 8));
        assert!(!p.blank && p.current.ends_with("page-02"));
        assert!(p.press(3).unwrap().is_some());
        assert!(p.press(3).unwrap().is_some());
        assert_eq!(p.parents.len(), 2);
        assert!(p.press(5).is_err());
        assert!(p.current.ends_with("folder-02") && p.parents.len() == 2);
        assert!(p.press(4).unwrap().is_some());
        assert!(p.current.ends_with("folder-01"));
        assert!(p.press(4).unwrap().is_some());
        assert!(p.current.ends_with("page-02") && p.parents.is_empty());
        assert!(p.press(1).unwrap().is_some());
        assert_eq!(p.current, p.root);
        let child = root.join("page-02");
        let mut direct = Active::new(&child, load(&child).unwrap()).unwrap();
        assert!(direct.press(1).unwrap().is_some());
        assert_eq!(direct.current, p.root);
        assert!(arguments("deck:page\n../outside").is_err());
    }

    #[test]
    fn profile_switch_requires_one_imported_sibling_and_preserves_the_current_page_on_error() {
        let lib = TempDir::new("mk2-switch");
        let src = lib.join("Source");
        let dest = lib.join("Destination");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dest).unwrap();
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        fs::write(src.join("01.action"), format!("deck:profile\n{id}\n")).unwrap();
        let mut p = Active::new(&src, load(&src).unwrap()).unwrap();
        assert!(p.press(0).is_err());
        fs::write(dest.join(SOURCE_ID), id.to_ascii_uppercase()).unwrap();
        fs::write(src.join(SOURCE_ID), id).unwrap();
        assert!(p.press(0).is_err());
        assert_eq!(p.root, src.canonicalize().unwrap());
        fs::remove_file(src.join(SOURCE_ID)).unwrap();
        // A destination that fails to load changes nothing.
        fs::write(dest.join("02.action"), "relative").unwrap();
        assert!(p.press(0).unwrap_err().contains("02.action"));
        assert_eq!(p.root, src.canonicalize().unwrap());
        assert_eq!(p.current, p.root);
        fs::remove_file(dest.join("02.action")).unwrap();
        assert!(p.press(0).unwrap().is_some());
        assert_eq!(p.root, dest.canonicalize().unwrap());
        assert_eq!(p.current, p.root);
    }

    #[test]
    fn music_notifications_repaint_only_visible_toggles() {
        let root = TempDir::new("mk2-playback");
        let page = root.join("page-02");
        fs::create_dir(&page).unwrap();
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
        for dir in [&root, page.as_path()] {
            for slot in [3, 6, 7, 8] {
                fs::write(slot_file(dir, slot, "jpg"), art).unwrap();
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
        assert_eq!(p.press(9).unwrap(), Some((1 << 2) | (1 << 5) | (1 << 6)));
        assert_eq!(p.face(2), MUSIC_PAUSE);
        assert!(p.press(0).unwrap().is_some());
        assert_eq!(p.music_state(false), 0);
        assert_eq!(p.face(2), BLANK);
        assert!(p.press(2).unwrap().is_some()); // Wake only.
        assert_eq!(p.face(2), art);
        assert_eq!(p.music_state(true), 1 << 2);
        assert_eq!(p.music_state(false), 1 << 2);
        assert_eq!(p.face(2), art);
    }

    // A plugin directory under the shared plugin base, named like a plugin, holding
    // executable scripts.
    fn install(scripts: &[(&str, &str)]) -> (TempDir, String) {
        static BASE: std::sync::Once = std::sync::Once::new();
        // Every test sets the same value, and only once, so tests can run in parallel.
        BASE.call_once(|| unsafe {
            std::env::set_var(
                "OPEN_STREAMDECK_PLUGINS",
                std::env::temp_dir().canonicalize().unwrap(),
            )
        });
        let dir = TempDir::new("deck-plugin");
        for (file, script) in scripts {
            fs::write(dir.join(file), script).unwrap();
            fs::set_permissions(
                dir.join(file),
                std::os::unix::fs::PermissionsExt::from_mode(0o700),
            )
            .unwrap();
        }
        let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(plugin_dir(&name).as_deref(), Some(&*dir));
        (dir, name)
    }

    // Starts a helper in its group, records its pid, draws face.jpg, then logs presses.
    const LIVE: &str = "#!/bin/sh\n/bin/sleep 300 &\necho $! > helper\necho 'image face.jpg'\nwhile read line; do echo \"$line\" >> presses; done\n";

    fn first_line(output: ChildStdout) -> String {
        let mut line = String::new();
        io::BufRead::read_line(&mut io::BufReader::new(output), &mut line).unwrap();
        line
    }

    fn eventually(done: impl Fn() -> bool) -> bool {
        (0..200).any(|_| {
            done() || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        })
    }

    fn alive(pid: &str) -> bool {
        Command::new("/bin/kill")
            .args(["-0", pid.trim()])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    // A live plugin in a profile with a face to draw and a run plugin beside it.
    fn live_profile() -> (TempDir, TempDir, Active) {
        let (plugin, name) = install(&[("live", LIVE), ("run", "#!/bin/sh\n")]);
        fs::write(plugin.join("face.jpg"), include_bytes!("../example/01.jpg")).unwrap();
        fs::write(plugin.join("big.jpg"), [0xff, 0xd8, 0xff, 0xd9]).unwrap();
        let profile = TempDir::new("deck-live-profile");
        fs::write(profile.join("03.action"), format!("deck:plugin\n{name}\n")).unwrap();
        fs::write(profile.join("05.action"), format!("deck:live\n{name}\n")).unwrap();
        assert_eq!(check(&profile).unwrap(), 1);
        let p = Active::new(&profile, load(&profile).unwrap()).unwrap();
        (plugin, profile, p)
    }

    #[test]
    fn run_plugin_gets_its_arguments_key_and_profile_in_its_own_directory() {
        let script = "#!/bin/sh\nprintf '%s|%s|%s' \"$1\" \"$DECK_KEY\" \"$DECK_PROFILE\" > out\n";
        let (plugin, name) = install(&[("run", script)]);
        let profile = TempDir::new("deck-run-profile");
        fs::write(
            profile.join("03.action"),
            format!("deck:plugin\n{name}\ntwo words\n"),
        )
        .unwrap();
        fs::write(profile.join("04.action"), "deck:plugin\nabsent\n").unwrap();
        assert!(
            check(&profile)
                .unwrap_err()
                .contains("plugin absent is not installed")
        );
        fs::remove_file(profile.join("04.action")).unwrap();
        fs::write(profile.join("04.action"), format!("deck:live\n{name}\n")).unwrap();
        assert!(check(&profile).unwrap_err().contains("/live)"));
        fs::remove_file(profile.join("04.action")).unwrap();
        assert_eq!(check(&profile).unwrap(), 1);
        let mut keys = load(&profile).unwrap();
        assert!(keys[2].press(&profile, 2).is_some());
        keys[2].worker.as_mut().unwrap().wait().unwrap();
        assert_eq!(
            fs::read_to_string(plugin.join("out")).unwrap(),
            format!("two words|3|{}", profile.display())
        );
    }

    #[test]
    fn plugin_lines_draw_only_valid_images_from_the_current_page() {
        let (_plugin, _profile, mut p) = live_profile();
        let mut outputs = p.take_outputs();
        let (slot, generation, output) = outputs.pop().unwrap();
        assert!(outputs.is_empty() && slot == 4);
        let line = first_line(output);
        assert_eq!(p.plugin_line(slot, generation + 1, &line), 0);
        assert_eq!(p.plugin_line(2, generation, &line), 1 << 2);
        assert_eq!(p.plugin_line(0, generation, &line), 0);
        assert_eq!(p.plugin_line(slot, generation, "image big.jpg"), 0);
        assert_eq!(p.plugin_line(slot, generation, "image absent.jpg"), 0);
        assert_eq!(p.plugin_line(slot, generation, "other"), 0);
        assert_eq!(p.plugin_line(slot, generation, line.trim_end()), 1 << 4);
        assert_eq!(p.plugin_line(slot, generation, &line), 0);
        assert_eq!(p.face(4), include_bytes!("../example/01.jpg"));
        assert_eq!(p.plugin_line(slot, generation, "image"), 1 << 4);
        assert_eq!(p.face(4), BLANK);
    }

    #[test]
    fn brightness_keys_and_sleep_set_the_backlight() {
        let profile = TempDir::new("mk2-brightness");
        for (file, action) in [
            ("01.action", "deck:brightness\n-30"),
            ("02.action", "deck:brightness\n100"),
            ("03.action", "deck:blank"),
        ] {
            fs::write(profile.join(file), action).unwrap();
        }
        let mut p = Active::new(&profile, load(&profile).unwrap()).unwrap();
        assert_eq!((p.light(), p.take_light()), (100, None));
        assert_eq!(p.press(0).unwrap(), None);
        assert_eq!(p.take_light(), Some(70));
        assert_eq!(p.take_light(), None);
        p.press(2).unwrap();
        assert_eq!(p.take_light(), Some(0));
        // The waking press only wakes, back to the level before sleep.
        p.press(1).unwrap();
        assert_eq!(p.take_light(), Some(70));
        p.press(1).unwrap();
        assert_eq!(p.take_light(), Some(100));
    }

    #[test]
    fn a_blank_deck_repaints_nothing_a_plugin_draws() {
        let (_plugin, profile, mut p) = live_profile();
        fs::write(profile.join("01.action"), "deck:blank").unwrap();
        assert_eq!(p.reload().unwrap(), 0);
        let (slot, generation, output) = p.take_outputs().pop().unwrap();
        let line = first_line(output);
        assert!(p.press(0).unwrap().is_some() && p.blank);
        assert_eq!(p.plugin_line(slot, generation, &line), 0);
        assert_eq!(p.face(slot), BLANK);
        assert_eq!(p.reload().unwrap(), 0);
    }

    #[test]
    fn presses_are_forwarded_to_a_running_live_plugin() {
        let (plugin, _profile, mut p) = live_profile();
        let (slot, _, output) = p.take_outputs().pop().unwrap();
        // Read it: a closed pipe would end the plugin at its first line.
        first_line(output);
        assert_eq!(p.press(slot).unwrap(), None);
        assert!(p.take_outputs().is_empty());
        assert!(eventually(|| plugin.join("presses").is_file()));
        assert_eq!(
            fs::read_to_string(plugin.join("presses")).unwrap(),
            "press\n"
        );
    }

    #[test]
    fn live_plugins_stop_with_their_helpers_on_reload_and_drop() {
        let (plugin, _profile, mut p) = live_profile();
        let (slot, generation, output) = p.take_outputs().pop().unwrap();
        let line = first_line(output);
        let first = fs::read_to_string(plugin.join("helper")).unwrap();
        assert!(alive(&first));
        p.reload().unwrap();
        assert!(eventually(|| !alive(&first)));
        let (_, _, output) = p.take_outputs().pop().unwrap();
        assert_eq!(p.plugin_line(slot, generation, &line), 0);
        first_line(output);
        let second = fs::read_to_string(plugin.join("helper")).unwrap();
        assert!(second != first && alive(&second));
        drop(p);
        assert!(eventually(|| !alive(&second)));
    }

    #[test]
    fn a_switched_profile_starts_its_live_plugins_in_the_new_profile() {
        let script = "#!/bin/sh\nprintf '%s' \"$DECK_PROFILE\" > profile\necho\nread line\n";
        let (plugin, name) = install(&[("live", script)]);
        let lib = TempDir::new("deck-live-switch");
        let (src, dest) = (lib.join("Source"), lib.join("Destination"));
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dest).unwrap();
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        fs::write(dest.join(SOURCE_ID), id).unwrap();
        fs::write(src.join("01.action"), format!("deck:profile\n{id}\n")).unwrap();
        fs::write(dest.join("02.action"), format!("deck:live\n{name}\n")).unwrap();
        let mut p = Active::new(&src, load(&src).unwrap()).unwrap();
        assert!(p.take_outputs().is_empty());
        assert!(p.press(0).unwrap().is_some());
        let (slot, _, output) = p.take_outputs().pop().unwrap();
        assert_eq!((slot, first_line(output).as_str()), (1, "\n"));
        assert_eq!(
            fs::read_to_string(plugin.join("profile")).unwrap(),
            dest.canonicalize().unwrap().display().to_string()
        );
    }

    #[test]
    fn load_rejects_invalid_plugin_names() {
        let profile = TempDir::new("deck-bad-plugin");
        for bad in [
            "deck:plugin",
            "deck:plugin\n../x",
            "deck:plugin\nUpper",
            "deck:live\n",
        ] {
            fs::write(profile.join("01.action"), bad).unwrap();
            let Err(e) = load(&profile) else {
                panic!("{bad:?} loaded");
            };
            assert!(e.contains("01.action"), "{bad:?}");
        }
    }

    #[test]
    fn press_runs_configured_executable() {
        let output = TempDir::new("open-streamdeck-test");
        fs::write(output.join("15.action"), "/usr/bin/touch\nit worked\n").unwrap();
        let mut keys = load(&output).unwrap();
        keys[14].press(&output, 14);
        keys[14].worker.as_mut().unwrap().wait().unwrap();
        assert!(keys[14].reap() && keys[14].worker.is_none());
        assert!(output.join("it worked").is_file());
        assert!(keys[0].press(&output, 0).is_none());
        assert!(keys[0].worker.is_none());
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
