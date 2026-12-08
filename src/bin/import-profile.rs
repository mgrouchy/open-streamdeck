#[path = "import-profile/builtins.rs"]
mod builtins;
#[path = "import-profile/sync.rs"]
mod sync;
#[path = "import-profile/title.rs"]
mod title;

use std::{
    collections::BTreeMap,
    env,
    fmt::{self, Write as _},
    fs,
    io::{self, Write as _},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    process::{Command, ExitCode},
};

use open_streamdeck::{
    audio::Operation,
    layout::{
        Binding, COLS, KEYS, MAPPED, PAGE_ID, REPORT, ROWS, SOURCE_ID, UNSUPPORTED, arguments,
        in_elgato_profile, parent_dir, slot_file, uuid,
    },
    report::{self, Row},
};

// plutil's output for `file`, or None when it fails.
fn plutil(args: &[&str], file: &Path) -> Option<Vec<u8>> {
    Command::new("/usr/bin/plutil")
        .args(args)
        .arg(file)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| out.stdout)
}

// Each layout lists the actions the import wrote, as `NN HASH` lines, so a sync can
// tell an untouched imported key from one the user rebound.
const IMPORTED: &str = ".deck-imported";

// FNV-1a: stable across builds, unlike std's hasher.
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
    })
}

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
        let out = plutil(
            &["-extract", path, "raw", "-expect", kind, "-o", "-"],
            &self.file,
        )?;
        // plutil terminates every raw value with exactly one newline; keep any of the value's own.
        let text = String::from_utf8(out).ok()?;
        text.strip_suffix('\n').map(str::to_owned)
    }

    // One of the key's own settings, such as "path".
    fn setting(&self, key: &str, name: &str, kind: &str) -> Option<String> {
        self.field(&format!("{key}.Settings.{name}"), kind)
    }

    // Keep an unmapped key's saved definition as data for a later mapping. It may hold
    // plugin credentials, so it is private; a value plutil cannot express as JSON is skipped.
    fn keep_source(&self, key: &str, to: &Path) {
        if let Some(out) = plutil(&["-extract", key, "json", "-o", "-"], &self.file)
            && let Ok(mut file) = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(to)
        {
            let _ = file.write_all(&out);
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
    if x < COLS && y < ROWS && position == format!("{x},{y}") {
        Some(1 + x + COLS * y)
    } else {
        None
    }
}

struct Mapping {
    definition: String,
    // Art from an installed Elgato plugin, relative to Elgato's Plugins directory.
    icon: Option<String>,
    // The literal path or URL an Open, Website or Soundboard key launches.
    launches: Option<String>,
}

impl Mapping {
    fn plain(definition: String) -> Self {
        Self {
            definition,
            icon: None,
            launches: None,
        }
    }

    fn launching(definition: String, target: &str) -> Self {
        Self {
            launches: Some(target.to_owned()),
            ..Self::plain(definition)
        }
    }
}

struct Report {
    text: String,
    mapped: usize,
    inactive: usize,
}

struct Page {
    dir: PathBuf,
    manifest: Option<Manifest>,
}

type Pages = BTreeMap<String, Page>;

// One key on a source page; `key` is its path in the page manifest.
struct Action<'a> {
    dir: &'a Path,
    manifest: &'a Manifest,
    key: String,
}

struct Navigation {
    device: Option<String>,
    // Listed pages come first in the queue, in manifest order; folders follow as found.
    listed: usize,
    folders: BTreeMap<String, String>, // source IDs to safe, stable child names
    queue: Vec<(String, String)>,
    index: usize,
    // The Default page, whose keys fill empty slots on every listed page.
    pins: Option<String>,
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

    fn in_folder(&self) -> bool {
        self.index >= self.listed
    }

    fn page(&self, i: usize) -> Option<Mapping> {
        let (_, name) = self.queue[..self.listed].get(i)?;
        Some(Mapping::plain(format!("deck:page\n{name}\n")))
    }
}

