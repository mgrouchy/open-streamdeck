use super::{
    form,
    model::{self, Key},
    screen::{Grid, PASTE},
    shortcut,
    slots::{self, Clipboard, History},
    terminal::Terminal,
};
use std::{
    env, io,
    path::{Path, PathBuf},
};

// Changes to one layout's keys during a session, each undoable while that layout is open.
pub struct Session {
    pub dir: PathBuf,
    pub keys: Vec<Key>,
    history: History,
}

// Kept across layouts, so a key can be pasted into another profile.
pub type Copied = Option<Clipboard>;

impl Session {
    pub fn new(dir: PathBuf, keys: Vec<Key>) -> Self {
        Self {
            dir,
            keys,
            history: History::default(),
        }
    }

    pub fn has_history(&self) -> bool {
        !self.history.is_empty()
    }

    // The editor's view always matches the files after a change.
    fn reload(&mut self) {
        if let Ok(keys) = model::read(&self.dir) {
            self.keys = keys
        }
    }

    // Runs one grid command on the selected key and returns the status line.
    pub fn apply(
        &mut self,
        t: &mut Terminal,
        command: char,
        grid: &mut Grid,
        label: &str,
        copied: &mut Copied,
    ) -> String {
        let n = grid.selected + 1;
        let dir = self.dir.clone();
        let result = match command {
            'u' => match self.history.undo(&dir) {
                Ok(Some((done, slots))) => {
                    grid.selected = slots[0] - 1;
                    Ok(Some(format!("Undone: {done}")))
                }
                Ok(None) => Ok(Some("Nothing to undo in this layout".into())),
                Err(e) => Err(io::Error::other(format!("Cannot undo: {e}"))),
            },
            'c' => {
                let caption = self.keys[n - 1].caption();
                Clipboard::copy(&dir, n, caption.clone())
                    .map(|clip| {
                        *copied = Some(clip);
                        Some(format!(
                            "Copied key {n:02} ({caption}). Select a key and press ^V to paste."
                        ))
                    })
                    .map_err(|e| io::Error::other(format!("Cannot copy: {e}")))
            }
            PASTE => match copied {
                None => Ok(Some("Nothing copied yet. Press c on a key first.".into())),
                Some(clip) => {
                    let target = &self.keys[n - 1];
                    let replaced = (!target.args.is_empty() || target.icon.is_some())
                        .then(|| format!(", replacing {}. u undoes", target.caption()));
                    self.history
                        .record(&dir, &[n], || {
                            clip.paste(&dir, n)?;
                            Ok(format!(
                                "Pasted {} onto key {n:02}{}",
                                clip.caption,
                                replaced.unwrap_or_default()
                            ))
                        })
                        .map(Some)
                        .map_err(|e| io::Error::other(format!("Cannot paste: {e}")))
                }
            },
            _ => {
                if command == 'r' {
                    // The shortcut chooser covers the whole screen.
                    grid.invalidate()
                }
                edit(t, command, grid, &self.keys, &dir, label, &mut self.history)
            }
        };
        // A cancelled form leaves the keybed as it was; only the footer changes.
        if !matches!(result, Ok(None)) && command != 'c' {
            grid.invalidate();
            self.reload();
        }
        match result {
            Ok(Some(done)) => done,
            Ok(None) => "Cancelled; no changes".into(),
            Err(e) => e.to_string(),
        }
    }

    // Drag and drop and the keyboard move share this path.
    pub fn exchange(&mut self, grid: &mut Grid, from: usize, to: usize) -> String {
        let dir = self.dir.clone();
        let (a, b) = (from + 1, to + 1);
        let result = self
            .history
            .record(&dir, &[a, b], || slots::exchange(&dir, a, b));
        grid.invalidate();
        self.reload();
        match result {
            Ok(done) => {
                grid.selected = to;
                done
            }
            Err(e) => format!("Cannot move: {e}"),
        }
    }
}

