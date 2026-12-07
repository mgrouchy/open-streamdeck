#[path = "import-profile/builtins.rs"]
mod builtins;
#[path = "import-profile/sync.rs"]
mod sync;

use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fmt::Write as _,
    fs,
    io::{self, Write as _},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    process::{Command, ExitCode},
};

use open_streamdeck::layout::{MAPPED, REPORT, UNSUPPORTED};

// Delegate JSON decoding to the macOS plist utility. No parser or image codec
// is linked into either binary. Each field lookup is a one-time import cost.
// plutil reads the private snapshot `file`; errors name the source `origin`.
struct Manifest {
    file: PathBuf,
    origin: PathBuf,
}

impl Manifest {
    #[cfg(test)]
    fn at(file: PathBuf) -> Self {
        Self {
            origin: file.clone(),
            file,
        }
    }

    fn field(&self, path: &str, kind: &str) -> Option<String> {
        let out = Command::new("/usr/bin/plutil")
            .args(["-extract", path, "raw", "-expect", kind, "-o", "-"])
            .arg(&self.file)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        // plutil terminates every raw value with exactly one newline; keep any of the value's own.
        let text = String::from_utf8(out.stdout).ok()?;
        text.strip_suffix('\n').map(str::to_owned)
    }

    // Keep an unmapped key's saved definition as data for a later mapping. It may hold
    // plugin credentials, so it is private; a value plutil cannot express as JSON is skipped.
    fn keep_source(&self, key: &str, to: &Path) {
        let Ok(out) = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "json", "-o", "-"])
            .arg(&self.file)
            .output()
        else {
            return;
        };
        if out.status.success()
            && let Ok(mut file) = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(to)
        {
            let _ = file.write_all(&out.stdout);
        }
    }

    fn required(&self, path: &str, kind: &str) -> io::Result<String> {
        self.field(path, kind).ok_or_else(|| {
            io::Error::other(format!(
                "{}: missing or invalid {path}",
                self.origin.display()
            ))
        })
    }

    fn count(&self, path: &str) -> io::Result<usize> {
        self.required(path, "array")?
            .parse()
            .map_err(io::Error::other)
    }
}

fn slot(position: &str) -> Option<usize> {
    let (x, y) = position.split_once(',')?;
    let (x, y): (usize, usize) = (x.parse().ok()?, y.parse().ok()?);
    if x < 5 && y < 3 && position == format!("{x},{y}") {
        Some(1 + x + 5 * y)
    } else {
        None
    }
}

struct Mapping {
    definition: String,
    music_icon: Option<&'static str>,
    launches: Option<String>,
}

#[derive(Default)]
struct Report {
    text: String,
    mapped: usize,
    inactive: usize,
}

struct Page {
    dir: PathBuf,
    manifest: Option<Manifest>,
}

// Read-only inputs outside the profile, and private scratch space inside dest.
struct Paths {
    plugins: PathBuf,
    scratch: PathBuf,
}

struct Navigation {
    device: Option<String>,
    pages: Vec<String>,                // output names in manifest order
    folders: BTreeMap<String, String>, // source IDs to safe, stable child names
    queue: Vec<(String, String)>,
    index: usize,
}

impl Navigation {
    fn child(&mut self, id: String) -> Option<String> {
        let id = id.to_ascii_lowercase();
        let name = self.folders.get(&id)?.clone();
        if !self.queue.iter().any(|(other, _)| other == &id) {
            self.queue.push((id, name.clone()));
        }
        Some(name)
    }
}

fn audio(page: &Manifest, key: &str, scope: &str) -> Option<String> {
    let setting = |name: &str| page.field(&format!("{key}.Settings.{name}"), "string");
    let device = setting("deviceId")?;
    let uid = device.strip_suffix(&format!("_{scope}"))?;
    let name = setting("friendlyName")?;
    if [uid, &name]
        .iter()
        .any(|s| s.is_empty() || s.contains(['\n', '\r', '\0']))
    {
        return None;
    }
    let action = match setting("action")?.as_str() {
        "mute" => "mute".into(),
        "adjust" => format!(
            "adjust\n{}",
            setting("volumeStep")
                .or_else(|| page.field(&format!("{key}.Settings.volumeStep"), "integer"))?
                .parse::<i8>()
                .ok()?
        ),
        _ => return None,
    };
    let text = format!("deck:audio\n{scope}\n{uid}\n{name}\n{action}\n");
    open_streamdeck::layout::arguments(&text).ok()?;
    Some(text)
}

