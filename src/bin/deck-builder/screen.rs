use super::{
    graphics, keycap,
    model::Key,
    preview::Preview,
    terminal::{self, Event, Terminal},
    theme::*,
};
use open_streamdeck::layout::SIDE;
use std::{
    fmt::Write as _,
    io,
    path::{Path, PathBuf},
};

const EDIT: &[(char, &str)] = &[
    ('a', "a Command"),
    ('o', "o App"),
    ('i', "i Icon"),
    ('d', "d Remove"),
];
const DECK: &[(char, &str)] = &[
    ('p', "p Profiles"),
    ('v', "v Zoom"),
    ('q', "q Quit"),
    ('s', "s Start deck"),
];
const PICK: &[(char, &str)] = &[('n', "n New profile"), ('q', "q Back")];
fn frame() -> String {
    let mut f = String::new();
    graphics::clear(&mut f);
    write!(f, "{CANVAS}{FG}\x1b[2J").unwrap();
    f
}
fn short(s: &str, w: usize) -> String {
    if text_width(s) > w && w > 1 {
        format!("{}…", clipped(s, w - 1))
    } else {
        clipped(s, w)
    }
}

pub enum Pick {
    Open(usize),
    New,
    Back,
}
struct List {
    h: usize,
    w: usize,
    per: usize,
    start: usize,
}
impl List {
    fn new(cursor: usize) -> Self {
        let (h, w) = terminal::size();
        let per = h.saturating_sub(13).max(2) / 2;
        Self {
            h,
            w,
            per,
            start: cursor / per * per,
        }
    }
    fn index(&self, x: usize, y: usize) -> Option<usize> {
        (x >= 3 && x < self.w.saturating_sub(3) && (7..7 + 2 * self.per).contains(&y))
            .then(|| self.start + (y - 7) / 2)
    }
}
pub fn picker_frame(root: &Path, paths: &[PathBuf], cursor: usize, status: &str) -> io::Result<()> {
    let l = List::new(cursor);
    let mut f = frame();
    header(&mut f, l.w, "Library");
    field(
        &mut f,
        3,
        3,
        l.w.saturating_sub(5),
        "Profile library",
        CANVAS,
        TITLE,
    );
    field(
        &mut f,
        4,
        3,
        l.w.saturating_sub(5),
        "Choose a layout for your deck.",
        CANVAS,
        MUTED,
    );
    if paths.is_empty() {
        field(
            &mut f,
            8,
            3,
            l.w.saturating_sub(5),
            "No profiles yet. Create your first layout below.",
            PANEL,
            FG,
        )
    }
    for (i, path) in paths.iter().enumerate().skip(l.start).take(l.per) {
        let y = 7 + 2 * (i - l.start);
        let sel = i == cursor;
        let bg = if sel { FOCUS } else { CANVAS };
        let width = l.w.saturating_sub(5);
        let rel = path.strip_prefix(root).unwrap_or(path);
        let page = rel.components().count() > 1;
        let name = if page {
            format!(
                "    ↳ {}",
                rel.file_name().unwrap_or_default().to_string_lossy()
            )
        } else {
            rel.display().to_string()
        };
        field(&mut f, y, 3, width, "", bg, FG);
        field(&mut f, y + 1, 3, width, "", bg, FG);
        field(&mut f, y, 3, 1, if sel { "▌" } else { " " }, bg, LILAC);
        field(&mut f, y + 1, 3, 1, if sel { "▌" } else { " " }, bg, LILAC);
        field(
            &mut f,
            y,
            6,
            width.saturating_sub(13),
            &short(&name, width.saturating_sub(13)),
            bg,
            if sel { TITLE } else { FG },
        );
        field(
            &mut f,
            y + 1,
            6,
            width.saturating_sub(13),
            if page {
                "      Page layout"
            } else {
                "Main layout"
            },
            bg,
            MUTED,
        );
        if l.w > 44 && sel {
            field(&mut f, y, l.w - 10, 7, "Open  ↵", bg, LILAC)
        }
    }
    button_row(&mut f, l.h.saturating_sub(4).max(1), l.w, PICK);
    field(
        &mut f,
        l.h.saturating_sub(2).max(1),
        3,
        l.w.saturating_sub(5),
        if status.is_empty() {
            "↑ ↓  Navigate     ↵  Open layout"
        } else {
            status
        },
        CANVAS,
        MUTED,
    );
    terminal::output(&f)
}
pub fn pick(
    t: &mut Terminal,
    root: &Path,
    paths: &[PathBuf],
    cursor: &mut usize,
    status: &str,
) -> io::Result<Pick> {
    loop {
        picker_frame(root, paths, *cursor, status)?;
        let l = List::new(*cursor);
        match t.event()? {
            Event::Click(x, y) if y == l.h.saturating_sub(4).max(1) => {
                match button_at(PICK, l.w, x) {
                    Some('n') => return Ok(Pick::New),
                    Some('q') => return Ok(Pick::Back),
                    _ => (),
                }
            }
            Event::Click(x, y) => {
                if let Some(i) = l.index(x, y).filter(|i| *i < paths.len()) {
                    *cursor = i;
                    return Ok(Pick::Open(i));
                }
            }
            Event::Char('n') => return Ok(Pick::New),
            Event::Down | Event::Char('j') if *cursor + 1 < paths.len() => *cursor += 1,
            Event::Up | Event::Char('k') if *cursor > 0 => *cursor -= 1,
            Event::Enter if !paths.is_empty() => return Ok(Pick::Open(*cursor)),
            Event::Esc | Event::Interrupt | Event::Char('q') => return Ok(Pick::Back),
            _ => (),
        }
    }
}

