use super::{
    describe, form, icons,
    model::{self, Key, Part},
    screen::{Grid, Status},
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

// Asks for and saves one change to the selected key: its message, or None if cancelled.
pub type Form = fn(&mut Ask) -> io::Result<Option<String>>;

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

    // Rolls back anything left in progress and removes the undo files now, for when no
    // destructor will run.
    pub fn discard_history(&mut self) {
        self.history = History::default();
    }

    // Repaints the keybed from the files after a change. If the layout cannot be read,
    // the keys stay as they were shown.
    fn reload(&mut self, grid: &mut Grid) {
        grid.invalidate();
        if let Ok(keys) = model::read(&self.dir) {
            self.keys = keys
        }
    }

    pub fn undo(&mut self, grid: &mut Grid) -> Status {
        let status = match self.history.undo(&self.dir) {
            Ok(Some((done, slots))) => {
                grid.selected = slots[0] - 1;
                Status::Info(format!("Undone: {done}"))
            }
            Ok(None) => Status::Info("Nothing to undo in this layout".into()),
            Err(e) => Status::Failed(format!("Cannot undo: {e}")),
        };
        self.reload(grid);
        status
    }

    pub fn copy(&self, grid: &Grid, copied: &mut Copied) -> Status {
        let n = grid.selected + 1;
        let caption = describe::caption(&self.keys[n - 1]);
        match Clipboard::copy(&self.dir, n, caption.clone()) {
            Ok(clip) => {
                *copied = Some(clip);
                Status::Info(format!(
                    "Copied key {n:02} ({caption}). Select a key and press ^V to paste."
                ))
            }
            Err(e) => Status::Failed(format!("Cannot copy: {e}")),
        }
    }

    pub fn paste(&mut self, grid: &mut Grid, copied: &Copied) -> Status {
        let n = grid.selected + 1;
        let status = match copied {
            None => Status::Info("Nothing copied yet. Press c on a key first.".into()),
            Some(clip) => {
                let target = &self.keys[n - 1];
                let replaced = (!target.args.is_empty() || target.icon.is_some())
                    .then(|| format!(", replacing {}. u undoes", describe::caption(target)));
                let dir = &self.dir;
                let pasted = self.history.record(dir, &[n], || {
                    clip.paste(dir, n)?;
                    Ok(format!(
                        "Pasted {} onto key {n:02}{}",
                        clip.caption,
                        replaced.unwrap_or_default()
                    ))
                });
                match pasted {
                    Ok(done) => Status::Info(done),
                    Err(e) => Status::Failed(format!("Cannot paste: {e}")),
                }
            }
        };
        self.reload(grid);
        status
    }

    // Runs `form` on the selected key. A cancelled form leaves the keybed as it was; only
    // the footer changes.
    pub fn edit(&mut self, t: &mut Terminal, grid: &mut Grid, label: &str, form: Form) -> Status {
        let mut ask = Ask {
            t,
            grid,
            keys: &self.keys,
            dir: &self.dir,
            label,
            history: &mut self.history,
        };
        let status = match form(&mut ask) {
            Ok(None) => return Status::Info("Cancelled; no changes".into()),
            Ok(Some(done)) => Status::Info(done),
            Err(e) => Status::Failed(e.to_string()),
        };
        self.reload(grid);
        status
    }

    // Drag and drop and the keyboard move share this path.
    pub fn exchange(&mut self, grid: &mut Grid, from: usize, to: usize) -> Status {
        let dir = &self.dir;
        let (a, b) = (from + 1, to + 1);
        let result = self
            .history
            .record(dir, &[a, b], || slots::exchange(dir, a, b));
        self.reload(grid);
        match result {
            Ok(done) => {
                grid.selected = to;
                Status::Info(done)
            }
            Err(e) => Status::Failed(format!("Cannot move: {e}")),
        }
    }
}

// What a form works on: the selected key of the layout being edited.
pub struct Ask<'a> {
    t: &'a mut Terminal,
    grid: &'a mut Grid,
    keys: &'a [Key],
    dir: &'a Path,
    label: &'a str,
    history: &'a mut History,
}

impl<'a> Ask<'a> {
    fn n(&self) -> usize {
        self.grid.selected + 1
    }

