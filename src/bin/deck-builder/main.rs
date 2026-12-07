mod form;
mod graphics;
mod keycap;
mod library;
mod model;
mod preview;
mod screen;
mod terminal;
mod theme;

use library::Library;
use model::Key;
use screen::{Grid, Pick};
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
    let paths = lib.layouts()?;
    let mut cursor = paths
        .iter()
        .position(|p| Some(p.as_path()) == current)
        .unwrap_or(0);
    let mut status = String::new();
    loop {
        let dir = match screen::pick(t, &lib.root, &paths, &mut cursor, &status)? {
            Pick::Back => return Ok(None),
            Pick::Open(i) => paths[i].clone(),
            Pick::New => {
                let name = form::input(
                    t,
                    "New profile name",
                    vec![],
                    false,
                    || screen::picker_frame(&lib.root, &paths, cursor, &status),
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
                        status = e.to_string();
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
            Err(e) => status = format!("Cannot open: {e}"),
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

fn validate_nonempty(v: &[String]) -> io::Result<()> {
    if v[0].trim().is_empty() {
        Err(io::Error::other("Enter a value, or cancel"))
    } else {
        Ok(())
    }
}
fn edit(
    t: &mut Terminal,
    command: char,
    grid: &Grid,
    keys: &mut [Key],
    dir: &Path,
    label: &Path,
) -> io::Result<bool> {
    let i = grid.selected;
    let n = i + 1;
    let key = &keys[i];
    let (caption, fields) = match command {
        'a' => (
            "Executable first, then one literal argument per line",
            key.args.clone(),
        ),
        'o' => (
            "App name",
            if key.args.len() == 3 && key.args[..2] == ["/usr/bin/open", "-a"] {
                vec![key.args[2].clone()]
            } else {
                vec![]
            },
        ),
        'i' => ("Path to upright image (no shell quotes)", vec![]),
        'd' => ("Type action or icon to remove", vec![]),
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
        return Ok(false);
    };
    match command {
        'a' => keys[i].save_action(dir, n, values)?,
        'o' => keys[i].save_action(
            dir,
            n,
            vec!["/usr/bin/open".into(), "-a".into(), values[0].clone()],
        )?,
        'i' => {
            let path =
                if let (Some(s), Some(h)) = (values[0].strip_prefix("~/"), env::var_os("HOME")) {
                    PathBuf::from(h).join(s)
                } else {
                    PathBuf::from(&values[0])
                };
            keys[i].save_icon(dir, n, &path)?
        }
        'd' => keys[i].remove(dir, n, &values[0])?,
        _ => unreachable!(),
    }
    Ok(true)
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
    let (mut dir, mut keys) = if let Some(dir) = initial {
        let keys = model::load(&dir)?;
        (dir, keys)
    } else if let Some(pair) = choose(&mut t, &lib, None)? {
        pair
    } else {
        return Ok(());
    };
    let mut grid = Grid::default();
    let mut status = String::new();
    loop {
        let label = dir.strip_prefix(&lib.root).unwrap_or(&dir);
        let command = grid.browse(&mut t, &keys, label, &status)?;
        match command {
            'q' => return Ok(()),
            'p' => {
                grid.invalidate();
                match choose(&mut t, &lib, Some(&dir)) {
                    Ok(Some(pair)) => {
                        (dir, keys) = pair;
                        grid = Grid::default();
                        status.clear()
                    }
                    Ok(None) => (),
                    Err(e) => status = e.to_string(),
                }
            }
            's' => {
                if let Some(blocked) = start_blocked(&keys, &mut grid) {
                    status = blocked;
                    continue;
                }
                let title = format!(
                    "Type run (foreground) or daemon (background). Quit Elgato first. Layout: {}",
                    label.display()
                );
                let Some(answer) = form::input(
                    &mut t,
                    &title,
                    vec![],
                    false,
                    || grid.draw(&keys, label, ""),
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
                    Ok(fresh) => keys = fresh,
                    Err(e) => {
                        status = e.to_string();
                        continue;
                    }
                }
                if let Some(blocked) = start_blocked(&keys, &mut grid) {
                    status = blocked;
                    continue;
                }
                let binary = env::current_exe()?.with_file_name("open-streamdeck");
                if let Err(blocked) = controller_check(&binary, &dir) {
                    status = blocked;
                    continue;
                }
                drop(t);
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
            _ => {
                status = match edit(&mut t, command, &grid, &mut keys, &dir, label) {
                    Ok(true) => {
                        grid.invalidate();
                        "Saved".into()
                    }
                    Ok(false) => "Cancelled; no changes".into(),
                    Err(e) => e.to_string(),
                }
            }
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