fn audio(page: &Manifest, key: &str, scope: &str) -> Option<String> {
    let setting = |name| page.setting(key, name, "string");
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
                .or_else(|| page.setting(key, "volumeStep", "integer"))?
                .parse::<i8>()
                .ok()?
        ),
        _ => return None,
    };
    let text = format!("deck:audio\n{scope}\n{uid}\n{name}\n{action}\n");
    arguments(&text).ok()?;
    Some(text)
}

fn music(id: &str) -> Option<Mapping> {
    let (command, icon) = match id {
        "com.elgato.applemusic.play" => ("playpause", "btn_music_play"),
        "com.elgato.applemusic.previous" => ("previous track", "btn_music_prev"),
        "com.elgato.applemusic.next" => ("next track", "btn_music_next"),
        "com.elgato.applemusic.shuffle" => (
            "set shuffle enabled to not (shuffle enabled)",
            "btn_music_shuffle",
        ),
        _ => return None,
    };
    Some(Mapping {
        definition: format!("/usr/bin/osascript\n-e\ntell application \"Music\" to {command}\n"),
        icon: Some(format!("com.elgato.applemusic.sdPlugin/Images/{icon}.png")),
        launches: None,
    })
}

fn mapping(page: &Manifest, key: &str, id: &str, nav: &mut Navigation) -> Option<Mapping> {
    match id {
        "com.elgato.streamdeck.system.hotkey" => hotkey(page, key).map(Mapping::plain),
        "com.elgato.streamdeck.page.next" => nav.page(nav.index + 1),
        "com.elgato.streamdeck.page.previous" if !nav.in_folder() => {
            nav.page(nav.index.checked_sub(1)?)
        }
        "com.elgato.streamdeck.page.goto" => nav.page(
            page.setting(key, "PageIndex", "integer")?
                .parse::<usize>()
                .ok()?
                .checked_sub(1)?,
        ),
        "com.elgato.streamdeck.profile.rotate" => {
            let target = page.setting(key, "ProfileUUID", "string")?;
            let device = page
                .setting(key, "DeviceUUID", "string")
                .unwrap_or_default();
            let here = device.is_empty()
                || nav
                    .device
                    .as_ref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&device));
            (here && uuid(&target))
                .then(|| Mapping::plain(format!("deck:profile\n{}\n", target.to_ascii_lowercase())))
        }
        "com.elgato.streamdeck.profile.openchild" => {
            let folder = nav.child(page.setting(key, "ProfileUUID", "string")?)?;
            Some(Mapping::plain(format!("deck:folder\n{folder}\n")))
        }
        "com.elgato.streamdeck.profile.backtoparent" if nav.in_folder() => {
            Some(Mapping::plain("deck:back\n".into()))
        }
        "com.elgato.streamdeck.system.sleep"
            if page
                .setting(key, "DeviceUUID", "string")
                .is_none_or(|s| s.is_empty()) =>
        {
            Some(Mapping::plain("deck:blank\n".into()))
        }
        "com.elgato.volume-controller.output-device-control" => {
            audio(page, key, "output").map(Mapping::plain)
        }
        "com.elgato.volume-controller.input-device-control" => {
            audio(page, key, "input").map(Mapping::plain)
        }
        _ => music(id).or_else(|| builtins::mapping(page, key, id)),
    }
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

// What the importer knows about an Elgato action id beyond its mapping.
struct Known {
    // A fixed glyph for a mapped key without art. Never embed manifest text or
    // source paths into SVG markup.
    glyph: Option<&'static str>,
    // Why a key with this id stayed unmapped.
    unmapped: &'static str,
}

