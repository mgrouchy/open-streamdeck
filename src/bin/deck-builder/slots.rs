use super::model::{Scratch, publish, sync_dir};
use open_streamdeck::layout::KEYS;
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

// Everything that belongs to one key travels together.
pub const PARTS: [&str; 3] = ["action", "jpg", "source.json"];

fn part(dir: &Path, n: usize, ext: &str) -> PathBuf {
    dir.join(format!("{n:02}.{ext}"))
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn occupied(dir: &Path, n: usize) -> io::Result<bool> {
    for ext in PARTS {
        if exists(&part(dir, n, ext))? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

// Moves a file to a name that must be free. Linking first means an existing
// destination is never replaced, and a crash leaves two names, never none.
fn place(from: &Path, to: &Path) -> io::Result<()> {
    match fs::hard_link(from, to) {
        Ok(()) => fs::remove_file(from),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        // Filesystems without hard links.
        Err(_) if !exists(to)? => fs::rename(from, to),
        Err(e) => Err(e),
    }
}

// A link where possible, so snapshots are free and keep the preview cache warm.
fn keep(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to).or_else(|_| fs::copy(from, to).map(|_| ()))
}

// Staged files are named FROM-TO.EXT while a move is in flight.
fn staged(name: &str) -> Option<(usize, usize, &str)> {
    let (slots, ext) = name.split_once('.')?;
    let (from, to) = slots.split_once('-')?;
    let slot = |s: &str| {
        s.parse()
            .ok()
            .filter(|n| s.len() == 2 && (1..=KEYS).contains(n))
    };
    Some((
        slot(from)?,
        slot(to)?,
        PARTS.into_iter().find(|&e| e == ext)?,
    ))
}

// Puts each staged key file at its destination or, if that is taken, back where
// it came from. True when nothing is left in the scratch directory to keep.
pub fn recover(dir: &Path, scratch: &Path) -> bool {
    let entries = match fs::read_dir(scratch) {
        Ok(entries) => entries,
        Err(e) => return e.kind() == io::ErrorKind::NotFound,
    };
    let mut clean = true;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some((from, to, ext)) = name.to_str().and_then(staged) else {
            continue;
        };
        let path = entry.path();
        let placed = [to, from].into_iter().any(|n| {
            let dest = part(dir, n, ext);
            if same_file(&path, &dest) {
                return fs::remove_file(&path).is_ok();
            }
            place(&path, &dest).is_ok()
        });
        clean &= placed;
    }
    let _ = sync_dir(dir);
    clean
}

fn check(n: usize) -> io::Result<()> {
    if (1..=KEYS).contains(&n) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid key number",
        ))
    }
}

// Moves key `a` to `b`, swapping when `b` is occupied. Returns what happened.
pub fn exchange(dir: &Path, a: usize, b: usize) -> io::Result<String> {
    check(a)?;
    check(b)?;
    let (full_a, full_b) = (occupied(dir, a)?, occupied(dir, b)?);
    if a == b || !full_a && !full_b {
        return Err(io::Error::other(format!(
            "Key {a:02} is empty; nothing to move"
        )));
    }
    let scratch = Scratch::new(dir)?;
    let hold = |ext| scratch.0.join(format!("{a:02}-{b:02}.{ext}"));
    for ext in PARTS {
        if exists(&part(dir, a, ext))? {
            place(&part(dir, a, ext), &hold(ext))?
        }
    }
    sync_dir(&scratch.0)?;
    sync_dir(dir)?;
    for ext in PARTS {
        if exists(&part(dir, b, ext))? {
            place(&part(dir, b, ext), &part(dir, a, ext))?
        }
    }
    sync_dir(dir)?;
    for ext in PARTS {
        if exists(&hold(ext))? {
            place(&hold(ext), &part(dir, b, ext))?
        }
    }
    sync_dir(dir)?;
    Ok(match (full_a, full_b) {
        (true, true) => format!("Swapped keys {a:02} and {b:02}"),
        (true, false) => format!("Moved key {a:02} to {b:02}"),
        _ => format!("Moved key {b:02} to {a:02}"),
    })
}

struct Step {
    path: PathBuf,
    slots: Vec<usize>,
    done: String,
}

// Undo for this editor session: before each change, the affected keys' files
// are kept in a scratch directory that is removed on exit.
#[derive(Default)]
pub struct History {
    root: Option<Scratch>,
    steps: Vec<Step>,
    made: usize,
}

