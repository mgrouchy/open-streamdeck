mod describe;
mod edit;
mod form;
mod geometry;
mod graphics;
mod help;
mod inspector;
mod keycap;
mod library;
mod model;
mod picker;
mod preview;
mod screen;
mod shortcut;
mod slots;
mod terminal;
mod theme;

use edit::{Copied, Session};
use library::Library;
use model::Key;
use picker::{Pick, Picker};
use screen::{Command as Do, Grid};
use std::{
    env, fs,
    io::{self, IsTerminal},
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::{Component, Path, PathBuf},
    process::{Command, ExitCode},
};
use terminal::Terminal;

fn direct_layout(dir: &Path, new: bool) -> io::Result<PathBuf> {
    if !new {
        let dir = dir.canonicalize()?;
        library::check_location(&dir)?;
        return Ok(dir);
    }
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let dir = parent.join(
        dir.file_name()
            .ok_or_else(|| io::Error::other("expected a new directory name"))?,
    );
    library::check_location(&dir)?;
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    if let Err(e) = fs::write(dir.join(open_streamdeck::layout::MARKER), []) {
        let _ = fs::remove_dir(&dir);
        return Err(e);
    }
    Ok(dir)
}
fn new_name(name: &str) -> io::Result<()> {
    if name.trim().is_empty()
        || name.starts_with('.')
        || name.contains('/')
        || name.chars().any(char::is_control)
        || !matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        )
    {
        return Err(io::Error::other("Use a visible profile name, not a path"));
    }
    library::check_location(Path::new(name))
}
fn choose(
    t: &mut Terminal,
    lib: &Library,
    current: Option<&Path>,
) -> io::Result<Option<(PathBuf, Vec<Key>)>> {
    let mut picker = Picker::new(&lib.root, lib.entries()?, current);
    loop {
        let dir = match picker.pick(t)? {
            Pick::Back => return Ok(None),
            Pick::Open(dir) => dir,
            Pick::New => {
                let name = form::input(
                    t,
                    "New profile name",
                    vec![],
                    false,
                    || picker.draw(true),
                    |v| {
                        new_name(&v[0])?;
                        if lib.root.join(&v[0]).try_exists()? {
                            return Err(io::Error::other("That profile already exists"));
                        }
                        Ok(())
                    },
                )?;
                let Some(name) = name else { continue };
                match direct_layout(&lib.root.join(&name[0]), true) {
                    Ok(dir) => dir,
                    Err(e) => {
                        picker.status = e.to_string();
                        continue;
                    }
                }
            }
        };
        let result = dir.canonicalize().and_then(|actual| {
            if actual != dir {
                return Err(io::Error::other("profile directory moved"));
            }
            library::check_location(&dir)?;
            model::load(&dir)
        });
        match result {
            Ok(keys) => return Ok(Some((dir, keys))),
            Err(e) => picker.status = format!("Cannot open: {e}"),
        }
    }
}

fn start_blocked(keys: &[Key], grid: &mut Grid) -> Option<String> {
    let i = keys.iter().position(Key::invalid)?;
    grid.invalidate();
    grid.selected = i;
    Some(format!(
        "Start blocked: repair or remove invalid data on key {:02}",
        i + 1
    ))
}
// The controller's own check also covers what the editor does not show, such as reachable pages.
fn controller_check(binary: &Path, dir: &Path) -> Result<(), String> {
    let out = Command::new(binary)
        .arg("check")
        .arg(dir)
        .output()
        .map_err(|e| format!("Cannot check with {}: {e}", binary.display()))?;
    if out.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&out.stderr);
    let first = message.lines().find(|l| !l.trim().is_empty());
    Err(format!(
        "Start blocked: {}",
        first.unwrap_or("controller check failed")
    ))
}