// Saves the selected key from a form, or None if it was cancelled. Each save is one
// undoable step taken when the form is submitted; if it fails the form stays open.
fn edit(
    t: &mut Terminal,
    command: char,
    grid: &Grid,
    keys: &[Key],
    dir: &Path,
    label: &str,
    history: &mut History,
) -> io::Result<Option<String>> {
    let i = grid.selected;
    let n = i + 1;
    let key = &keys[i];
    let (caption, fields) = match command {
        'a' => (
            "Executable first, then one literal argument per line".into(),
            key.args.clone(),
        ),
        'o' => (
            "App name".into(),
            if key.args.len() == 3 && key.args[..2] == ["/usr/bin/open", "-a"] {
                vec![key.args[2].clone()]
            } else {
                vec![]
            },
        ),
        'r' => {
            let caption = match shortcut::list() {
                Ok(names) if !names.is_empty() => {
                    let chosen = shortcut::Chooser::new(names, key, n).choose(t)?;
                    let Some(name) = chosen else {
                        return Ok(None);
                    };
                    return save_action(history, dir, key, n, &shortcut::action(&name)).map(Some);
                }
                Ok(_) => {
                    "No shortcuts found. Create one in the Shortcuts app, then type its name".into()
                }
                Err(e) => format!("Cannot list shortcuts ({e}). Type a shortcut name"),
            };
            let current = shortcut::name(&key.args).map(str::to_owned);
            (caption, current.into_iter().collect())
        }
        'i' => ("Path to upright image (no shell quotes)".into(), vec![]),
        'd' => ("Type action or icon to remove".into(), vec![]),
        _ => unreachable!(),
    };
    let title = format!("Key {n:02} | {caption}");
    let mut done = None;
    let answer = form::input(
        t,
        &title,
        fields,
        command == 'a',
        || grid.draw(keys, label, ""),
        |v| {
            let saved = match command {
                'a' => save_action(history, dir, key, n, v),
                'd' => match v[0].as_str() {
                    what @ ("action" | "icon") => history.record(dir, &[n], || {
                        model::remove(dir, n, what)?;
                        Ok(format!("Removed the {what} from key {n:02}"))
                    }),
                    _ => Err(io::Error::other("Choose action or icon, or cancel")),
                },
                _ if v[0].trim().is_empty() => Err(io::Error::other("Enter a value, or cancel")),
                'o' => {
                    let app = ["/usr/bin/open", "-a", &v[0]].map(String::from);
                    save_action(history, dir, key, n, &app)
                }
                'r' => save_action(history, dir, key, n, &shortcut::action(&v[0])),
                'i' => {
                    let path = match (v[0].strip_prefix("~/"), env::var_os("HOME")) {
                        (Some(s), Some(h)) => PathBuf::from(h).join(s),
                        _ => PathBuf::from(&v[0]),
                    };
                    let icon = model::convert_icon(dir, &path)?;
                    history.record(dir, &[n], || {
                        model::save_icon(dir, n, &icon)?;
                        Ok(if key.broken() == Some("action") {
                            format!("Saved key {n:02}; its action still needs repair")
                        } else {
                            format!("Saved key {n:02}: new icon")
                        })
                    })
                }
                _ => unreachable!(),
            };
            done = Some(saved?);
            Ok(())
        },
    )?;
    Ok(answer.and(done))
}

fn save_action(
    history: &mut History,
    dir: &Path,
    key: &Key,
    n: usize,
    lines: &[String],
) -> io::Result<String> {
    let args = model::command(lines)?;
    history.record(dir, &[n], || {
        model::save_action(dir, n, &args)?;
        Ok(saved(&key.with_action(args.clone()), n))
    })
}

fn saved(key: &Key, n: usize) -> String {
    match key.broken() {
        Some(part) => format!("Saved key {n:02}; its {part} still needs repair"),
        None => format!("Saved key {n:02}: {}", key.caption()),
    }
}
