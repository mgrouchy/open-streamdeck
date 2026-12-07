use super::{
    describe,
    geometry::Geometry,
    graphics, help, inspector, keycap,
    model::Key,
    preview::Preview,
    shortcut,
    terminal::{self, Event, Terminal},
    theme::*,
};
use open_streamdeck::layout::{COLS, KEYS};
use std::{
    fmt::Write as _,
    io,
    time::{Duration, Instant},
};

pub const PASTE: char = '\x16';
const EDIT: &[(char, &str)] = &[
    ('a', "a Command"),
    ('o', "o App"),
    ('r', "r Shortcut"),
    ('i', "i Icon"),
    ('d', "d Remove"),
    ('u', "u Undo"),
    ('c', "c Copy"),
    (PASTE, "^V Paste"),
];
const DECK: &[(char, &str)] = &[
    ('p', "p Profiles"),
    ('v', "v Zoom"),
    ('?', "? Help"),
    ('q', "q Quit"),
    ('s', "s Start deck"),
];
const HINTS: &[(&str, &str)] = &[
    ("↑ ↓ ← →", "Select"),
    ("↵", "Edit"),
    ("Drag or m", "Move"),
    ("u", "Undo"),
    ("?", "Help"),
];
// Two presses on the same key this close together, measured when each arrives.
const DOUBLE_CLICK: Duration = Duration::from_millis(450);
// Keycaps are rendered at this multiple of the 72 pixel panel; terminals scale them down.
const DETAIL: usize = 3;

pub fn frame() -> String {
    let mut f = String::new();
    graphics::clear(&mut f);
    write!(f, "{CANVAS}{FG}\x1b[2J").unwrap();
    f
}
pub fn short(s: &str, w: usize) -> String {
    if text_width(s) > w && w > 1 {
        format!("{}…", clipped(s, w - 1))
    } else {
        clipped(s, w)
    }
}

pub enum Command {
    Key(char),
    Move(usize, usize),
}