fn known(id: &str) -> Known {
    const NO_DESTINATION: &str = "no matching listed destination";
    const UNVERIFIED: &str = "no verified native mapping for these settings";
    let (glyph, unmapped) = match id {
        "com.elgato.streamdeck.page.next" => (Some("M19 36h34m-14-14 14 14-14 14"), NO_DESTINATION),
        "com.elgato.streamdeck.page.previous" => {
            (Some("M53 36H19m14-14L19 36l14 14"), NO_DESTINATION)
        }
        "com.elgato.streamdeck.page.goto" => (
            Some("M18 24h28v25H18z M33 35h23m-6-6 6 6-6 6"),
            NO_DESTINATION,
        ),
        "com.elgato.streamdeck.profile.rotate" => (
            Some("M17 22h30v22H17z M25 50h30V29"),
            "requires an explicit profile UUID on the same device",
        ),
        "com.elgato.streamdeck.profile.openchild" => (
            Some("M12 24h19l5 6h23v23H12z"),
            "child folder not found in bundle",
        ),
        "com.elgato.streamdeck.profile.backtoparent" => {
            (Some("M54 49V34H18m11-11L18 34l11 11"), UNVERIFIED)
        }
        "com.elgato.streamdeck.system.sleep" => (
            Some("M47 48a19 19 0 0 1-17-29 20 20 0 1 0 17 29z"),
            UNVERIFIED,
        ),
        "com.nuagic.myip.action" => (None, "requires live IP plugin"),
        "com.kolaborate.meeting-controls.reaction" => {
            (None, "Meet reactions have no keyboard shortcut")
        }
        _ if id.starts_with("com.kolaborate.meeting-controls.") => (
            None,
            "install the repository's plugins/meeting to map this key, then reimport",
        ),
        "com.elgato.streamdeck.system.text" => {
            (None, "clipboard and text-mode semantics not implemented")
        }
        _ => (None, UNVERIFIED),
    };
    Known { glyph, unmapped }
}

fn glyph(id: &str, definition: &str) -> Option<&'static str> {
    if let Some(glyph) = known(id).glyph {
        return Some(glyph);
    }
    let args = arguments(definition).ok()?;
    let Binding::Audio(control) = Binding::parse(&args)? else {
        return None;
    };
    Some(match control.operation {
        Operation::ToggleMute => "M23 28h7l8-8v32l-8-8h-7z M44 30l12 12m0-12L44 42",
        Operation::Adjust(step) if step < 0 => "M19 36h34",
        Operation::Adjust(_) => "M19 36h34M36 19v34",
    })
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

// How a key's icon was made.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Art {
    Static,
    CustomFailed,
    Blank,
    Generated,
    GeneratedFailed,
}

impl fmt::Display for Art {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Static => "static icon",
            Self::CustomFailed => "custom icon not converted",
            Self::Blank => "blank icon",
            Self::Generated => "generated icon",
            Self::GeneratedFailed => "generated icon not converted",
        })
    }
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
fn generated(scratch: &Path, jpg: &Path, d: &str) -> Art {
    match draw_glyph(scratch, jpg, d) {
        Ok(()) => Art::Generated,
        Err(_) => Art::GeneratedFailed,
    }
}

struct Importer {
    // Elgato's installed plugins, read only for Music icons.
    plugins: PathBuf,
    // Private scratch space inside the destination.
    scratch: PathBuf,
    nav: Navigation,
    report: Report,
}

impl Importer {
    // Every queued page, and folders as their keys reach them. Returns the report.
    fn run(mut self, pages: &Pages, dest: &Path) -> io::Result<String> {
        while let Some((id, layout)) = self.nav.queue.get(self.nav.index).cloned() {
            let page = pages
                .get(&id)
                .ok_or_else(|| io::Error::other(format!("missing page {id:?}")))?;
            let output = dest.join(&layout);
            if layout != "." {
                fs::create_dir(&output)?;
            }
            fs::write(output.join(PAGE_ID), format!("{id}\n"))?;
            writeln!(
                self.report.text,
                "\nPage {} -> {layout}",
                self.nav.index + 1
            )
            .unwrap();
            let taken = self.page(page, &output, [false; KEYS])?;
            if !self.nav.in_folder()
                && let Some(pins) = self.nav.pins.as_ref().and_then(|id| pages.get(id))
            {
                self.page(pins, &output, taken)?;
            }
            self.nav.index += 1;
        }
        let Report {
            mut text,
            mapped,
            inactive,
        } = self.report;
        let layouts = self.nav.queue.len();
        writeln!(
            text,
            "\nSummary: {mapped} mapped, {inactive} inactive across {layouts} layouts."
        )
        .unwrap();
        Ok(text)
    }