    fn key(&self) -> &'a Key {
        &self.keys[self.grid.selected]
    }

    // A form under the keybed. Each save is one undoable step taken when the form is
    // submitted; if it fails the form stays open.
    fn input(
        &mut self,
        caption: &str,
        fields: Vec<String>,
        multi: bool,
        mut save: impl FnMut(&[String], &mut History) -> io::Result<String>,
    ) -> io::Result<Option<String>> {
        let title = format!("Key {:02} | {caption}", self.n());
        let (grid, keys, label) = (&*self.grid, self.keys, self.label);
        let history = &mut *self.history;
        form::input(
            self.t,
            &title,
            fields,
            multi,
            || grid.draw(keys, label, &Status::default()),
            |v| save(v, history),
        )
    }
}

fn filled(v: &[String]) -> io::Result<()> {
    if v[0].trim().is_empty() {
        return Err(io::Error::other("Enter a value, or cancel"));
    }
    Ok(())
}

pub fn command(ask: &mut Ask) -> io::Result<Option<String>> {
    let (dir, key, n) = (ask.dir, ask.key(), ask.n());
    ask.input(
        "Executable first, then one literal argument per line",
        key.args.clone(),
        true,
        |v, history| save_action(history, dir, key, n, v),
    )
}

pub fn app(ask: &mut Ask) -> io::Result<Option<String>> {
    let (dir, key, n) = (ask.dir, ask.key(), ask.n());
    let current = describe::app(&key.args).map(str::to_owned);
    ask.input(
        "App name",
        current.into_iter().collect(),
        false,
        |v, history| {
            filled(v)?;
            let app = ["/usr/bin/open", "-a", &v[0]].map(String::from);
            save_action(history, dir, key, n, &app)
        },
    )
}

// Chooses from the Shortcuts app's list, or falls back to typing a name.
pub fn shortcut(ask: &mut Ask) -> io::Result<Option<String>> {
    let (dir, key, n) = (ask.dir, ask.key(), ask.n());
    // The chooser covers the whole screen.
    ask.grid.invalidate();
    let caption = match shortcut::list() {
        Ok(names) if !names.is_empty() => {
            let Some(name) = shortcut::Chooser::new(names, key, n).choose(ask.t)? else {
                return Ok(None);
            };
            return save_action(ask.history, dir, key, n, &shortcut::action(&name)).map(Some);
        }
        Ok(_) => "No shortcuts found. Create one in the Shortcuts app, then type its name".into(),
        Err(e) => format!("Cannot list shortcuts ({e}). Type a shortcut name"),
    };
    let current = shortcut::name(&key.args).map(str::to_owned);
    ask.input(
        &caption,
        current.into_iter().collect(),
        false,
        |v, history| {
            filled(v)?;
            save_action(history, dir, key, n, &shortcut::action(&v[0]))
        },
    )
}

pub fn icon(ask: &mut Ask) -> io::Result<Option<String>> {
    let (dir, key, n) = (ask.dir, ask.key(), ask.n());
    let caption = "Path to upright image (no shell quotes)";
    ask.input(caption, vec![], false, |v, history| {
        filled(v)?;
        let path = match (v[0].strip_prefix("~/"), env::var_os("HOME")) {
            (Some(s), Some(h)) => PathBuf::from(h).join(s),
            _ => PathBuf::from(&v[0]),
        };
        let icon = icons::convert_icon(dir, &path)?;
        history.record(dir, &[n], || {
            icons::save_icon(dir, n, &icon)?;
            Ok(if key.broken() == Some(Part::Action) {
                format!("Saved key {n:02}; its action still needs repair")
            } else {
                format!("Saved key {n:02}: new icon")
            })
        })
    })
}

pub fn remove(ask: &mut Ask) -> io::Result<Option<String>> {
    let (dir, n) = (ask.dir, ask.n());
    let caption = "Type action or icon to remove";
    ask.input(caption, vec![], false, |v, history| {
        let part = match v[0].as_str() {
            "action" => Part::Action,
            "icon" => Part::Icon,
            _ => return Err(io::Error::other("Choose action or icon, or cancel")),
        };
        history.record(dir, &[n], || {
            model::remove(dir, n, part)?;
            Ok(format!("Removed the {part} from key {n:02}"))
        })
    })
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
        None => format!("Saved key {n:02}: {}", describe::caption(key)),
    }
}