fn mapping(page: &Manifest, key: &str, id: &str, nav: &mut Navigation) -> Option<Mapping> {
    let binding = |definition| {
        Some(Mapping {
            definition,
            music_icon: None,
            launches: None,
        })
    };
    let (command, icon) = match id {
        "com.elgato.applemusic.play" => ("playpause", "btn_music_play"),
        "com.elgato.applemusic.previous" => ("previous track", "btn_music_prev"),
        "com.elgato.applemusic.next" => ("next track", "btn_music_next"),
        "com.elgato.applemusic.shuffle" => (
            "set shuffle enabled to not (shuffle enabled)",
            "btn_music_shuffle",
        ),
        "com.elgato.streamdeck.system.hotkey" => {
            return binding(hotkey(page, key)?);
        }
        "com.elgato.streamdeck.page.next"
        | "com.elgato.streamdeck.page.previous"
        | "com.elgato.streamdeck.page.goto" => {
            let i = match id {
                "com.elgato.streamdeck.page.next" => nav.index + 1,
                "com.elgato.streamdeck.page.previous" if nav.index < nav.pages.len() => {
                    nav.index.checked_sub(1)?
                }
                "com.elgato.streamdeck.page.goto" => page
                    .field(&format!("{key}.Settings.PageIndex"), "integer")?
                    .parse::<usize>()
                    .ok()?
                    .checked_sub(1)?,
                _ => return None,
            };
            return binding(format!("deck:page\n{}\n", nav.pages.get(i)?));
        }
        "com.elgato.streamdeck.profile.rotate" => {
            let target = page.field(&format!("{key}.Settings.ProfileUUID"), "string")?;
            let device = page
                .field(&format!("{key}.Settings.DeviceUUID"), "string")
                .unwrap_or_default();
            if (!device.is_empty()
                && !nav
                    .device
                    .as_ref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&device)))
                || !open_streamdeck::layout::uuid(&target)
            {
                return None;
            }
            return binding(format!("deck:profile\n{}\n", target.to_ascii_lowercase()));
        }
        "com.elgato.streamdeck.profile.openchild" => {
            let folder =
                nav.child(page.field(&format!("{key}.Settings.ProfileUUID"), "string")?)?;
            return binding(format!("deck:folder\n{folder}\n"));
        }
        "com.elgato.streamdeck.profile.backtoparent" if nav.index >= nav.pages.len() => {
            return binding("deck:back\n".into());
        }
        "com.elgato.streamdeck.system.sleep"
            if page
                .field(&format!("{key}.Settings.DeviceUUID"), "string")
                .is_none_or(|s| s.is_empty()) =>
        {
            return binding("deck:blank\n".into());
        }
        "com.elgato.volume-controller.output-device-control" => {
            return binding(audio(page, key, "output")?);
        }
        "com.elgato.volume-controller.input-device-control" => {
            return binding(audio(page, key, "input")?);
        }
        _ => {
            let definition = builtins::definition(page, key, id)?;
            // Open and Website bindings end with the literal path or URL they launch.
            let launches = builtins::LAUNCHERS
                .contains(&id)
                .then(|| definition.lines().last().map(str::to_owned))
                .flatten();
            return Some(Mapping {
                definition,
                music_icon: None,
                launches,
            });
        }
    };
    Some(Mapping {
        definition: format!("/usr/bin/osascript\n-e\ntell application \"Music\" to {command}\n"),
        music_icon: Some(icon),
        launches: None,
    })
}