impl History {
    // Snapshots `slots`, runs `change`, and keeps the snapshot if it reports a change.
    pub fn record(
        &mut self,
        dir: &Path,
        slots: &[usize],
        change: impl FnOnce() -> io::Result<Option<String>>,
    ) -> io::Result<Option<String>> {
        if self.root.is_none() {
            self.root = Some(Scratch::new(dir)?);
        }
        let path = self.root.as_ref().unwrap().0.join(self.made.to_string());
        self.made += 1;
        fs::create_dir(&path)?;
        let snapshot = || {
            for &n in slots {
                check(n)?;
                for ext in PARTS {
                    let file = part(dir, n, ext);
                    if exists(&file)? {
                        keep(&file, &part(&path, n, ext))?
                    }
                }
            }
            Ok(())
        };
        let result = snapshot().and_then(|()| change());
        match &result {
            Ok(Some(done)) => self.steps.push(Step {
                path,
                slots: slots.to_vec(),
                done: done.clone(),
            }),
            _ => {
                let _ = fs::remove_dir_all(&path);
            }
        }
        result
    }

    // Puts the most recent change's keys back. Returns its description and keys.
    pub fn undo(&mut self, dir: &Path) -> io::Result<Option<(String, Vec<usize>)>> {
        let Some(step) = self.steps.pop() else {
            return Ok(None);
        };
        // Restore first and delete after, so an interruption leaves extra files, not fewer.
        let mut added = vec![];
        for &n in &step.slots {
            for ext in PARTS {
                let kept = part(&step.path, n, ext);
                if exists(&kept)? {
                    fs::rename(&kept, part(dir, n, ext))?
                } else {
                    added.push(part(dir, n, ext))
                }
            }
        }
        sync_dir(dir)?;
        for file in added {
            if exists(&file)? {
                fs::remove_file(file)?
            }
        }
        sync_dir(dir)?;
        let _ = fs::remove_dir_all(&step.path);
        Ok(Some((step.done, step.slots)))
    }
}

// The files of one copied key, kept until the editor exits or copies again.
pub struct Clipboard {
    files: Scratch,
    pub caption: String,
}

impl Clipboard {
    pub fn copy(dir: &Path, n: usize, caption: String) -> io::Result<Self> {
        check(n)?;
        if !occupied(dir, n)? {
            return Err(io::Error::other(format!(
                "Key {n:02} is empty; nothing to copy"
            )));
        }
        let files = Scratch::new(dir)?;
        for ext in PARTS {
            let file = part(dir, n, ext);
            if exists(&file)? {
                keep(&file, &files.0.join(ext))?
            }
        }
        Ok(Self { files, caption })
    }

    // Replaces every file of key `n` with the copy, including removing parts the copy lacks.
    pub fn paste(&self, dir: &Path, n: usize) -> io::Result<()> {
        check(n)?;
        let staging = Scratch::new(dir)?;
        for ext in PARTS {
            let copied = self.files.0.join(ext);
            if exists(&copied)? {
                let temp = staging.0.join(ext);
                fs::copy(&copied, &temp)?;
                publish(dir, &temp, &part(dir, n, ext))?
            }
        }
        for ext in PARTS {
            let file = part(dir, n, ext);
            if !exists(&self.files.0.join(ext))? && exists(&file)? {
                fs::remove_file(file)?
            }
        }
        sync_dir(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::{super::model::Key, *};

    fn profile() -> Scratch {
        Scratch::new(&std::env::temp_dir()).unwrap()
    }

    // Each part's text, or "-" when it is absent.
    fn slot(dir: &Path, n: usize) -> Vec<String> {
        PARTS
            .map(|ext| fs::read_to_string(part(dir, n, ext)).unwrap_or_else(|_| "-".into()))
            .to_vec()
    }

    fn fill(dir: &Path, n: usize, parts: [&str; 3]) {
        for (ext, text) in PARTS.into_iter().zip(parts) {
            if text != "-" {
                fs::write(part(dir, n, ext), text).unwrap()
            }
        }
    }

    fn leftovers(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with('.')
            })
            .count()
    }

