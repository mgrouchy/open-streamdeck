use super::terminal;
use std::{
    fs::{self, File},
    io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

// A private directory, removed with its contents when dropped.
pub struct Scratch(pub PathBuf);

// Followed by the editor's process id, so a later editor can tell whose it was.
pub const PREFIX: &str = ".deck-builder-";

impl Scratch {
    pub fn new(dir: &Path) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("{PREFIX}{}-{id}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Removes what editors that exited mid-save left in `dir`; live editors' directories are
// kept. `recover` first rolls back any change one left in progress, and a directory it
// cannot finish is kept for the next try.
pub fn sweep(dir: &Path, recover: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    for entry in fs::read_dir(dir)?.filter_map(Result::ok) {
        let name = entry.file_name();
        if let Some(pid) = name
            .to_str()
            .and_then(|s| s.strip_prefix(PREFIX))
            .and_then(|s| s.split_once('-'))
            .and_then(|(pid, _)| pid.parse().ok())
            && terminal::process_gone(pid)
            && entry.file_type().is_ok_and(|t| t.is_dir())
            && recover(&entry.path()).is_ok()
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    Ok(())
}

pub fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

pub fn publish(dir: &Path, temp: &Path, destination: &Path) -> io::Result<()> {
    File::open(temp)?.sync_all()?;
    fs::rename(temp, destination)?;
    sync_dir(dir)
}
