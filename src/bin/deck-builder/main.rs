mod describe;
mod edit;
mod form;
mod geometry;
mod graphics;
mod help;
mod icons;
mod inspector;
mod keycap;
mod library;
mod list;
mod model;
mod picker;
mod preview;
mod scratch;
mod screen;
mod shortcut;
mod slots;
mod terminal;
mod theme;

use edit::{Copied, Form, Session};
use library::Library;
use model::Key;
use picker::{Pick, Picker};
use screen::{Action, Grid, Status};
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
    let parent = open_streamdeck::layout::parent_dir(dir).canonicalize()?;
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
                        Ok(v[0].clone())
                    },
                )?;
                let Some(name) = name else { continue };
                match direct_layout(&lib.root.join(name), true) {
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

fn start_blocked(keys: &[Key], grid: &mut Grid) -> Option<Status> {
    let i = keys.iter().position(Key::invalid)?;
    grid.invalidate();
    grid.selected = i;
    Some(Status::Blocked(format!(
        "Start blocked: repair or remove invalid data on key {:02}",
        i + 1
    )))
}
// The controller's own check also covers what the editor does not show, such as reachable pages.
fn controller_check(binary: &Path, dir: &Path) -> Result<(), Status> {
    let out = Command::new(binary)
        .arg("check")
        .arg(dir)
        .output()
        .map_err(|e| Status::Failed(format!("Cannot check with {}: {e}", binary.display())))?;
    if out.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&out.stderr);
    let first = message.lines().find(|l| !l.trim().is_empty());
    Err(Status::Blocked(format!(
        "Start blocked: {}",
        first.unwrap_or("controller check failed")
    )))
}

// Checks the layout as the controller will read it and asks how to run it: the command
// that hands the deck over, or why it cannot start.
fn start(
    t: &mut Terminal,
    session: &mut Session,
    grid: &mut Grid,
    label: &str,
) -> io::Result<Result<Command, Status>> {
    if let Some(blocked) = start_blocked(&session.keys, grid) {
        return Ok(Err(blocked));
    }
    let title =
        format!("Type run (foreground) or daemon (background). Quit Elgato first. Layout: {label}");
    let Some(mode) = form::input(
        t,
        &title,
        vec![],
        false,
        || grid.draw(&session.keys, label, &Status::default()),
        |v| match v[0].as_str() {
            "run" => Ok(&["run"][..]),
            "daemon" => Ok(&["daemon", "start"][..]),
            _ => Err(io::Error::other("Type run or daemon, or cancel")),
        },
    )?
    else {
        return Ok(Err(Status::Info("Start cancelled".into())));
    };
    // Validate what the controller will actually read, including external edits made
    // while the confirmation form was open.
    grid.invalidate();
    match model::load(&session.dir) {
        Ok(fresh) => session.keys = fresh,
        Err(e) => return Ok(Err(Status::Failed(e.to_string()))),
    }
    if let Some(blocked) = start_blocked(&session.keys, grid) {
        return Ok(Err(blocked));
    }
    let binary = env::current_exe()?.with_file_name("open-streamdeck");
    Ok(controller_check(&binary, &session.dir).map(|()| {
        let mut launch = Command::new(&binary);
        launch.args(mode).arg(&session.dir);
        launch
    }))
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
    let mut status = Status::default();
    loop {
        let dir = session.dir.clone();
        let label = library::title(dir.strip_prefix(&lib.root).unwrap_or(&dir));
        let label = label.as_str();
        let action = match grid.browse(&mut t, &session.keys, label, &status)? {
            screen::Command::Move(from, to) => {
                status = session.exchange(&mut grid, from, to);
                continue;
            }
            screen::Command::Do(action) => action,
        };
        let form: Form = match action {
            Action::Quit => return Ok(()),
            Action::Profiles => {
                grid.invalidate();
                match choose(&mut t, &lib, Some(&dir)) {
                    // Undo history belongs to the layout being edited; reopening it keeps it.
                    Ok(Some((chosen, keys))) if chosen == dir => {
                        session.keys = keys;
                        status = Status::default()
                    }
                    Ok(Some((chosen, keys))) => {
                        status = Status::Info(if session.has_history() {
                            format!(
                                "Undo history for {label} cleared: undo applies to the layout being edited"
                            )
                        } else {
                            String::new()
                        });
                        session = Session::new(chosen, keys);
                        grid = Grid::default();
                    }
                    Ok(None) => (),
                    Err(e) => status = Status::Failed(e.to_string()),
                }
                continue;
            }
            Action::Start => {
                status = match start(&mut t, &mut session, &mut grid, label)? {
                    Err(why) => why,
                    Ok(mut launch) => {
                        drop(t);
                        // exec skips destructors: remove undo and clipboard files first.
                        session.discard_history();
                        copied = None;
                        let err = launch.exec();
                        t = Terminal::enter()?;
                        let binary = Path::new(launch.get_program()).display();
                        Status::Failed(format!("Cannot start {binary}: {err}"))
                    }
                };
                continue;
            }
            Action::Undo => {
                status = session.undo(&mut grid);
                continue;
            }
            Action::Copy => {
                status = session.copy(&grid, &mut copied);
                continue;
            }
            Action::Paste => {
                status = session.paste(&mut grid, &copied);
                continue;
            }
            Action::Command => edit::command,
            Action::App => edit::app,
            Action::Shortcut => edit::shortcut,
            Action::Icon => edit::icon,
            Action::Remove => edit::remove,
        };
        status = session.edit(&mut t, &mut grid, label, form);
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
