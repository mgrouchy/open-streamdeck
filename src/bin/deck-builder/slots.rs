use super::scratch::{Scratch, sync_dir};
use open_streamdeck::layout::{KEYS, PARTS, slot_file, slot_name};
use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Write},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

// While a scratch directory holds a journal under this name, a change to the keys it
// lists is in progress, and recovery puts every one of them back as the journal holds it.
pub const PENDING: &str = "pending";
// The journal's keys, so that recovery also removes parts a key did not have.
pub const LIST: &str = "keys";
// A journal being written, before it becomes the pending one.
const DRAFT: &str = "draft";
// A key file being put back, before it replaces the live one.
const RESTORING: &str = "restoring";
// Where a pending journal goes once its change is rolled back or undone.
const ROLLED_BACK: &str = "rolled-back";
const UNDONE: &str = "undone";

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn occupied(dir: &Path, n: usize) -> io::Result<bool> {
    for ext in PARTS {
        if exists(&slot_file(dir, n, ext))? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn check(n: usize) -> io::Result<()> {
    if (1..=KEYS).contains(&n) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid key number",
        ))
    }
}

fn clear(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match removed {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

// Moves a file to a name that must be free, so a file that appeared there meanwhile is
// never replaced.
fn place(from: &Path, to: &Path) -> io::Result<()> {
    match fs::hard_link(from, to) {
        Ok(()) => fs::remove_file(from),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        // Filesystems without hard links.
        Err(_) if !exists(to)? => fs::rename(from, to),
        Err(e) => Err(e),
    }
}

// A synced copy of a key file's contents, following links. Never a link to the original,
// so writing to the original in place cannot change the copy.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !fs::metadata(from)?.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    let bytes = fs::read(from)?;
    let mut file = File::create_new(to)?;
    file.write_all(&bytes)?;
    file.sync_all()
}

// Like copy, but a link that leads nowhere is kept as that link, so a broken key can
// still be moved, repaired and put back.
fn save(from: &Path, to: &Path) -> io::Result<()> {
    match copy(from, to) {
        Err(_) if fs::symlink_metadata(from)?.is_symlink() && !from.try_exists()? => {
            symlink(fs::read_link(from)?, to)
        }
        result => result,
    }
}

// Tells whether a key file changed: a hash of its contents, or of where a broken link leads.
fn digest(path: &Path) -> io::Result<Option<u64>> {
    let mut hash = DefaultHasher::new();
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => fs::read(path)?.hash(&mut hash),
        Ok(_) => return Err(io::Error::other("expected a regular file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::read_link(path) {
            Ok(target) => target.hash(&mut hash),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        },
        Err(e) => return Err(e),
    }
    Ok(Some(hash.finish()))
}

fn digests(dir: &Path, slots: &[usize]) -> io::Result<Vec<Option<u64>>> {
    slots
        .iter()
        .flat_map(|&n| PARTS.map(|ext| slot_file(dir, n, ext)))
        .map(|path| digest(&path))
        .collect()
}

// Copies the keys' files into a journal and makes it the pending one.
fn begin(dir: &Path, root: &Path, slots: &[usize]) -> io::Result<PathBuf> {
    let draft = root.join(DRAFT);
    clear(&draft)?;
    let written = (|| {
        fs::create_dir(&draft)?;
        let mut list = String::new();
        for &n in slots {
            check(n)?;
            for ext in PARTS {
                let file = slot_file(dir, n, ext);
                if exists(&file)? {
                    save(&file, &slot_file(&draft, n, ext))?
                }
            }
            list.push_str(&format!("{n:02}\n"));
        }
        let mut file = File::create_new(draft.join(LIST))?;
        file.write_all(list.as_bytes())?;
        file.sync_all()?;
        sync_dir(&draft)
    })();
    if let Err(e) = written {
        let _ = clear(&draft);
        return Err(e);
    }
    let pending = root.join(PENDING);
    fs::rename(&draft, &pending)?;
    Ok(pending)
}

// Renames the pending journal away before anything deletes it, so it is never seen half gone.
fn retire(pending: &Path, to: &Path) -> io::Result<()> {
    clear(to)?;
    fs::rename(pending, to)?;
    if let Some(root) = pending.parent() {
        let _ = sync_dir(root);
    }
    Ok(())
}

// Puts every key the journal lists back as the journal holds it, removing parts it lacks.
// It copies rather than moves, so an interrupted restore can simply run again. Files that
// already match are left alone, so rolling back a change that wrote nothing writes nothing.
fn restore(dir: &Path, journal: &Path) -> io::Result<()> {
    let list = fs::read_to_string(journal.join(LIST))?;
    let temp = journal.with_file_name(RESTORING);
    for line in list.lines() {
        let n = line.parse().map_err(io::Error::other)?;
        check(n)?;
        for ext in PARTS {
            let (kept, live) = (slot_file(journal, n, ext), slot_file(dir, n, ext));
            if exists(&kept)? {
                if digest(&kept)? == digest(&live).unwrap_or(None) {
                    continue;
                }
                clear(&temp)?;
                save(&kept, &temp)?;
                fs::rename(&temp, &live)?;
            } else if exists(&live)? {
                fs::remove_file(&live)?;
            }
        }
    }
    sync_dir(dir)
}

// Runs `change` on keys `slots` all or nothing. If it fails, or the editor stops before it
// finishes, every one of those keys is put back as it was: at once, or by the next load.
// On success the journal, the keys as they were before, is kept at `keep`.
fn transact<T>(
    dir: &Path,
    root: &Path,
    slots: &[usize],
    keep: &Path,
    change: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    recover(dir, root).map_err(|e| {
        io::Error::other(format!(
            "an earlier change could not be put back yet ({e}); nothing changed"
        ))
    })?;
    let pending = begin(dir, root, slots)?;
    let result = sync_dir(root).and_then(|()| change()).and_then(|done| {
        sync_dir(dir)?;
        retire(&pending, keep)?;
        Ok(done)
    });
    result.map_err(|e| {
        match roll_back(dir, root) {
            Ok(()) => io::Error::new(e.kind(), format!("{e}; nothing changed")),
            Err(r) => io::Error::other(format!(
                "{e}; putting the keys back failed too ({r}); the editor retries before the next change, on exit and when the layout is next opened"
            )),
        }
    })
}

// Puts back the keys of the change pending in `root` and retires its journal.
fn roll_back(dir: &Path, root: &Path) -> io::Result<()> {
    let pending = root.join(PENDING);
    restore(dir, &pending)?;
    retire(&pending, &root.join(ROLLED_BACK))
}

// Rolls back a change left in progress in `root`, if there is one.
pub fn recover(dir: &Path, root: &Path) -> io::Result<()> {
    match fs::symlink_metadata(root.join(PENDING)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => roll_back(dir, root),
    }
}

// Moves key `a` to `b`, swapping when `b` is occupied. Returns what happened. Run it
// through History::record, which puts both keys back if any step fails.
pub fn exchange(dir: &Path, a: usize, b: usize) -> io::Result<String> {
    check(a)?;
    check(b)?;
    let (full_a, full_b) = (occupied(dir, a)?, occupied(dir, b)?);
    if a == b || !full_a && !full_b {
        return Err(io::Error::other(format!(
            "Key {a:02} is empty; nothing to move"
        )));
    }
    // Renames keep each file, so the icon preview cache stays warm.
    let hold = Scratch::new(dir)?;
    let held = |ext| hold.0.join(ext);
    for ext in PARTS {
        if exists(&slot_file(dir, a, ext))? {
            place(&slot_file(dir, a, ext), &held(ext))?
        }
    }
    for ext in PARTS {
        if exists(&slot_file(dir, b, ext))? {
            place(&slot_file(dir, b, ext), &slot_file(dir, a, ext))?
        }
    }
    for ext in PARTS {
        if exists(&held(ext))? {
            place(&held(ext), &slot_file(dir, b, ext))?
        }
    }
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
    // What the change left in each part of each key, to detect changes made since.
    after: Vec<Option<u64>>,
}

// Undo for this editor session. Each change keeps a copy of the affected keys' files in a
// scratch directory inside the layout, removed on exit.
#[derive(Default)]
pub struct History {
    root: Option<Scratch>,
    steps: Vec<Step>,
    made: usize,
}

impl History {
    fn root(&mut self, dir: &Path) -> io::Result<PathBuf> {
        if self.root.is_none() {
            let root = Scratch::new(dir)?;
            // Recovery must be able to find a journal after a crash.
            sync_dir(dir)?;
            self.root = Some(root);
        }
        Ok(self.root.as_ref().unwrap().0.clone())
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    // Runs `change` on keys `slots` as one undoable step, all or nothing.
    pub fn record(
        &mut self,
        dir: &Path,
        slots: &[usize],
        change: impl FnOnce() -> io::Result<String>,
    ) -> io::Result<String> {
        let root = self.root(dir)?;
        let path = root.join(self.made.to_string());
        self.made += 1;
        let (done, after) = transact(dir, &root, slots, &path, || {
            let done = change()?;
            Ok((done, digests(dir, slots)?))
        })?;
        self.steps.push(Step {
            path,
            slots: slots.to_vec(),
            done: done.clone(),
            after,
        });
        Ok(done)
    }

    // Puts the most recent step's keys back, all or nothing, unless something else changed
    // them since: undo never overwrites a change it did not make. Returns the step's
    // description and keys.
    pub fn undo(&mut self, dir: &Path) -> io::Result<Option<(String, Vec<usize>)>> {
        if self.steps.is_empty() {
            return Ok(None);
        }
        let root = self.root(dir)?;
        let step = self.steps.last().unwrap();
        let now = digests(dir, &step.slots)?;
        if let Some(i) = (0..now.len()).find(|&i| now[i] != step.after[i]) {
            return Err(io::Error::other(format!(
                "key {:02} changed outside the editor after “{}”; nothing changed",
                step.slots[i / PARTS.len()],
                step.done
            )));
        }
        let undone = root.join(UNDONE);
        transact(dir, &root, &step.slots, &undone, || {
            restore(dir, &step.path)
        })?;
        let _ = fs::remove_dir_all(undone);
        let step = self.steps.pop().unwrap();
        let _ = fs::remove_dir_all(&step.path);
        Ok(Some((step.done, step.slots)))
    }
}

impl Drop for History {
    // A change left in progress is rolled back before the journals are removed, so no key
    // is lost; if that fails they stay for the next load to retry.
    fn drop(&mut self) {
        if let Some(root) = self.root.take()
            && let Some(dir) = root.0.parent()
            && recover(dir, &root.0).is_err()
        {
            std::mem::forget(root);
        }
    }
}

// A copy of one key's files, kept until the editor exits or copies again.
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
            let file = slot_file(dir, n, ext);
            if exists(&file)? {
                copy(&file, &files.0.join(ext))
                    .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", slot_name(n, ext))))?
            }
        }
        Ok(Self { files, caption })
    }

    // Replaces every file of key `n` with the copy, including removing parts the copy
    // lacks. Run it through History::record, which puts the key back if any step fails.
    pub fn paste(&self, dir: &Path, n: usize) -> io::Result<()> {
        check(n)?;
        let staging = Scratch::new(dir)?;
        for ext in PARTS {
            let (copied, file) = (self.files.0.join(ext), slot_file(dir, n, ext));
            if exists(&copied)? {
                let temp = staging.0.join(ext);
                copy(&copied, &temp)?;
                fs::rename(&temp, &file)?;
            } else if exists(&file)? {
                fs::remove_file(&file)?;
            }
        }
        sync_dir(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{model, scratch},
        *,
    };
    use std::{
        os::unix::fs::{MetadataExt, PermissionsExt},
        panic::{AssertUnwindSafe, catch_unwind},
    };

    fn profile() -> Scratch {
        Scratch::new(&std::env::temp_dir()).unwrap()
    }

    // Each part's text, or "-" when it is absent.
    fn slot(dir: &Path, n: usize) -> Vec<String> {
        PARTS
            .map(|ext| fs::read_to_string(slot_file(dir, n, ext)).unwrap_or_else(|_| "-".into()))
            .to_vec()
    }

    fn fill(dir: &Path, n: usize, parts: [&str; 3]) {
        for (ext, text) in PARTS.into_iter().zip(parts) {
            if text != "-" {
                fs::write(slot_file(dir, n, ext), text).unwrap()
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

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
    }

    // Leaves the editor's files as if it had died, then opens the layout as the next editor would.
    fn crash_and_reload(dir: &Path, history: History) {
        let root = history.root.as_ref().unwrap().0.clone();
        std::mem::forget(history);
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        fs::rename(&root, dir.join(format!("{}{dead}-0", scratch::PREFIX))).unwrap();
        model::load(dir).unwrap();
        assert_eq!(leftovers(dir), 0);
    }

    // Runs `partial` inside a recorded change and stops the editor there.
    fn crash_during(history: &mut History, dir: &Path, slots: &[usize], partial: impl FnOnce()) {
        let stopped = catch_unwind(AssertUnwindSafe(|| {
            history.record(dir, slots, || {
                partial();
                panic!("editor stopped")
            })
        }));
        assert!(stopped.is_err());
    }

    const FOUR: [&str; 3] = ["four\n", "jpg4", "-"];
    const NINE: [&str; 3] = ["nine\n", "jpg9", "{\"nine\":9}"];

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

    // Wherever a move or swap stops, the next load puts both keys back whole.
    #[test]
    fn interrupted_moves_are_rolled_back_whole_at_the_next_load() {
        let stops: [&dyn Fn(&Path); 5] = [
            // Every file moved, but the change was never committed.
            &|dir| {
                exchange(dir, 4, 9).unwrap();
            },
            // 04 staged, 09's action moved to 04, 09's icon not yet.
            &|dir| {
                let held = dir.join("held");
                fs::create_dir(&held).unwrap();
                fs::rename(slot_file(dir, 4, "action"), held.join("action")).unwrap();
                fs::rename(slot_file(dir, 4, "jpg"), held.join("jpg")).unwrap();
                fs::rename(slot_file(dir, 9, "action"), slot_file(dir, 4, "action")).unwrap();
            },
            // Linked to the new name, old name not yet removed.
            &|dir| {
                fs::hard_link(
                    slot_file(dir, 9, "source.json"),
                    slot_file(dir, 4, "source.json"),
                )
                .unwrap()
            },
            // Swap finished except for one held file.
            &|dir| {
                fs::remove_file(slot_file(dir, 4, "action")).unwrap();
                fs::rename(slot_file(dir, 9, "action"), slot_file(dir, 4, "action")).unwrap();
                fs::write(slot_file(dir, 9, "action"), "four\n").unwrap();
                fs::rename(slot_file(dir, 9, "jpg"), slot_file(dir, 4, "jpg")).unwrap();
            },
            // Nothing moved yet.
            &|_| (),
        ];
        for stop in stops {
            let p = profile();
            let dir = &p.0;
            fill(dir, 4, FOUR);
            fill(dir, 9, NINE);
            let mut history = History::default();
            crash_during(&mut history, dir, &[4, 9], || stop(dir));
            let _ = fs::remove_dir_all(dir.join("held"));
            crash_and_reload(dir, history);
            assert_eq!(
                (slot(dir, 4), slot(dir, 9)),
                (
                    FOUR.map(String::from).to_vec(),
                    NINE.map(String::from).to_vec()
                )
            );
        }
    }

    // An undo of a swap that stops part way leaves the swap whole: the journal of the undo
    // outlives the sweep of the dead editor's directory until it has been applied.
    #[test]
    fn interrupted_undo_of_a_swap_keeps_both_keys() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, FOUR);
        fill(dir, 9, NINE);
        let mut history = History::default();
        history
            .record(dir, &[4, 9], || exchange(dir, 4, 9))
            .unwrap();
        let step = history.steps[0].path.clone();
        let root = history.root.as_ref().unwrap().0.clone();
        let stopped = catch_unwind(AssertUnwindSafe(|| {
            transact::<()>(dir, &root, &[4, 9], &root.join(UNDONE), || {
                // Key 04 is back; 09 still holds 04's files.
                for ext in PARTS {
                    let _ = fs::remove_file(slot_file(dir, 4, ext));
                    if exists(&slot_file(&step, 4, ext)).unwrap() {
                        fs::copy(slot_file(&step, 4, ext), slot_file(dir, 4, ext)).unwrap();
                    }
                }
                panic!("editor stopped")
            })
        }));
        assert!(stopped.is_err());
        crash_and_reload(dir, history);
        assert_eq!(slot(dir, 4), NINE.map(String::from));
        assert_eq!(slot(dir, 9), FOUR.map(String::from));
    }

    // An error part way through a change, or through an undo, puts every key back at once,
    // records nothing and keeps the earlier steps.
    #[test]
    fn failed_changes_put_every_key_back_and_keep_history() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, ["/bin/four\n", "jpg4", "-"]);
        fill(dir, 7, ["/bin/seven\n", "-", "{\"seven\":7}"]);
        fill(dir, 9, NINE);
        let mut history = History::default();
        history
            .record(dir, &[4, 9], || exchange(dir, 4, 9))
            .unwrap();
        let clip = Clipboard::copy(dir, 9, "four".into()).unwrap();
        // The second part cannot be read, after the first was pasted.
        mode(&clip.files.0.join("jpg"), 0o000);
        let failed = history.record(dir, &[7], || clip.paste(dir, 7).map(|()| "pasted".into()));
        mode(&clip.files.0.join("jpg"), 0o600);
        assert!(
            failed
                .unwrap_err()
                .to_string()
                .ends_with("; nothing changed")
        );
        assert_eq!(slot(dir, 7), ["/bin/seven\n", "-", "{\"seven\":7}"]);
        let failed = history.record(dir, &[4, 9], || {
            exchange(dir, 4, 9)?;
            Err(io::Error::other("disk full"))
        });
        assert_eq!(
            failed.unwrap_err().to_string(),
            "disk full; nothing changed"
        );
        assert_eq!(slot(dir, 4), NINE.map(String::from));
        // A layout that became read-only: the change fails, and so would any rewrite.
        mode(dir, 0o500);
        let failed = history.record(dir, &[7], || clip.paste(dir, 7).map(|()| "pasted".into()));
        mode(dir, 0o700);
        assert!(
            failed
                .unwrap_err()
                .to_string()
                .ends_with("; nothing changed")
        );
        assert_eq!(slot(dir, 7), ["/bin/seven\n", "-", "{\"seven\":7}"]);
        assert_eq!(history.steps.len(), 1);

        // Undo fails on key 09 after putting 04 back: both stay swapped, and undo can retry.
        let kept = slot_file(&history.steps[0].path, 9, "action");
        mode(&kept, 0o000);
        assert!(
            history
                .undo(dir)
                .unwrap_err()
                .to_string()
                .ends_with("; nothing changed")
        );
        mode(&kept, 0o600);
        assert_eq!(slot(dir, 4), NINE);
        assert_eq!(slot(dir, 9), ["/bin/four\n", "jpg4", "-"]);
        assert_eq!(
            history.undo(dir).unwrap().unwrap().0,
            "Swapped keys 04 and 09"
        );
        assert_eq!(slot(dir, 4), ["/bin/four\n", "jpg4", "-"]);
        assert_eq!(slot(dir, 9), NINE);
        drop((history, clip));
        assert_eq!(leftovers(dir), 0);
    }

    // When even the rollback fails, its journal is kept and applied before anything else.
    #[test]
    fn a_failed_rollback_is_retried_before_the_next_change() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 7, ["/bin/seven\n", "-", "-"]);
        let mut history = History::default();
        let failed = history.record(dir, &[7], || {
            fs::write(slot_file(dir, 7, "action"), "/bin/half\n")?;
            mode(dir, 0o500);
            Err(io::Error::other("stopped"))
        });
        assert!(
            failed
                .unwrap_err()
                .to_string()
                .contains("putting the keys back failed too")
        );
        assert_eq!(slot(dir, 7), ["/bin/half\n", "-", "-"]);
        assert!(history.record(dir, &[1], || Ok("never".into())).is_err());
        mode(dir, 0o700);
        let saved = history.record(dir, &[1], || {
            model::save_action(dir, 1, &["/bin/one".into()])?;
            Ok("Saved key 01".into())
        });
        assert_eq!(saved.unwrap(), "Saved key 01");
        assert_eq!(slot(dir, 7), ["/bin/seven\n", "-", "-"]);
        assert_eq!(history.steps.len(), 1);
    }

    #[test]
    fn undo_reverses_each_change_in_order() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, ["/bin/old\n", "jpg4", "{}"]);
        let mut history = History::default();
        let saved = history.record(dir, &[4], || {
            model::save_action(dir, 4, &["/bin/new".into()])?;
            Ok("Saved key 04".into())
        });
        assert_eq!(saved.unwrap(), "Saved key 04");
        let moved = history.record(dir, &[4, 9], || exchange(dir, 4, 9));
        assert_eq!(moved.unwrap(), "Moved key 04 to 09");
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

    // Undo refuses to replace or delete files that something else changed since the step.
    #[test]
    fn undo_never_overwrites_outside_changes() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, ["/bin/old\n", "-", "-"]);
        let mut history = History::default();
        history
            .record(dir, &[4, 9], || exchange(dir, 4, 9))
            .unwrap();
        fs::write(slot_file(dir, 9, "jpg"), "new art").unwrap();
        let refused = history.undo(dir).unwrap_err().to_string();
        assert_eq!(
            refused,
            "key 09 changed outside the editor after “Moved key 04 to 09”; nothing changed"
        );
        assert_eq!(slot(dir, 9), ["/bin/old\n", "new art", "-"]);
        assert_eq!(slot(dir, 4), ["-", "-", "-"]);
        fs::remove_file(slot_file(dir, 9, "jpg")).unwrap();
        // Written in place, same length: still a change.
        fs::write(slot_file(dir, 9, "action"), "/bin/new\n").unwrap();
        assert!(history.undo(dir).is_err());
        fs::write(slot_file(dir, 9, "action"), "/bin/old\n").unwrap();
        assert_eq!(history.undo(dir).unwrap().unwrap().0, "Moved key 04 to 09");
        assert_eq!(slot(dir, 4), ["/bin/old\n", "-", "-"]);
    }

    // Undo and clipboard copies are never links to live files, so an in-place write to a
    // key cannot change what undo or paste puts back.
    #[test]
    fn saved_copies_are_independent_of_live_files() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, ["/bin/old\n", "jpg4", "-"]);
        let mut history = History::default();
        history
            .record(dir, &[4, 9], || exchange(dir, 4, 9))
            .unwrap();
        let clip = Clipboard::copy(dir, 9, "old".into()).unwrap();
        for ext in ["action", "jpg"] {
            assert_eq!(fs::metadata(slot_file(dir, 9, ext)).unwrap().nlink(), 1);
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(slot_file(dir, 9, "action"))
            .unwrap();
        file.write_all(b"/bin/edited-in-place\n").unwrap();
        drop(file);
        history
            .record(dir, &[12], || clip.paste(dir, 12).map(|()| "pasted".into()))
            .unwrap();
        assert_eq!(slot(dir, 12), ["/bin/old\n", "jpg4", "-"]);
        assert_eq!(
            fs::read_to_string(slot_file(&history.steps[0].path, 4, "action")).unwrap(),
            "/bin/old\n"
        );
    }

    // A linked icon is copied by its contents; a broken link still moves and comes back.
    #[test]
    fn linked_key_files_copy_paste_move_and_undo() {
        let p = profile();
        let dir = &p.0;
        fs::create_dir(dir.join("art")).unwrap();
        fs::write(dir.join("art/play.jpg"), "PLAY").unwrap();
        fill(dir, 4, ["/bin/four\n", "-", "-"]);
        symlink("art/play.jpg", slot_file(dir, 4, "jpg")).unwrap();
        fill(dir, 7, ["/bin/seven\n", "jpg7", "-"]);
        symlink("missing.jpg", slot_file(dir, 8, "jpg")).unwrap();
        let clip = Clipboard::copy(dir, 4, "four".into()).unwrap();
        let mut history = History::default();
        history
            .record(dir, &[7], || clip.paste(dir, 7).map(|()| "pasted".into()))
            .unwrap();
        assert_eq!(slot(dir, 7), ["/bin/four\n", "PLAY", "-"]);
        assert!(
            !fs::symlink_metadata(slot_file(dir, 7, "jpg"))
                .unwrap()
                .is_symlink()
        );
        history
            .record(dir, &[4, 9], || exchange(dir, 4, 9))
            .unwrap();
        assert_eq!(slot(dir, 9), ["/bin/four\n", "PLAY", "-"]);
        history
            .record(dir, &[8, 10], || exchange(dir, 8, 10))
            .unwrap();
        assert_eq!(
            fs::read_link(slot_file(dir, 10, "jpg")).unwrap(),
            Path::new("missing.jpg")
        );
        assert!(Clipboard::copy(dir, 10, "broken".into()).is_err());
        history
            .record(dir, &[10], || {
                model::remove(dir, 10, model::Part::Icon).map(|()| "removed".into())
            })
            .unwrap();
        for _ in 0..4 {
            history.undo(dir).unwrap().unwrap();
        }
        assert_eq!(
            fs::read_link(slot_file(dir, 8, "jpg")).unwrap(),
            Path::new("missing.jpg")
        );
        assert_eq!(slot(dir, 4), ["/bin/four\n", "PLAY", "-"]);
        assert_eq!(slot(dir, 7), ["/bin/seven\n", "jpg7", "-"]);
    }

    #[test]
    fn paste_copies_the_key_as_it_was_and_replaces_every_part() {
        let p = profile();
        let dir = &p.0;
        fill(dir, 4, ["/bin/four\n", "jpg4", "{\"kept\":4}"]);
        fill(dir, 7, ["/bin/seven\n", "jpg7", "-"]);
        let clip = Clipboard::copy(dir, 4, "four".into()).unwrap();
        model::save_action(dir, 4, &["/bin/changed".into()]).unwrap();
        clip.paste(dir, 7).unwrap();
        assert_eq!(slot(dir, 7), ["/bin/four\n", "jpg4", "{\"kept\":4}"]);
        fs::remove_file(slot_file(dir, 4, "jpg")).unwrap();
        let partial = Clipboard::copy(dir, 4, "four".into()).unwrap();
        partial.paste(dir, 7).unwrap();
        assert_eq!(slot(dir, 7), ["/bin/changed\n", "-", "{\"kept\":4}"]);
        assert!(Clipboard::copy(dir, 1, "empty".into()).is_err());
        drop((clip, partial));
        assert_eq!(leftovers(dir), 0);
    }
}