fn hotkey(page: &Manifest, key: &str) -> Option<String> {
    let keys = format!("{key}.Settings.Hotkeys");
    let mut chord = None;
    for i in 0..page.count(&keys).ok()? {
        let field = |name, kind| page.field(&format!("{keys}.{i}.{name}"), kind);
        let code: i32 = field("NativeCode", "integer")?.parse().ok()?;
        if matches!(code, -1 | 146) && field("QTKeyCode", "integer").as_deref() == Some("33554431")
        {
            continue;
        }
        if !(0..=127).contains(&code) || chord.is_some() {
            return None;
        }
        let mut text = format!("deck:key\n{code}\n");
        for (name, modifier) in [
            ("KeyCmd", "command"),
            ("KeyCtrl", "control"),
            ("KeyOption", "option"),
            ("KeyShift", "shift"),
        ] {
            if field(name, "bool")? == "true" {
                writeln!(text, "{modifier}").unwrap()
            }
        }
        chord = Some(text);
    }
    chord
}

// Never follow a manifest's image path outside its page (including symlinks).
fn asset(root: &Path, relative: &Path) -> Option<PathBuf> {
    if !relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let file = root.join(relative).canonicalize().ok()?;
    (file.starts_with(root) && file.is_file()).then_some(file)
}

fn import_page(
    source: &Page,
    dest: &Path,
    paths: &Paths,
    nav: &mut Navigation,
    report: &mut Report,
    occupied: &mut [bool; 15],
    pinned: bool,
) -> io::Result<()> {
    let directory = &source.dir;
    let page = source
        .manifest
        .as_ref()
        .ok_or_else(|| io::Error::other("missing page manifest"))?;
    let mut seen = [false; 15];
    for c in 0..page.count("Controllers")? {
        if page.required(&format!("Controllers.{c}.Type"), "string")? != "Keypad" {
            writeln!(report.text, "Skipped non-keypad controller {c}").unwrap();
            continue;
        }
        let actions = format!("Controllers.{c}.Actions");
        let Some(positions) = page.field(&actions, "dictionary") else {
            writeln!(report.text, "Controller {c}: no action dictionary").unwrap();
            continue;
        };
        for pos in positions.lines() {
            let Some(n) = slot(pos) else {
                writeln!(report.text, "Skipped invalid position {:?}", pos).unwrap();
                continue;
            };
            if pinned && occupied[n - 1] {
                continue;
            }
            if seen[n - 1] {
                return Err(io::Error::other(format!("duplicate slot {n}")));
            }
            seen[n - 1] = true;
            occupied[n - 1] = true;
            let key = format!("{actions}.{pos}");
            let id = page.required(&format!("{key}.UUID"), "string")?;
            let mapped = mapping(page, &key, &id, nav);
            if let Some(m) = &mapped {
                fs::write(dest.join(format!("{n:02}.action")), &m.definition)?;
            }
            let state = page
                .field(&format!("{key}.State"), "integer")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let custom = page
                .field(&format!("{key}.States.{state}.Image"), "string")
                .filter(|s| !s.is_empty());
            let image = if let Some(path) = &custom {
                asset(directory, Path::new(path))
            } else {
                mapped.as_ref().and_then(|m| m.music_icon).and_then(|name| {
                    asset(
                        &paths.plugins,
                        Path::new(&format!("com.elgato.applemusic.sdPlugin/Images/{name}.png")),
                    )
                })
            };
            let art = if image.is_some_and(|p| {
                open_streamdeck::artwork::panel_jpeg(&p, &dest.join(format!("{n:02}.jpg"))).is_ok()
            }) {
                "static icon"
            } else if custom.is_some() {
                "custom icon not converted"
            } else {
                "blank icon"
            };
            let art = if art == "blank icon"
                && let Some(m) = &mapped
                && let Some(glyph) = glyph(&id, &m.definition)
            {
                generated(&paths.scratch, &dest.join(format!("{n:02}.jpg")), glyph)
            } else {
                art
            };
            let status = if mapped.is_some() {
                report.mapped += 1;
                MAPPED
            } else {
                report.inactive += 1;
                page.keep_source(&key, &dest.join(format!("{n:02}.source.json")));
                UNSUPPORTED
            };
            let note = if mapped.is_some() {
                ""
            } else {
                match id.as_str() {
                    "com.nuagic.myip.action" => " (requires live IP plugin)",
                    "com.elgato.streamdeck.profile.rotate" => {
                        " (requires an explicit profile UUID on the same device)"
                    }
                    "com.elgato.streamdeck.profile.openchild" => {
                        " (child folder not found in bundle)"
                    }
                    "com.elgato.streamdeck.page.goto"
                    | "com.elgato.streamdeck.page.next"
                    | "com.elgato.streamdeck.page.previous" => " (no matching listed destination)",
                    "com.elgato.streamdeck.system.text" => {
                        " (clipboard and text-mode semantics not implemented)"
                    }
                    _ => " (no verified native mapping for these settings)",
                }
            };
            let launches = match mapped.as_ref().and_then(|m| m.launches.as_ref()) {
                Some(target) => format!("; key launches {target:?}"),
                None => String::new(),
            };
            writeln!(
                report.text,
                "{n:02} [{pos}] {status}: {}{launches} | {art}{note}",
                id.escape_debug()
            )
            .unwrap();
        }
    }
    Ok(())
}

