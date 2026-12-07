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

// Changes to one layout's keys during a session, each undoable.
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
                Ok(None) => Ok(Some("Nothing to undo in this session".into())),
                Err(e) => Err(io::Error::other(format!("Cannot undo: {e}"))),
            },
            'c' => {
                let caption = self.keys[n - 1].caption();
                Clipboard::copy(&dir, n, caption.clone()).map(|clip| {
                    *copied = Some(clip);
                    Some(format!(
                        "Copied key {n:02} ({caption}). Select a key and press ^V to paste."
                    ))
                })
            }
            PASTE => match copied {
                None => Ok(Some("Nothing copied yet. Press c on a key first.".into())),
                Some(clip) => {
                    let target = &self.keys[n - 1];
                    let replaced = (!target.args.is_empty() || target.icon.is_some())
                        .then(|| format!(", replacing {}. u undoes", target.caption()));
                    self.history.record(&dir, &[n], || {
                        clip.paste(&dir, n)?;
                        Ok(Some(format!(
                            "Pasted {} onto key {n:02}{}",
                            clip.caption,
                            replaced.unwrap_or_default()
                        )))
                    })
                }
            },
            _ => {
                if command == 'r' {
                    // The shortcut chooser covers the whole screen.
                    grid.invalidate()
                }
                let keys = &mut self.keys;
                self.history
                    .record(&dir, &[n], || edit(t, command, grid, keys, &dir, label))
            }
        };
        // A cancelled form leaves the keybed as it was; only the footer changes.
        if matches!(result, Ok(Some(_))) && command != 'c' {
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
            .record(&dir, &[a, b], || slots::exchange(&dir, a, b).map(Some));
        grid.invalidate();
        self.reload();
        match result {
            Ok(done) => {
                grid.selected = to;
                done.unwrap_or_default()
            }
            Err(e) => format!("Cannot move: {e}"),
        }
    }
}

fn validate_nonempty(v: &[String]) -> io::Result<()> {
    if v[0].trim().is_empty() {
        Err(io::Error::other("Enter a value, or cancel"))
    } else {
        Ok(())
    }
}
// Returns what was saved, or None if the form was cancelled.
fn edit(
    t: &mut Terminal,
    command: char,
    grid: &Grid,
    keys: &mut [Key],
    dir: &Path,
    label: &str,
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
                    keys[i].save_action(dir, n, shortcut::action(&name))?;
                    return Ok(Some(saved(&keys[i], n)));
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
    let answer = form::input(
        t,
        &title,
        fields,
        command == 'a',
        || grid.draw(keys, label, ""),
        |v| match command {
            'a' => open_streamdeck::layout::arguments(&v.join("\n"))
                .map(|_| ())
                .map_err(io::Error::other),
            'd' if !matches!(v[0].as_str(), "action" | "icon") => {
                Err(io::Error::other("Choose action or icon, or cancel"))
            }
            _ => validate_nonempty(v),
        },
    )?;
    let Some(values) = answer else {
        return Ok(None);
    };
    match command {
        'a' => keys[i].save_action(dir, n, values)?,
        'o' => keys[i].save_action(
            dir,
            n,
            vec!["/usr/bin/open".into(), "-a".into(), values[0].clone()],
        )?,
        'r' => keys[i].save_action(dir, n, shortcut::action(&values[0]))?,
        'i' => {
            let path =
                if let (Some(s), Some(h)) = (values[0].strip_prefix("~/"), env::var_os("HOME")) {
                    PathBuf::from(h).join(s)
                } else {
                    PathBuf::from(&values[0])
                };
            keys[i].save_icon(dir, n, &path)?;
            if keys[i].broken().is_none() {
                return Ok(Some(format!("Saved key {n:02}: new icon")));
            }
        }
        'd' => {
            keys[i].remove(dir, n, &values[0])?;
            return Ok(Some(format!("Removed the {} from key {n:02}", values[0])));
        }
        _ => unreachable!(),
    }
    Ok(Some(saved(&keys[i], n)))
}

fn saved(key: &Key, n: usize) -> String {
    match key.broken() {
        Some(part) => format!("Saved key {n:02}; its {part} still needs repair"),
        None => format!("Saved key {n:02}: {}", key.caption()),
    }
}
