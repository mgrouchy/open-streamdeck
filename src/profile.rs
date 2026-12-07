use open_streamdeck::layout::{KEYS, MUSIC_TOGGLE, REPORT, arguments, child_layout, valid_jpeg};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

const BLANK: &[u8] = include_bytes!("../example/blank.jpg");
const MUSIC_PAUSE: &[u8] = include_bytes!("../assets/music-pause.jpg");

pub struct Key {
    action: Option<Vec<String>>,
    worker: Option<thread::JoinHandle<()>>,
    icon: Option<Vec<u8>>,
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
            let Some([cmd, target]) = key.action.as_deref() else {
                continue;
            };
            if !matches!(cmd.as_str(), "deck:page" | "deck:folder") {
                continue;
            }
            let slot = page.join(format!("{:02}.action", i + 1));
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
    blank: bool,
    playing: bool,
    pub changed: u16,
}

impl Active {
    pub fn new(dir: &Path, keys: Vec<Key>) -> Result<Self, String> {
        let dir = dir.canonicalize().map_err(|e| e.to_string())?;
        let root = family_root(&dir).to_owned();
        Ok(Self {
            root,
            current: dir,
            parents: Vec::new(),
            keys,
            blank: false,
            playing: false,
            changed: 0,
        })
    }

    fn sibling(&self, id: &str) -> Result<PathBuf, String> {
        let library = self.root.parent().ok_or("no profile library")?;
        let mut matches = Vec::new();
        for entry in fs::read_dir(library).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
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
        self.changed = 0;
        for (i, (a, b)) in self.keys.iter_mut().zip(&mut next).enumerate() {
            if a.artwork(self.playing) != b.artwork(self.playing) {
                self.changed |= 1 << i;
            }
            // The same binding stays single-flight across a page change.
            if a.action == b.action {
                b.worker = a.worker.take();
            }
        }
        self.keys = next;
        Ok(())
    }

    pub fn face(&self, i: usize) -> &[u8] {
        if self.blank {
            BLANK
        } else {
            self.keys[i].artwork(self.playing)
        }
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
        if self.blank {
            self.toggle_blank();
            return Ok(true);
        }
        match self.keys[i].action.as_deref().unwrap_or_default() {
            [cmd] if cmd == "deck:blank" => self.toggle_blank(),
            [cmd, id] if cmd == "deck:profile" => {
                let target = self.sibling(id)?;
                self.load_page(&target)?;
                self.root = target.clone();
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
                self.keys[i].press(&self.root);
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
        if playing && self.music_toggle() {
            MUSIC_PAUSE
        } else {
            self.icon.as_deref().unwrap_or(BLANK)
        }
    }

    pub fn press(&mut self, directory: &Path) {
        let Some(args) = &self.action else { return };
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            return;
        }
        let (args, directory) = (args.clone(), directory.to_owned());
        match thread::Builder::new().spawn(move || {
            let exe = if args[0] == "deck:audio" {
                match std::env::current_exe() {
                    Ok(p) => p.with_file_name("deck-audio"),
                    Err(e) => {
                        eprintln!("audio helper: {e}");
                        return;
                    }
                }
            } else {
                args[0].clone().into()
            };
            match Command::new(exe)
                .args(&args[1..])
                .current_dir(directory)
                .stdin(Stdio::null())
                .status()
            {
                Ok(status) if status.success() => (),
                Ok(status) => eprintln!("{}: {status}", args[0]),
                Err(e) => eprintln!("{}: {e}", args[0]),
            }
        }) {
            Ok(worker) => self.worker = Some(worker),
            Err(e) => eprintln!("starting action: {e}"),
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
    fn press_runs_configured_executable() {
        let output =
            std::env::temp_dir().join(format!("open-streamdeck-test-{}", std::process::id()));
        fs::create_dir(&output).unwrap();
        fs::write(output.join("15.action"), "/usr/bin/touch\nit worked\n").unwrap();
        let mut keys = load(&output).unwrap();
        keys[14].press(&output);
        keys[14].worker.take().unwrap().join().unwrap();
        assert!(output.join("it worked").is_file());
        keys[0].press(&output);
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
    }
}