// Fixed glyphs only; never embed manifest text or source paths into SVG markup.
fn glyph(id: &str, definition: &str) -> Option<&'static str> {
    Some(match id {
        "com.elgato.streamdeck.page.next" => "M19 36h34m-14-14 14 14-14 14",
        "com.elgato.streamdeck.page.previous" => "M53 36H19m14-14L19 36l14 14",
        "com.elgato.streamdeck.profile.rotate" => "M17 22h30v22H17z M25 50h30V29",
        "com.elgato.streamdeck.page.goto" => "M18 24h28v25H18z M33 35h23m-6-6 6 6-6 6",
        "com.elgato.streamdeck.profile.openchild" => "M12 24h19l5 6h23v23H12z",
        "com.elgato.streamdeck.profile.backtoparent" => "M54 49V34H18m11-11L18 34l11 11",
        "com.elgato.streamdeck.system.sleep" => "M47 48a19 19 0 0 1-17-29 20 20 0 1 0 17 29z",
        _ if definition.starts_with("deck:audio\n") && definition.ends_with("\nmute\n") => {
            "M23 28h7l8-8v32l-8-8h-7z M44 30l12 12m0-12L44 42"
        }
        _ if definition.starts_with("deck:audio\n")
            && definition.lines().last()?.starts_with('-') =>
        {
            "M19 36h34"
        }
        _ if definition.starts_with("deck:audio\n") => "M19 36h34M36 19v34",
        _ => return None,
    })
}

fn draw_glyph(scratch: &Path, jpg: &Path, d: &str) -> io::Result<()> {
    let svg = scratch.join("glyph.svg");
    fs::write(
        &svg,
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="72" height="72"><rect width="72" height="72" fill="#282737"/><path d="{d}" fill="none" stroke="#e3dafa" stroke-width="4" stroke-linejoin="round" stroke-linecap="round"/></svg>"##
        ),
    )?;
    open_streamdeck::artwork::panel_jpeg(&svg, jpg)
}

// A failed symbol leaves the key blank, like any other art that cannot be converted.
fn generated(scratch: &Path, jpg: &Path, d: &str) -> &'static str {
    match draw_glyph(scratch, jpg, d) {
        Ok(()) => "generated icon",
        Err(_) => "generated icon not converted",
    }
}

// Installed profiles use UUID directories. Some unpacked exports encode those same
// 128 bits in 26 base32 digits (two padding bits) followed by a literal Z.
fn directory_id(name: &str) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstvw";
    let lower = name.to_ascii_lowercase();
    if let Some(digits) = lower.strip_suffix('z').filter(|s| s.len() == 26) {
        let mut value = 0u128;
        for (i, c) in digits.bytes().enumerate() {
            let Some(digit) = ALPHABET.iter().position(|&d| d == c) else {
                return lower;
            };
            if i == 25 {
                if digit & 3 != 0 {
                    return lower;
                }
                value = (value << 3) | (digit >> 2) as u128;
            } else {
                value = (value << 5) | digit as u128;
            }
        }
        let hex = format!("{value:032x}");
        return format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        );
    }
    lower
}

// Copy a manifest before reading it field by field: Elgato may rewrite the
// source while it is running, and each field is a separate plutil read.
fn snapshot(root: &Path, scratch: &Path, name: &str) -> io::Result<Option<Manifest>> {
    let Some(file) = asset(root, Path::new("manifest.json")) else {
        return Ok(None);
    };
    let copy = scratch.join(name);
    fs::copy(&file, &copy)?;
    Ok(Some(Manifest {
        file: copy,
        origin: file,
    }))
}