    // Imports every key on a free slot and returns the slots it filled.
    fn page(&mut self, page: &Page, dest: &Path, taken: [bool; KEYS]) -> io::Result<[bool; KEYS]> {
        let manifest = page
            .manifest
            .as_ref()
            .ok_or_else(|| io::Error::other("missing page manifest"))?;
        let mut filled = [false; KEYS];
        for c in 0..manifest.count("Controllers")? {
            if manifest.required(&format!("Controllers.{c}.Type"), "string")? != "Keypad" {
                writeln!(self.report.text, "Skipped non-keypad controller {c}").unwrap();
                continue;
            }
            let actions = format!("Controllers.{c}.Actions");
            let Some(positions) = manifest.field(&actions, "dictionary") else {
                writeln!(self.report.text, "Controller {c}: no action dictionary").unwrap();
                continue;
            };
            for pos in positions.lines() {
                let Some(n) = slot(pos) else {
                    writeln!(self.report.text, "Skipped invalid position {:?}", pos).unwrap();
                    continue;
                };
                if taken[n - 1] {
                    continue;
                }
                if filled[n - 1] {
                    return Err(io::Error::other(format!("duplicate slot {n}")));
                }
                filled[n - 1] = true;
                let action = Action {
                    dir: &page.dir,
                    manifest,
                    key: format!("{actions}.{pos}"),
                };
                self.key(&action, dest, n, pos)?;
            }
        }
        Ok(filled)
    }

    fn key(&mut self, action: &Action, dest: &Path, n: usize, position: &str) -> io::Result<()> {
        let Action { manifest, key, .. } = action;
        let id = manifest.required(&format!("{key}.UUID"), "string")?;
        let mapped = mapping(manifest, key, &id, &mut self.nav);
        if let Some(m) = &mapped {
            fs::write(slot_file(dest, n, "action"), &m.definition)?;
            let mut list = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dest.join(IMPORTED))?;
            writeln!(list, "{n:02} {:016x}", fingerprint(m.definition.as_bytes()))?;
        }
        let jpg = slot_file(dest, n, "jpg");
        let state = manifest
            .field(&format!("{key}.State"), "integer")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        let art = self.art(action, state, &id, mapped.as_ref(), &jpg);
        // Elgato draws a title over any face, including a key with no icon.
        let art = match title::Title::read(manifest, key, state) {
            Some(t) if t.draw(&self.scratch, &jpg).is_ok() => format!("{art} + title"),
            Some(_) => format!("{art}; title not drawn"),
            None => art.to_string(),
        };
        let mut row = Row {
            slot: n,
            position,
            status: MAPPED,
            id: &id,
        };
        let out = &mut self.report.text;
        match &mapped {
            Some(m) => {
                self.report.mapped += 1;
                report::write_row(out, &row, m.launches.as_deref(), art);
            }
            None => {
                self.report.inactive += 1;
                manifest.keep_source(key, &slot_file(dest, n, "source.json"));
                row.status = UNSUPPORTED;
                let why = known(&id).unmapped;
                report::write_row(out, &row, None, format_args!("{art} ({why})"));
            }
        }
        Ok(())
    }

    fn art(
        &self,
        action: &Action,
        state: usize,
        id: &str,
        mapped: Option<&Mapping>,
        jpg: &Path,
    ) -> Art {
        let Action { dir, manifest, key } = action;
        let custom = manifest
            .field(&format!("{key}.States.{state}.Image"), "string")
            .filter(|s| !s.is_empty());
        let image = if let Some(path) = &custom {
            asset(dir, Path::new(path))
        } else {
            mapped
                .and_then(|m| m.icon.as_deref())
                .and_then(|icon| asset(&self.plugins, Path::new(icon)))
        };
        if image.is_some_and(|p| open_streamdeck::artwork::panel_jpeg(&p, jpg).is_ok()) {
            Art::Static
        } else if custom.is_some() {
            Art::CustomFailed
        } else if let Some(d) = mapped.and_then(|m| glyph(id, &m.definition)) {
            generated(&self.scratch, jpg, d)
        } else {
            Art::Blank
        }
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

// The Elgato profile id an import records, from the canonical source path.
fn source_id(source: &Path) -> Option<String> {
    source
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| uuid(s))
        .map(str::to_ascii_lowercase)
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

// Every page and folder directory by id, each checked to be inside the source.
fn read_pages(source: &Path, scratch: &Path) -> io::Result<Pages> {
    let mut pages = Pages::new();
    for entry in fs::read_dir(source.join("Profiles"))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Some(id) = entry.file_name().to_str().map(directory_id) else {
            continue;
        };
        let dir = entry.path();
        if !dir.canonicalize()?.starts_with(source) {
            return Err(io::Error::other("page outside source profile"));
        }
        let manifest = snapshot(&dir, scratch, &format!("page-{}.json", pages.len()))?;
        if pages.insert(id, Page { dir, manifest }).is_some() {
            return Err(io::Error::other("ambiguous page directory"));
        }
    }
    Ok(pages)
}