    #[test]
    fn moves_and_swaps_every_part_together() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, ["four\n", "jpg4", "{\"kept\":4}"]);
        fill(dir, 9, ["nine\n", "-", "-"]);
        assert_eq!(exchange(dir, 4, 9).unwrap(), "Swapped keys 04 and 09");
        assert_eq!(slot(dir, 9), ["four\n", "jpg4", "{\"kept\":4}"]);
        assert_eq!(slot(dir, 4), ["nine\n", "-", "-"]);
        assert_eq!(exchange(dir, 9, 10).unwrap(), "Moved key 09 to 10");
        assert_eq!(slot(dir, 9), ["-", "-", "-"]);
        assert_eq!(slot(dir, 10), ["four\n", "jpg4", "{\"kept\":4}"]);
        assert_eq!(exchange(dir, 1, 10).unwrap(), "Moved key 10 to 01");
        assert!(exchange(dir, 2, 3).is_err() && exchange(dir, 1, 1).is_err());
        assert!(exchange(dir, 0, 1).is_err() && exchange(dir, 1, 16).is_err());
        assert_eq!(leftovers(dir), 0);
    }

    #[test]
    fn interrupted_moves_are_finished_or_rolled_back_never_lost() {
        let p = profile();
        let dir = &p.0;
        // Interrupted after 04 was staged but before 09 moved: 04 goes back.
        fill(dir, 9, ["nine\n", "-", "-"]);
        let staged = Scratch::new(dir).unwrap();
        fs::write(staged.0.join("04-09.action"), "four\n").unwrap();
        // Interrupted after 09's icon moved to 04: the staged icon finishes the swap.
        fs::write(part(dir, 4, "jpg"), "jpg9").unwrap();
        fs::write(staged.0.join("04-09.jpg"), "jpg4").unwrap();
        fs::write(staged.0.join("unrelated temp"), "").unwrap();
        drop(staged);
        assert_eq!(slot(dir, 4), ["four\n", "jpg9", "-"]);
        assert_eq!(slot(dir, 9), ["nine\n", "jpg4", "-"]);
        assert_eq!(leftovers(dir), 0);

        // With both names taken the file stays in the scratch directory.
        fill(dir, 5, ["five\n", "-", "-"]);
        fill(dir, 6, ["six\n", "-", "-"]);
        let staged = Scratch::new(dir).unwrap();
        let path = staged.0.clone();
        fs::write(path.join("05-06.action"), "extra\n").unwrap();
        drop(staged);
        assert_eq!(
            fs::read_to_string(path.join("05-06.action")).unwrap(),
            "extra\n"
        );
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn undo_reverses_each_change_in_order() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, ["/bin/old\n", "jpg4", "{}"]);
        let mut history = History::default();
        let mut key = Key::default();
        let saved = history.record(dir, &[4], || {
            key.save_action(dir, 4, vec!["/bin/new".into()])?;
            Ok(Some("Saved key 04".into()))
        });
        assert_eq!(saved.unwrap().as_deref(), Some("Saved key 04"));
        let moved = history.record(dir, &[4, 9], || exchange(dir, 4, 9).map(Some));
        assert_eq!(moved.unwrap().as_deref(), Some("Moved key 04 to 09"));
        // Cancelled and failed changes leave nothing to undo.
        assert_eq!(history.record(dir, &[1], || Ok(None)).unwrap(), None);
        assert!(
            history
                .record(dir, &[2], || Err(io::Error::other("no")))
                .is_err()
        );

        let (done, slots) = history.undo(dir).unwrap().unwrap();
        assert_eq!((done.as_str(), slots), ("Moved key 04 to 09", vec![4, 9]));
        assert_eq!(slot(dir, 4), ["/bin/new\n", "jpg4", "{}"]);
        assert_eq!(slot(dir, 9), ["-", "-", "-"]);
        assert_eq!(history.undo(dir).unwrap().unwrap().0, "Saved key 04");
        assert_eq!(slot(dir, 4), ["/bin/old\n", "jpg4", "{}"]);
        assert!(history.undo(dir).unwrap().is_none());
        drop(history);
        assert_eq!(leftovers(dir), 0);
    }

    #[test]
    fn paste_copies_the_key_as_it_was_and_replaces_every_part() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, ["/bin/four\n", "jpg4", "{\"kept\":4}"]);
        fill(dir, 7, ["/bin/seven\n", "jpg7", "-"]);
        let clip = Clipboard::copy(dir, 4, "four".into()).unwrap();
        Key::default()
            .save_action(dir, 4, vec!["/bin/changed".into()])
            .unwrap();
        clip.paste(dir, 7).unwrap();
        assert_eq!(slot(dir, 7), ["/bin/four\n", "jpg4", "{\"kept\":4}"]);
        fs::remove_file(part(dir, 4, "jpg")).unwrap();
        let partial = Clipboard::copy(dir, 4, "four".into()).unwrap();
        partial.paste(dir, 7).unwrap();
        assert_eq!(slot(dir, 7), ["/bin/changed\n", "-", "{\"kept\":4}"]);
        assert!(Clipboard::copy(dir, 1, "empty".into()).is_err());
        drop((clip, partial));
        assert_eq!(leftovers(dir), 0);
    }
}