fn convert(source: &Path, dest: &Path) -> io::Result<String> {
    let scratch = dest.join(".import-scratch");
    fs::DirBuilder::new().mode(0o700).create(&scratch)?;
    let manifest = snapshot(source, &scratch, "profile.json")?
        .ok_or_else(|| io::Error::other("missing profile manifest"))?;
    let pages = source.join("Profiles");
    let mut dirs = BTreeMap::new();
    for entry in fs::read_dir(&pages)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Some(id) = entry.file_name().to_str().map(directory_id) else {
            continue;
        };
        let dir = entry.path();
        let manifest = snapshot(&dir, &scratch, &format!("page-{}.json", dirs.len()))?;
        if dirs.insert(id, Page { dir, manifest }).is_some() {
            return Err(io::Error::other("ambiguous page directory"));
        }
    }
    if manifest.required("Device.Model", "string")? != "20GBA9901" {
        return Err(io::Error::other("only MK.2 model 20GBA9901 is supported"));
    }
    let current = manifest.required("Pages.Current", "string")?;
    let paths = Paths {
        plugins: source
            .parent()
            .and_then(Path::parent)
            .unwrap_or(source)
            .join("Plugins"),
        scratch,
    };
    let mut report = Report {
        text: "Root is the active listed page (first listed page when none is active). Navigation uses the source page order.\nStatic art only. Page keys switch layouts; sleep blanks the deck until the next press. Audio changes once per press, not on hold.\n".into(),
        ..Report::default()
    };
    let ids = (0..manifest.count("Pages.Pages")?)
        .map(|i| {
            manifest
                .required(&format!("Pages.Pages.{i}"), "string")
                .map(|s| s.to_ascii_lowercase())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let active = ids
        .iter()
        .position(|id| id.eq_ignore_ascii_case(&current))
        .unwrap_or(0);
    if ids.is_empty() {
        return Err(io::Error::other("profile has no listed pages"));
    }
    let mut queue = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        if ids[..i].contains(id) {
            return Err(io::Error::other("duplicate page id"));
        }
        queue.push((
            id.clone(),
            if i == active {
                ".".into()
            } else {
                format!("page-{:02}", i + 1)
            },
        ));
    }
    let default = manifest
        .field("Pages.Default", "string")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let folders = dirs
        .keys()
        .filter(|id| !ids.contains(id) && **id != default)
        .enumerate()
        .map(|(i, id)| (id.clone(), format!("folder-{:02}", i + 1)))
        .collect();
    if let Some(id) = source
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| open_streamdeck::layout::uuid(s))
    {
        fs::write(
            dest.join(open_streamdeck::layout::SOURCE_ID),
            format!("{}\n", id.to_ascii_lowercase()),
        )?;
    }
    let mut nav = Navigation {
        device: manifest.field("Device.UUID", "string"),
        pages: queue.iter().map(|(_, layout)| layout.clone()).collect(),
        folders,
        queue,
        index: 0,
    };
    while let Some((id, layout)) = nav.queue.get(nav.index).cloned() {
        let page = dirs
            .get(&id)
            .ok_or_else(|| io::Error::other(format!("missing page {id:?}")))?;
        if !page.dir.canonicalize()?.starts_with(source) {
            return Err(io::Error::other("page outside source profile"));
        }
        let output = dest.join(&layout);
        if layout != "." {
            fs::create_dir(&output)?;
        }
        writeln!(report.text, "\nPage {} -> {layout}", nav.index + 1).unwrap();
        let mut occupied = [false; 15];
        import_page(
            page,
            &output,
            &paths,
            &mut nav,
            &mut report,
            &mut occupied,
            false,
        )?;
        if nav.index < nav.pages.len()
            && !ids.contains(&default)
            && let Some(pins) = dirs.get(&default)
        {
            if !pins.dir.canonicalize()?.starts_with(source) {
                return Err(io::Error::other("pinned layout outside source profile"));
            }
            import_page(
                pins,
                &output,
                &paths,
                &mut nav,
                &mut report,
                &mut occupied,
                true,
            )?;
        }
        nav.index += 1;
    }
    writeln!(
        report.text,
        "\nSummary: {} mapped, {} inactive across {} layouts.",
        report.mapped,
        report.inactive,
        nav.queue.len()
    )
    .unwrap();
    fs::remove_dir_all(&paths.scratch)?;
    fs::write(dest.join(REPORT), &report.text)?;
    Ok(report.text)
}