fn run() -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "open deck-builder in an interactive terminal",
        ));
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    let (lib, initial) = match args.as_slice() {
        [] => {
            let home = env::var_os("HOME").ok_or_else(|| {
                io::Error::other("HOME not set; use deck-builder browse DIRECTORY")
            })?;
            let root = PathBuf::from(home).join("Library/Application Support/open-streamdeck");
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&root)?;
            (Library::at(&root)?, None)
        }
        [mode, path] if mode == "browse" => (Library::at(Path::new(path))?, None),
        [mode, path] if mode == "new" || mode == "edit" => {
            let dir = direct_layout(Path::new(path), mode == "new")?;
            (Library::for_layout(&dir)?, Some(dir))
        }
        _ => {
            return Err(io::Error::other(
                "usage: deck-builder [browse COLLECTION | new DIRECTORY | edit DIRECTORY]",
            ));
        }
    };
    let mut t = Terminal::enter()?;
    let (dir, keys) = if let Some(dir) = initial {
        let keys = model::load(&dir)?;
        (dir, keys)
    } else if let Some(pair) = choose(&mut t, &lib, None)? {
        pair
    } else {
        return Ok(());
    };
    let mut session = Session::new(dir, keys);
    let mut copied: Copied = None;
    let mut grid = Grid::default();
    let mut status = String::new();
    loop {
        let dir = session.dir.clone();
        let label = library::title(dir.strip_prefix(&lib.root).unwrap_or(&dir));
        let label = label.as_str();
        let command = match grid.browse(&mut t, &session.keys, label, &status)? {
            Do::Move(from, to) => {
                status = session.exchange(&mut grid, from, to);
                continue;
            }
            Do::Key(c) => c,
        };
        match command {
            'q' => return Ok(()),
            'p' => {
                grid.invalidate();
                match choose(&mut t, &lib, Some(&dir)) {
                    // Undo history belongs to the layout being edited; reopening it keeps it.
                    Ok(Some((chosen, keys))) if chosen == dir => {
                        session.keys = keys;
                        status.clear()
                    }
                    Ok(Some((chosen, keys))) => {
                        status = if session.has_history() {
                            format!(
                                "Undo history for {label} cleared: undo applies to the layout being edited"
                            )
                        } else {
                            String::new()
                        };
                        session = Session::new(chosen, keys);
                        grid = Grid::default();
                    }
                    Ok(None) => (),
                    Err(e) => status = e.to_string(),
                }
            }
            's' => {
                if let Some(blocked) = start_blocked(&session.keys, &mut grid) {
                    status = blocked;
                    continue;
                }
                let title = format!(
                    "Type run (foreground) or daemon (background). Quit Elgato first. Layout: {label}"
                );
                let Some(answer) = form::input(
                    &mut t,
                    &title,
                    vec![],
                    false,
                    || grid.draw(&session.keys, label, ""),
                    |v| {
                        if matches!(v[0].as_str(), "run" | "daemon") {
                            Ok(())
                        } else {
                            Err(io::Error::other("Type run or daemon, or cancel"))
                        }
                    },
                )?
                else {
                    status = "Start cancelled".into();
                    continue;
                };
                // Validate what the controller will actually read, including external edits
                // made while the confirmation form was open.
                grid.invalidate();
                match model::load(&dir) {
                    Ok(fresh) => session.keys = fresh,
                    Err(e) => {
                        status = e.to_string();
                        continue;
                    }
                }
                if let Some(blocked) = start_blocked(&session.keys, &mut grid) {
                    status = blocked;
                    continue;
                }
                let binary = env::current_exe()?.with_file_name("open-streamdeck");
                if let Err(blocked) = controller_check(&binary, &dir) {
                    status = blocked;
                    continue;
                }
                drop(t);
                // exec skips destructors: remove undo and clipboard files first.
                session = Session::new(dir.clone(), std::mem::take(&mut session.keys));
                copied = None;
                let mut launch = Command::new(&binary);
                if answer[0] == "daemon" {
                    launch.args(["daemon", "start"]);
                } else {
                    launch.arg("run");
                }
                let err = launch.arg(&dir).exec();
                status = format!("Cannot start {}: {err}", binary.display());
                t = Terminal::enter()?;
            }
            _ => status = session.apply(&mut t, command, &mut grid, label, &mut copied),
        }
    }
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