// A key being moved. A mouse carry starts at every press and becomes visible
// once the pointer leaves the key; a keyboard carry follows the selection.
#[derive(Clone, Copy, PartialEq)]
struct Carry {
    from: usize,
    over: Option<usize>,
    mouse: bool,
}
impl Carry {
    fn active(&self) -> bool {
        !self.mouse || self.over.is_some_and(|o| o != self.from)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Plain,
    Selected,
    Source,
    Target,
}

#[derive(Default)]
pub struct Grid {
    pub selected: usize,
    zoom: bool,
    painted: bool,
    carry: Option<Carry>,
    last_click: Option<(usize, Instant)>,
}
pub fn draw_image(f: &mut String, img: &Preview, n: usize, x: usize, y: usize, side: usize) {
    if graphics::enabled() {
        at(f, y, x);
        graphics::place(f, img, n, side, side / 2)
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
// The caption under a key, shortened to fit before it is truncated.
fn label_text(key: &Key, i: usize, width: usize) -> String {
    if key.args.is_empty() && key.icon.is_none() && !key.invalid() && !key.needs_replacement() {
        return format!("{:02}", i + 1);
    }
    let name = key.caption();
    if text_width(&name) <= width {
        return name;
    }
    let shorter = match name.as_str() {
        "Previous track" => "Previous",
        "Next track" => "Next",
        "Output audio" => "Output",
        "Input audio" => "Input",
        "Play / pause" => "Play",
        "Deck sleep" => "Sleep",
        "Mute input" => "Mute in",
        "Mute output" => "Mute out",
        "Switch profile" => "Profile",
        _ => match key.args.as_slice() {
            [cmd, plugin, ..] if cmd == "deck:plugin" || cmd == "deck:live" => plugin,
            args => shortcut::name(args).unwrap_or(&name),
        },
    };
    short(shorter, width)
}
impl Grid {
    pub fn invalidate(&mut self) {
        self.painted = false
    }
    fn style(&self, i: usize) -> Style {
        match self.carry {
            Some(c) if c.active() && c.from == i => Style::Source,
            Some(c) if c.active() && c.over == Some(i) => Style::Target,
            Some(c) if c.active() => Style::Plain,
            _ if self.selected == i => Style::Selected,
            _ => Style::Plain,
        }
    }
    fn label(&self, f: &mut String, g: &Geometry, key: &Key, i: usize) {
        let (x, y) = g.origin(if self.zoom { 0 } else { i });
        let width = g.slot - 1;
        let title = label_text(key, i, width);
        let (bg, fg) = match self.style(i) {
            Style::Source => (FOCUS, AMBER),
            Style::Selected | Style::Target => (ACCENT_BG, INK),
            Style::Plain if key.args.is_empty() => (BED, MUTED),
            Style::Plain => (BED, FG),
        };
        let indent = width.saturating_sub(text_width(&title)) / 2;
        let text = format!("{:indent$}{title}", "");
        field(f, y + g.side / 2, x, width, &text, bg, fg);
    }
    fn cap(&self, f: &mut String, g: &Geometry, key: &Key, i: usize) {
        let (x, y) = g.origin(if self.zoom { 0 } else { i });
        let x = x + (g.slot - 1 - g.side) / 2;
        if self.zoom {
            if let Some(icon) = &key.icon {
                draw_image(f, icon, graphics::ZOOM, x, y, g.side)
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
            let cap = keycap::render(key, graphics::scale(DETAIL));
            draw_image(f, &cap, i, x, y, g.side)
        }
        self.label(f, g, key, i)
    }
    fn stats(&self, f: &mut String, g: &Geometry, keys: &[Key]) {
        let n = keys
            .iter()
            .filter(|k| !k.invalid() && !k.args.is_empty())
            .count();
        let count = format!("{n:02} / {KEYS} assigned");
        field(f, g.top, 3, g.bed_width, "", BED, MUTED);
        field(
            f,
            g.top,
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
            field(
                f,
                g.top,
                g.bed_width.saturating_sub(16),
                17,
                &count,
                BED,
                MUTED,
            )
        }
    }
    fn inspector(&self, f: &mut String, g: &Geometry, keys: &[Key]) {
        if let Some(x) = g.aside {
            let w = g.w.saturating_sub(x + 2);
            let i = self.selected;
            inspector::draw(f, x, w, g.top, g.bottom, &keys[i], i)
        }
    }
    // What a drop would do, while a key is being carried.
    fn carry_note(&self, keys: &[Key], c: Carry) -> String {
        let name = |i: usize| label_text(&keys[i], i, 24);
        let moving = format!("Moving key {:02} ({})", c.from + 1, name(c.from));
        let (drop, cancel) = if c.mouse {
            ("release", "")
        } else {
            ("↵", "  ·  Esc cancels")
        };
        let what = match c.over.filter(|&o| o != c.from) {
            None if c.mouse => "drag onto another key; occupied keys swap".into(),
            None => "arrows choose a key".into(),
            Some(o) if keys[o].args.is_empty() && keys[o].icon.is_none() => {
                format!("{drop} to move it to key {:02}", o + 1)
            }
            Some(o) => format!("{drop} to swap with key {:02} ({})", o + 1, name(o)),
        };
        format!("{moving}  ·  {what}{cancel}")
    }
    fn detail_line(&self, f: &mut String, g: &Geometry, keys: &[Key], status: &str) {
        let r = g
            .dock
            .saturating_sub(if one_bar(g.w) { 2 } else { 3 })
            .max(1);
        let (note, color) = if let Some(c) = self.carry.filter(Carry::active) {
            (self.carry_note(keys, c), LILAC)
        } else if !status.is_empty() {
            let color = if status.starts_with("Start blocked") {
                AMBER
            } else if status.starts_with("Cannot") {
                ROSE
            } else {
                MUTED
            };
            (status.to_owned(), color)
        } else if g.aside.is_some() {
            (hints(HINTS), MUTED)
        } else {
            let i = self.selected;
            let plain = describe::explain(&keys[i], i + 1).1;
            let first = plain.first().map_or("", String::as_str);
            (format!("Key {:02} · {first}", i + 1), MUTED)
        };
        field(f, r, 3, g.w.saturating_sub(5), &note, CANVAS, color);
    }
    fn footer(&self, f: &mut String, g: &Geometry, keys: &[Key], status: &str) {
        at(f, g.bottom + 1, 1);
        write!(f, "{CANVAS}\x1b[J").unwrap();
        self.detail_line(f, g, keys, status);
        if one_bar(g.w) {
            button_row(f, g.dock, g.w, &dock_items())
        } else {
            button_row(f, g.dock.saturating_sub(1).max(1), g.w, EDIT);
            button_row(f, g.dock, g.w, DECK)
        }
    }
    pub fn draw(&self, keys: &[Key], title: &str, status: &str) -> io::Result<()> {
        let g = Geometry::new(self.zoom);
        let mut f = frame();
        header(&mut f, g.w, "Workspace");
        field(
            &mut f,
            g.title,
            3,
            g.w.saturating_sub(5),
            title,
            CANVAS,
            TITLE,
        );
        if g.fits() {
            for y in g.top..=g.bottom {
                field(&mut f, y, 3, g.bed_width, "", BED, FG)
            }
            self.stats(&mut f, &g, keys);
            for ix in 0..g.cols * g.rows {
                let i = if self.zoom { self.selected } else { ix };
                self.cap(&mut f, &g, &keys[i], i)
            }
            self.inspector(&mut f, &g, keys)
        } else {
            let text = if !self.zoom && Geometry::new(true).fits() {
                let (rows, cols) = Geometry::minimum();
                format!(
                    "All {KEYS} keys need {rows} rows and {cols} columns. Press v to zoom one key."
                )
            } else {
                "Enlarge the terminal to see the deck.".into()
            };
            field(
                &mut f,
                g.top,
                3,
                g.w.saturating_sub(5),
                &text,
                CANVAS,
                MUTED,
            )
        }
        self.footer(&mut f, &g, keys, status);
        terminal::output(&f)
    }
    fn toolbar(&self, g: &Geometry, x: usize, y: usize) -> Option<char> {
        let both = dock_items();
        let items = if y == g.dock && one_bar(g.w) {
            &both[..]
        } else if y == g.dock {
            DECK
        } else if y + 1 == g.dock && !one_bar(g.w) {
            EDIT
        } else {
            &[]
        };
        button_at(items, g.w, x).or_else(|| {
            (g.fits()
                && g.bottom >= g.top + 11
                && y == g.bottom - 2
                && g.aside.is_some_and(|a| x >= a && x < g.w - 2))
            .then_some('a')
        })
    }
    // Mouse presses, drags and releases. Returns a command once one is complete.
    fn pointer(&mut self, g: &Geometry, event: &mut Event, now: Instant) -> Option<Command> {
        match *event {
            Event::Click(x, y) => {
                let Some(i) = g.hit(x, y).filter(|_| !self.zoom) else {
                    self.carry = None;
                    if let Some(c) = self.toolbar(g, x, y) {
                        *event = Event::Char(c)
                    }
                    return None;
                };
                if let Some(c) = self.carry.take().filter(|c| !c.mouse) {
                    return (i != c.from).then_some(Command::Move(c.from, i));
                }
                let double = self
                    .last_click
                    .is_some_and(|(j, at)| j == i && now.duration_since(at) < DOUBLE_CLICK);
                self.last_click = (!double).then_some((i, now));
                if double {
                    return Some(Command::Key('a'));
                }
                self.selected = i;
                self.carry = Some(Carry {
                    from: i,
                    over: None,
                    mouse: true,
                });
            }
            Event::Drag(x, y) => {
                if let Some(c) = self.carry.as_mut().filter(|c| c.mouse) {
                    c.over = g.hit(x, y)
                }
            }
            Event::Release(x, y) => {
                if let Some(c) = self.carry.take_if(|c| c.mouse)
                    && let Some(to) = g.hit(x, y).filter(|&to| to != c.from)
                {
                    self.last_click = None;
                    return Some(Command::Move(c.from, to));
                }
            }
            _ => (),
        }
        None
    }
    fn step(&mut self, event: &Event) -> bool {
        let s = self.selected;
        self.selected = match event {
            Event::Char('h') | Event::Left if !s.is_multiple_of(COLS) => s - 1,
            Event::Char('l') | Event::Right if s % COLS < COLS - 1 => s + 1,
            Event::Char('k') | Event::Up if s >= COLS => s - COLS,
            Event::Char('j') | Event::Down if s < KEYS - COLS => s + COLS,
            _ => return false,
        };
        true
    }
    pub fn browse(
        &mut self,
        t: &mut Terminal,
        keys: &[Key],
        title: &str,
        status: &str,
    ) -> io::Result<Command> {
        let mut g = Geometry::new(self.zoom);
        if !self.painted || !g.fits() {
            self.draw(keys, title, status)?;
            self.painted = true
        } else {
            let mut f = String::new();
            self.inspector(&mut f, &g, keys);
            self.footer(&mut f, &g, keys, status);
            terminal::output(&f)?
        }
        loop {
            let old = self.selected;
            let styles: [Style; KEYS] = std::array::from_fn(|i| self.style(i));
            let carried = self.carry;
            let mut event = t.event()?;
            if let Some(command) = self.pointer(&g, &mut event, Instant::now()) {
                return Ok(command);
            }
            let keyboard = self.carry.filter(|c| !c.mouse);
            match event {
                _ if self.step(&event) => {
                    if let Some(c) = self.carry.as_mut().filter(|c| !c.mouse) {
                        c.over = Some(self.selected)
                    }
                }
                Event::Resize | Event::Char('v')
                    if keyboard.is_none() || event == Event::Resize =>
                {
                    if event == Event::Char('v') {
                        self.zoom = !self.zoom
                    }
                    self.draw(keys, title, status)?;
                    g = Geometry::new(self.zoom)
                }
                Event::Char('?') => {
                    let groups = [("KEYBOARD", help::GRID_KEYS), ("MOUSE", help::GRID_MOUSE)];
                    help::show(t, "Workspace", &groups)?;
                    self.draw(keys, title, "")?
                }
                Event::Esc if keyboard.is_some() => {
                    self.selected = keyboard.map_or(old, |c| c.from);
                    self.carry = None
                }
                Event::Enter | Event::Char('m') if keyboard.is_some() => {
                    self.carry = None;
                    let from = keyboard.map_or(old, |c| c.from);
                    if self.selected != from {
                        return Ok(Command::Move(from, self.selected));
                    }
                }
                Event::Char('m') if !self.zoom && g.fits() => {
                    self.carry = Some(Carry {
                        from: self.selected,
                        over: Some(self.selected),
                        mouse: false,
                    })
                }
                Event::Interrupt => return Ok(Command::Key('q')),
                _ if keyboard.is_some() => (),
                Event::Char(c @ ('a' | 'o' | 'r' | 'i' | 'd' | 'p' | 's' | 'q' | 'u' | 'c')) => {
                    return Ok(Command::Key(c));
                }
                Event::Char(PASTE) | Event::Ctrl('v') => return Ok(Command::Key(PASTE)),
                Event::Enter => return Ok(Command::Key('a')),
                _ => (),
            }
            if self.zoom && old != self.selected {
                self.draw(keys, title, "")?
            } else if g.fits() && (old != self.selected || carried != self.carry) {
                let mut f = String::new();
                for (i, style) in styles.into_iter().enumerate() {
                    if style != self.style(i) {
                        self.label(&mut f, &g, &keys[i], i)
                    }
                }
                if old != self.selected {
                    self.inspector(&mut f, &g, keys)
                }
                self.detail_line(&mut f, &g, keys, "");
                terminal::output(&f)?
            }
        }
    }
}
fn dock_items() -> Vec<(char, &'static str)> {
    [EDIT, DECK].concat()
}
fn one_bar(w: usize) -> bool {
    all_fit(&dock_items(), w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(grid: &mut Grid, g: &Geometry, event: Event, at: Instant) -> Option<Command> {
        let mut event = event;
        grid.pointer(g, &mut event, at)
    }

    #[test]
    fn drag_moves_click_selects_and_double_click_edits() {
        let g = Geometry::fit(40, 120, false);
        let (ax, ay) = g.origin(3);
        let (bx, by) = g.origin(8);
        let t0 = Instant::now();
        let mut grid = Grid::default();
        assert!(click(&mut grid, &g, Event::Click(ax, ay), t0).is_none());
        assert_eq!(grid.selected, 3);
        assert!(click(&mut grid, &g, Event::Drag(bx, by), t0).is_none());
        assert!(grid.style(3) == Style::Source && grid.style(8) == Style::Target);
        assert!(matches!(
            click(&mut grid, &g, Event::Release(bx, by), t0),
            Some(Command::Move(3, 8))
        ));
        assert!(grid.carry.is_none() && grid.style(3) == Style::Selected);

        // A release on the pressed key, or outside the keys, only selects.
        let t1 = t0 + Duration::from_secs(5);
        click(&mut grid, &g, Event::Click(bx, by), t1);
        assert!(click(&mut grid, &g, Event::Release(bx, by), t1).is_none());
        let later = t1 + Duration::from_secs(1);
        click(&mut grid, &g, Event::Click(bx, by), later);
        assert!(click(&mut grid, &g, Event::Release(1, 1), later).is_none());
        assert_eq!(grid.selected, 8);
        let quick = later + Duration::from_millis(200);
        assert!(matches!(
            click(&mut grid, &g, Event::Click(bx, by), quick),
            Some(Command::Key('a'))
        ));
        // A third click starts over instead of editing again.
        assert!(click(&mut grid, &g, Event::Click(bx, by), quick).is_none());
    }

    #[test]
    fn labels_shorten_known_names_before_truncating() {
        let mut key = Key::default();
        key.args = vec!["deck:blank".into()];
        assert_eq!(label_text(&key, 0, 15), "Deck sleep");
        assert_eq!(label_text(&key, 0, 9), "Sleep");
        key.args = vec!["deck:live".into(), "clock".into()];
        assert_eq!(label_text(&key, 0, 9), "clock");
        assert_eq!(label_text(&Key::default(), 6, 9), "07");
    }
}