fn import(source: &Path, dest: &Path) -> io::Result<String> {
    let source = source.canonicalize()?;
    // On a new machine the library does not exist yet. Resolve the nearest existing
    // ancestor so the checks below also cover the directories about to be created.
    let wanted = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut existing = wanted;
    let mut missing = Vec::new();
    while !existing.exists() {
        missing.push(
            existing.file_name().ok_or_else(|| {
                io::Error::other(format!("no such directory: {}", wanted.display()))
            })?,
        );
        existing = existing
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
    }
    let mut parent = existing.canonicalize()?;
    parent.extend(missing.iter().rev());
    if parent.starts_with(&source)
        || parent
            .ancestors()
            .any(|p| p.extension() == Some(OsStr::new("sdProfile")))
    {
        return Err(io::Error::other(
            "destination must be outside Elgato profiles",
        ));
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&parent)?;
    // Claim a new private directory, never merge into a user's existing files.
    fs::DirBuilder::new().mode(0o700).create(dest)?;
    let result = convert(&source, dest);
    if let Err(e) = &result
        && let Err(cleanup) = fs::remove_dir_all(dest)
    {
        return Err(io::Error::new(
            e.kind(),
            format!("{e}; also could not remove {}: {cleanup}", dest.display()),
        ));
    }
    result
}

// Ask a running background controller to show the synced page. None running is fine.
fn reload() {
    let reloaded = env::current_exe().is_ok_and(|exe| {
        Command::new(exe.with_file_name("open-streamdeck"))
            .args(["daemon", "reload"])
            .output()
            .is_ok_and(|out| out.status.success())
    });
    if reloaded {
        eprintln!("Reloaded the running controller.");
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [mode, profile, source @ ..] if mode == "sync" && source.len() <= 1 => {
            sync::sync(Path::new(profile), source.first().map(Path::new)).inspect(|_| reload())
        }
        [source, dest] => import(Path::new(source), Path::new(dest)),
        _ => {
            eprintln!(
                "usage: import-profile SOURCE.sdProfile NEW_DIRECTORY\n       import-profile sync IMPORTED_PROFILE [SOURCE.sdProfile]"
            );
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(report) => {
            print!("{report}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("import failed: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("import-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn field_strips_only_the_plutil_terminator() {
        let dir = scratch("field");
        let json = dir.join("m.json");
        fs::write(&json, r#"{"plain":"x","newline":"x\n","empty":"","n":5}"#).unwrap();
        let m = Manifest::at(json);
        assert_eq!(m.field("plain", "string").as_deref(), Some("x"));
        assert_eq!(m.field("newline", "string").as_deref(), Some("x\n"));
        assert_eq!(m.field("empty", "string").as_deref(), Some(""));
        assert_eq!(m.field("n", "integer").as_deref(), Some("5"));
        assert_eq!(m.field("n", "string"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_glyph_degrades_to_a_blank_key() {
        let dir = scratch("glyph");
        let jpg = dir.join("01.jpg");
        let d = "M19 36h34";
        assert_eq!(
            generated(&dir.join("missing"), &jpg, d),
            "generated icon not converted"
        );
        assert!(!jpg.exists());
        assert_eq!(generated(&dir, &jpg, d), "generated icon");
        assert!(jpg.is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn music_play_pause_is_the_controller_toggle() {
        let mut nav = Navigation {
            device: None,
            pages: Vec::new(),
            folders: BTreeMap::new(),
            queue: Vec::new(),
            index: 0,
        };
        let page = Manifest::at(PathBuf::from("/nonexistent"));
        let m = mapping(&page, "key", "com.elgato.applemusic.play", &mut nav).unwrap();
        assert_eq!(
            open_streamdeck::layout::arguments(&m.definition).unwrap(),
            open_streamdeck::layout::MUSIC_TOGGLE
        );
    }
}