// Listed pages become the root and page-NN layouts; every other page except the
// Default one is a folder, named once here so names stay stable.
fn plan(manifest: &Manifest, pages: &Pages) -> io::Result<Navigation> {
    let current = manifest.required("Pages.Current", "string")?;
    let ids = (0..manifest.count("Pages.Pages")?)
        .map(|i| {
            manifest
                .required(&format!("Pages.Pages.{i}"), "string")
                .map(|s| s.to_ascii_lowercase())
        })
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() {
        return Err(io::Error::other("profile has no listed pages"));
    }
    let active = ids
        .iter()
        .position(|id| id.eq_ignore_ascii_case(&current))
        .unwrap_or(0);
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
    let folders = pages
        .keys()
        .filter(|id| !ids.contains(id) && **id != default)
        .enumerate()
        .map(|(i, id)| (id.clone(), format!("folder-{:02}", i + 1)))
        .collect();
    let pins = (!ids.contains(&default) && pages.contains_key(&default)).then_some(default);
    Ok(Navigation {
        device: manifest.field("Device.UUID", "string"),
        listed: queue.len(),
        folders,
        queue,
        index: 0,
        pins,
    })
}

fn convert(source: &Path, dest: &Path) -> io::Result<String> {
    let scratch = dest.join(".import-scratch");
    fs::DirBuilder::new().mode(0o700).create(&scratch)?;
    let manifest = snapshot(source, &scratch, "profile.json")?
        .ok_or_else(|| io::Error::other("missing profile manifest"))?;
    let pages = read_pages(source, &scratch)?;
    if manifest.required("Device.Model", "string")? != "20GBA9901" {
        return Err(io::Error::other("only MK.2 model 20GBA9901 is supported"));
    }
    let nav = plan(&manifest, &pages)?;
    if let Some(id) = source_id(source) {
        fs::write(dest.join(SOURCE_ID), format!("{id}\n"))?;
    }
    let importer = Importer {
        plugins: source
            .parent()
            .and_then(Path::parent)
            .unwrap_or(source)
            .join("Plugins"),
        scratch: scratch.clone(),
        nav,
        report: Report {
            text: "Root is the active listed page (first listed page when none is active). Navigation uses the source page order.\nStatic art only. Page keys switch layouts; sleep blanks the deck until the next press. Audio changes once per press, not on hold.\n".into(),
            mapped: 0,
            inactive: 0,
        },
    };
    let text = importer.run(&pages, dest)?;
    fs::remove_dir_all(&scratch)?;
    fs::write(dest.join(REPORT), &text)?;
    Ok(text)
}