#[derive(Default)]
pub struct Grid {
    pub selected: usize,
    zoom: bool,
    painted: bool,
}
struct Geometry {
    w: usize,
    bottom: usize,
    bed_width: usize,
    aside: Option<usize>,
    slot: usize,
    cols: usize,
    rows: usize,
    side: usize,
    x: usize,
    y: usize,
    pitch_y: usize,
    dock: usize,
}
impl Geometry {
    fn new(zoom: bool) -> Self {
        let (h, w) = terminal::size();
        Self::fit(h, w, zoom)
    }
    fn fit(h: usize, w: usize, zoom: bool) -> Self {
        let (rows, cols) = if zoom { (1, 1) } else { (3, 5) };
        let top = 5;
        let bottom = h.saturating_sub(6).min(if zoom { 50 } else { 41 });
        let room = w.saturating_sub(4);
        let aside_width = (w / 4).clamp(25, 36);
        let aside = w >= 88 && h >= 22;
        let bed_width = room.saturating_sub(if aside { aside_width + 2 } else { 0 });
        let inner = bed_width.saturating_sub(4);
        let slot = inner / cols;
        let gap = usize::from(h >= 30);
        let row_height = (bottom.saturating_sub(top + 2 + gap * (rows - 1))) / rows;
        let side = (row_height.saturating_sub(1) * 2)
            .min(slot.saturating_sub(1))
            .min(SIDE)
            & !1;
        let pitch_y = side / 2 + 1 + gap;
        let x = 5 + inner.saturating_sub(slot * cols) / 2;
        let y =
            top + 2 + bottom.saturating_sub(top + 2 + rows * (side / 2 + 1) + (rows - 1) * gap) / 2;
        Self {
            w,
            bottom,
            bed_width,
            aside: aside.then_some(3 + bed_width + 2),
            slot,
            cols,
            rows,
            side,
            x,
            y,
            pitch_y,
            dock: h.saturating_sub(2).max(1),
        }
    }
    fn fits(&self) -> bool {
        self.side >= 4 && self.slot >= 5
    }
    fn origin(&self, i: usize) -> (usize, usize) {
        (
            self.x + i % self.cols * self.slot,
            self.y + i / self.cols * self.pitch_y,
        )
    }
    fn hit(&self, x: usize, y: usize) -> Option<usize> {
        if !self.fits() || x < self.x || y < self.y {
            return None;
        }
        let col = (x - self.x) / self.slot;
        let row = (y - self.y) / self.pitch_y;
        let dy = (y - self.y) % self.pitch_y;
        (col < self.cols
            && row < self.rows
            && dy <= self.side / 2
            && (x - self.x) % self.slot < self.slot - 1)
            .then_some(row * self.cols + col)
    }
    fn one_bar(&self) -> bool {
        self.w >= 90
    }
}
fn state(key: &Key) -> (&'static str, &'static str) {
    if key.invalid() {
        (ROSE, "Needs repair")
    } else if key.needs_replacement() {
        (AMBER, "Needs mapping")
    } else if !key.args.is_empty() {
        (MINT, "Assigned")
    } else {
        (MUTED, "Not assigned")
    }
}
fn draw_image(f: &mut String, img: &Preview, slot: usize, x: usize, y: usize, side: usize) {
    if graphics::enabled() {
        at(f, y, x);
        graphics::place(f, img, slot, side, side / 2)
    } else {
        for dy in (0..side).step_by(2) {
            at(f, y + dy / 2, x);
            for dx in 0..side {
                let [r, g, b] = img.sample(dx, dy, side);
                let [r2, g2, b2] = img.sample(dx, dy + 1, side);
                write!(f, "\x1b[38;2;{r};{g};{b};48;2;{r2};{g2};{b2}m▀").unwrap()
            }
        }
    }
}
impl Grid {
    pub fn invalidate(&mut self) {
        self.painted = false
    }
    fn label(&self, f: &mut String, g: &Geometry, key: &Key, i: usize) {
        let (x, y) = g.origin(if self.zoom { 0 } else { i });
        let width = g.slot - 1;
        let name = key.caption();
        let title = if key.args.is_empty()
            && key.icon.is_none()
            && !key.invalid()
            && !key.needs_replacement()
        {
            format!("{n:02}", n = i + 1)
        } else if text_width(&name) > width {
            short(
                match name.as_str() {
                    "Previous track" => "Previous",
                    "Next track" => "Next",
                    "Output audio" => "Output",
                    "Input audio" => "Input",
                    "Play / pause" => "Play/pause",
                    _ => &name,
                },
                width,
            )
        } else {
            name
        };
        let selected = self.selected == i;
        let indent = width.saturating_sub(text_width(&title)) / 2;
        field(
            f,
            y + g.side / 2,
            x,
            width,
            &format!("{:indent$}{title}", ""),
            if selected { ACCENT_BG } else { BED },
            if selected {
                INK
            } else if key.args.is_empty() {
                MUTED
            } else {
                FG
            },
        );
    }
    fn cap(&self, f: &mut String, g: &Geometry, key: &Key, i: usize) {
        let (x, y) = g.origin(if self.zoom { 0 } else { i });
        let x = x + (g.slot - 1 - g.side) / 2;
        if self.zoom {
            if let Some(icon) = &key.icon {
                draw_image(f, icon, i, x, y, g.side)
            } else {
                for r in 0..g.side / 2 {
                    field(f, y + r, x, g.side, "", TILE, MUTED)
                }
                field(
                    f,
                    y + g.side / 4,
                    x,
                    g.side,
                    &format!("{:^width$}", "No artwork", width = g.side),
                    TILE,
                    MUTED,
                )
            }
        } else {
            let cap = keycap::render(key);
            draw_image(f, &cap, i, x, y, g.side)
        }
        self.label(f, g, key, i)
    }
    fn stats(&self, f: &mut String, g: &Geometry, keys: &[Key]) {
        let n = keys
            .iter()
            .filter(|k| !k.invalid() && !k.args.is_empty())
            .count();
        let count = format!("{n:02} / 15 assigned");
        field(f, 5, 3, g.bed_width, "", BED, MUTED);
        field(
            f,
            5,
            5,
            g.bed_width.saturating_sub(5),
            if self.zoom {
                "ARTWORK  /  ZOOM"
            } else {
                "MK.2    ·    KEYBED"
            },
            BED,
            MUTED,
        );
        if g.bed_width >= 35 {
            field(f, 5, g.bed_width.saturating_sub(16), 17, &count, BED, MUTED)
        }
    }
    fn inspector(&self, f: &mut String, g: &Geometry, key: &Key) {
        let Some(x) = g.aside else { return };
        let w = g.w.saturating_sub(x + 2);
        let n = self.selected + 1;
        let (color, state) = state(key);
        let title = short(&key.caption(), w);
        field(
            f,
            6,
            x,
            w,
            &format!(
                "KEY  {n:02}     /     R{} C{}",
                self.selected / 5 + 1,
                self.selected % 5 + 1
            ),
            CANVAS,
            MUTED,
        );
        field(f, 8, x, w, &title, CANVAS, TITLE);
        field(f, 9, x, w, &format!("● {state}"), CANVAS, color);
        let (section, body) = if key.invalid() {
            ("DIAGNOSTIC", key.summary())
        } else if key.needs_replacement() {
            (
                "IMPORTED ACTION",
                "This key stays inactive until you assign a command.".into(),
            )
        } else if !key.args.is_empty() {
            ("BINDING", key.args.join("  "))
        } else {
            (
                "BINDING",
                "Choose an app or add a command to use this key.".into(),
            )
        };
        if g.bottom >= 18 {
            field(f, 12, x, w, section, CANVAS, MUTED);
            let lines = wrapped(&body, w, g.bottom.saturating_sub(16));
            for r in 13..g.bottom - 3 {
                field(
                    f,
                    r,
                    x,
                    w,
                    lines.get(r - 13).map_or("", String::as_str),
                    CANVAS,
                    FG,
                )
            }
        }
        if g.bottom >= 16 {
            field(
                f,
                g.bottom - 2,
                x,
                w,
                &format!(
                    " a  {}  ↵",
                    if key.args.is_empty() {
                        "Assign command"
                    } else {
                        "Edit command"
                    }
                ),
                FOCUS,
                LILAC,
            )
        }
    }
    fn detail_line(&self, f: &mut String, g: &Geometry, key: &Key, status: &str) {
        let r = g
            .dock
            .saturating_sub(if g.one_bar() { 2 } else { 3 })
            .max(1);
        let note = if status.is_empty() {
            if g.aside.is_some() {
                "↑ ↓ ← →  Select key     ↵  Edit command".into()
            } else {
                format!("Key {:02}: {}", self.selected + 1, key.summary())
            }
        } else {
            status.to_owned()
        };
        field(
            f,
            r,
            3,
            g.w.saturating_sub(5),
            &note,
            CANVAS,
            if status.starts_with("Start blocked") {
                AMBER
            } else {
                MUTED
            },
        );
    }
    fn footer(&self, f: &mut String, g: &Geometry, keys: &[Key], status: &str) {
        at(f, g.bottom + 1, 1);
        write!(f, "{CANVAS}\x1b[J").unwrap();
        self.detail_line(f, g, &keys[self.selected], status);
        if g.one_bar() {
            button_row(f, g.dock, g.w, &dock_items())
        } else {
            button_row(f, g.dock.saturating_sub(1).max(1), g.w, EDIT);
            button_row(f, g.dock, g.w, DECK)
        }
    }
    pub fn draw(&self, keys: &[Key], dir: &Path, status: &str) -> io::Result<()> {
        let g = Geometry::new(self.zoom);
        let mut f = frame();
        header(&mut f, g.w, "Workspace");
        field(
            &mut f,
            3,
            3,
            g.w.saturating_sub(5),
            &dir.display().to_string(),
            CANVAS,
            TITLE,
        );
        if g.fits() {
            for y in 5..=g.bottom {
                field(&mut f, y, 3, g.bed_width, "", BED, FG)
            }
            self.stats(&mut f, &g, keys);
            for ix in 0..g.cols * g.rows {
                let i = if self.zoom { self.selected } else { ix };
                self.cap(&mut f, &g, &keys[i], i)
            }
            self.inspector(&mut f, &g, &keys[self.selected])
        } else {
            field(
                &mut f,
                5,
                3,
                g.w.saturating_sub(5),
                "Enlarge terminal for the deck grid.",
                CANVAS,
                MUTED,
            )
        }
        self.footer(&mut f, &g, keys, status);
        terminal::output(&f)
    }
    pub fn browse(
        &mut self,
        t: &mut Terminal,
        keys: &[Key],
        dir: &Path,
        status: &str,
    ) -> io::Result<char> {
        let mut g = Geometry::new(self.zoom);
        if !self.painted || !g.fits() {
            self.draw(keys, dir, status)?;
            self.painted = true
        } else {
            let mut f = String::new();
            self.inspector(&mut f, &g, &keys[self.selected]);
            self.footer(&mut f, &g, keys, status);
            terminal::output(&f)?
        }
        loop {
            let old = self.selected;
            let mut event = t.event()?;
            if let Event::Click(x, y) = event {
                if let Some(i) = g.hit(x, y) {
                    if !self.zoom {
                        self.selected = i
                    }
                } else {
                    let both = dock_items();
                    let items = if y == g.dock && g.one_bar() {
                        &both[..]
                    } else if y == g.dock {
                        DECK
                    } else if y + 1 == g.dock && !g.one_bar() {
                        EDIT
                    } else {
                        &[]
                    };
                    if let Some(c) = button_at(items, g.w, x) {
                        event = Event::Char(c)
                    } else if g.fits()
                        && g.bottom >= 16
                        && y == g.bottom - 2
                        && g.aside.is_some_and(|a| x >= a && x < g.w - 2)
                    {
                        event = Event::Char('a')
                    }
                }
            }
            match event {
                Event::Char('h') | Event::Left if !self.selected.is_multiple_of(5) => {
                    self.selected -= 1
                }
                Event::Char('l') | Event::Right if self.selected % 5 < 4 => self.selected += 1,
                Event::Char('k') | Event::Up if self.selected >= 5 => self.selected -= 5,
                Event::Char('j') | Event::Down if self.selected < 10 => self.selected += 5,
                Event::Resize | Event::Char('r' | 'v') => {
                    if event == Event::Char('v') {
                        self.zoom = !self.zoom
                    }
                    self.draw(keys, dir, status)?;
                    g = Geometry::new(self.zoom)
                }
                Event::Char(c @ ('a' | 'o' | 'i' | 'd' | 'p' | 's' | 'q')) => return Ok(c),
                Event::Enter => return Ok('a'),
                Event::Interrupt => return Ok('q'),
                _ => (),
            }
            if old != self.selected {
                if self.zoom {
                    self.draw(keys, dir, status)?
                } else if g.fits() {
                    let mut f = String::new();
                    self.label(&mut f, &g, &keys[old], old);
                    self.label(&mut f, &g, &keys[self.selected], self.selected);
                    self.inspector(&mut f, &g, &keys[self.selected]);
                    self.detail_line(&mut f, &g, &keys[self.selected], "");
                    terminal::output(&f)?
                }
            }
        }
    }
}
fn dock_items() -> [(char, &'static str); 8] {
    [
        EDIT[0], EDIT[1], EDIT[2], EDIT[3], DECK[0], DECK[1], DECK[2], DECK[3],
    ]
}
fn wrapped(text: &str, w: usize, limit: usize) -> Vec<String> {
    let mut lines = vec![];
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && text_width(&line) + 1 + text_width(word) > w {
            lines.push(std::mem::take(&mut line));
            if lines.len() >= limit {
                return lines;
            }
        }
        if !line.is_empty() {
            line.push(' ')
        }
        for c in word.chars() {
            if !line.is_empty() && text_width(&line) + width(c) > w {
                lines.push(std::mem::take(&mut line));
                if lines.len() >= limit {
                    return lines;
                }
            }
            line.push(c)
        }
    }
    if lines.len() < limit && !line.is_empty() {
        lines.push(line)
    }
    lines
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    #[test]
    fn captions_and_faces_use_the_same_hit_targets() {
        for (h, w) in [(24, 80), (34, 96), (40, 120)] {
            for zoom in [false, true] {
                let g = Geometry::fit(h, w, zoom);
                assert!(g.fits());
                assert_eq!(g.aside.is_some(), w >= 88);
                for i in 0..g.cols * g.rows {
                    let (x, y) = g.origin(i);
                    assert_eq!(g.hit(x, y), Some(i));
                    assert_eq!(g.hit(x + g.slot - 2, y + g.side / 2), Some(i));
                    assert_eq!(g.hit(x + g.slot - 1, y), None);
                    assert!(y + g.side / 2 <= g.bottom);
                }
            }
        }
    }

    #[test]
    fn wrapping_and_ellipsis_respect_wide_characters() {
        assert_eq!(short("日本語アプリ", 7), "日本語…");
        assert_eq!(short("🎵🎵🎵", 4), "🎵…");
        assert_eq!(
            wrapped("open 日本語の長いアプリ", 6, 9),
            ["open", "日本語", "の長い", "アプリ"]
        );
        assert_eq!(
            wrapped("e\u{301}e\u{301}e\u{301}", 2, 9),
            ["e\u{301}e\u{301}", "e\u{301}"]
        );
        for line in wrapped("🎵a🎵🎵 x", 3, 9) {
            assert!(text_width(&line) <= 3, "{line}");
        }
    }
}