fn import(source: &Path, dest: &Path) -> io::Result<String> {
    let source = source.canonicalize()?;
    // On a new machine the library does not exist yet. Resolve the nearest existing
    // ancestor so the checks below also cover the directories about to be created.
    let wanted = parent_dir(dest);
    let mut existing = wanted;
    let mut missing = Vec::new();
    while !existing.exists() {
        missing.push(
            existing.file_name().ok_or_else(|| {
                io::Error::other(format!("no such directory: {}", wanted.display()))
            })?,
        );
        existing = parent_dir(existing);
    }
    let mut parent = existing.canonicalize()?;
    parent.extend(missing.iter().rev());
    if parent.starts_with(&source) || in_elgato_profile(&parent) {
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

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [mode, profile, source @ ..] if mode == "sync" && source.len() <= 1 => {
            sync::sync(Path::new(profile), source.first().map(Path::new))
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
    use open_streamdeck::testing::TempDir;

    fn scratch(name: &str) -> TempDir {
        TempDir::new(&format!("import-{name}"))
    }

    #[test]
    fn field_strips_only_the_plutil_terminator() {
        let dir = scratch("field");
        let json = dir.join("m.json");
        fs::write(
            &json,
            r#"{"plain":"x","newline":"x\n","empty":"","n":5,"k":{"Settings":{"n":7}}}"#,
        )
        .unwrap();
        let m = Manifest::at(json);
        assert_eq!(m.field("plain", "string").as_deref(), Some("x"));
        assert_eq!(m.field("newline", "string").as_deref(), Some("x\n"));
        assert_eq!(m.field("empty", "string").as_deref(), Some(""));
        assert_eq!(m.field("n", "integer").as_deref(), Some("5"));
        assert_eq!(m.field("n", "string"), None);
        assert_eq!(m.setting("k", "n", "integer").as_deref(), Some("7"));
    }

    #[test]
    fn failed_glyph_degrades_to_a_blank_key() {
        let dir = scratch("glyph");
        let jpg = dir.join("01.jpg");
        let d = "M19 36h34";
        assert_eq!(
            generated(&dir.join("missing"), &jpg, d),
            Art::GeneratedFailed
        );
        assert_eq!(
            Art::GeneratedFailed.to_string(),
            "generated icon not converted"
        );
        assert!(!jpg.exists());
        assert_eq!(generated(&dir, &jpg, d), Art::Generated);
        assert!(jpg.is_file());
    }

    #[test]
    fn glyphs_come_from_the_id_or_the_parsed_audio_binding() {
        let volume = |op| format!("deck:audio\noutput\nUSB:S\nS\n{op}\n");
        assert_eq!(glyph("x", &volume("adjust\n-4")), Some("M19 36h34"));
        assert_eq!(glyph("x", &volume("adjust\n4")), Some("M19 36h34M36 19v34"));
        assert_eq!(glyph("x", &volume("mute")).map(|d| &d[..3]), Some("M23"));
        assert_eq!(glyph("x", "deck:page\n.\n"), None);
        assert_eq!(glyph("x", "not an action\n"), None);
        assert_eq!(
            glyph("com.elgato.streamdeck.page.next", "deck:page\n.\n"),
            known("com.elgato.streamdeck.page.next").glyph
        );
        assert!(known("com.example.plugin").glyph.is_none());
    }

    #[test]
    fn music_play_pause_is_the_controller_toggle() {
        let mut nav = Navigation {
            device: None,
            listed: 0,
            folders: BTreeMap::new(),
            queue: Vec::new(),
            index: 0,
            pins: None,
        };
        let page = Manifest::at(PathBuf::from("/nonexistent"));
        let m = mapping(&page, "key", "com.elgato.applemusic.play", &mut nav).unwrap();
        assert_eq!(
            arguments(&m.definition).unwrap(),
            open_streamdeck::layout::MUSIC_TOGGLE
        );
    }
}
