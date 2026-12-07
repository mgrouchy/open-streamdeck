use super::{
    describe,
    geometry::Geometry,
    graphics::{self, draw_image},
    help, inspector, keycap,
    model::Key,
    terminal::{self, Event, Terminal},
    theme::*,
};
use open_streamdeck::layout::{COLS, KEYS};
use std::{
    fmt::Write as _,
    io,
    time::{Duration, Instant},
};

// Editor commands that leave the keybed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Command,
    App,
    Shortcut,
    Icon,
    Remove,
    Undo,
    Copy,
    Paste,
    Profiles,
    Start,
    Quit,
}

impl Action {
    pub fn from_key(c: char) -> Option<Self> {
        Some(match c {
            'a' => Self::Command,
            'o' => Self::App,
            'r' => Self::Shortcut,
            'i' => Self::Icon,
            'd' => Self::Remove,
            'u' => Self::Undo,
            'c' => Self::Copy,
            'p' => Self::Profiles,
            's' => Self::Start,
            'q' => Self::Quit,
            _ => return None,
        })
    }
}

// What a toolbar button or its key does: an action, or something the keybed does itself.
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Do(Action),
    Zoom,
    Help,
}

impl Tool {
    fn from_key(c: char) -> Option<Self> {
        match c {
            'v' => Some(Self::Zoom),
            '?' => Some(Self::Help),
            c => Action::from_key(c).map(Self::Do),
        }
    }
}

const EDIT: &[(Tool, &str)] = &[
    (Tool::Do(Action::Command), "a Command"),
    (Tool::Do(Action::App), "o App"),
    (Tool::Do(Action::Shortcut), "r Shortcut"),
    (Tool::Do(Action::Icon), "i Icon"),
    (Tool::Do(Action::Remove), "d Remove"),
    (Tool::Do(Action::Undo), "u Undo"),
    (Tool::Do(Action::Copy), "c Copy"),
    (Tool::Do(Action::Paste), "^V Paste"),
];
const DECK: &[(Tool, &str)] = &[
    (Tool::Do(Action::Profiles), "p Profiles"),
    (Tool::Zoom, "v Zoom"),
    (Tool::Help, "? Help"),
    (Tool::Do(Action::Quit), "q Quit"),
    (Tool::Do(Action::Start), "s Start deck"),
];
const START: Option<Tool> = Some(Tool::Do(Action::Start));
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

// The footer's message, coloured by what happened.
pub enum Status {
    Info(String),
    Blocked(String),
    Failed(String),
}

impl Default for Status {
    fn default() -> Self {
        Self::Info(String::new())
    }
}

impl Status {
    fn text(&self) -> &str {
        match self {
            Self::Info(s) | Self::Blocked(s) | Self::Failed(s) => s,
        }
    }
    fn color(&self) -> &'static str {
        match self {
            Self::Info(_) => MUTED,
            Self::Blocked(_) => AMBER,
            Self::Failed(_) => ROSE,
        }
    }
}

pub enum Command {
    Do(Action),
    Move(usize, usize),
}

// A key being moved.
#[derive(Clone, Copy, PartialEq)]
enum Carry {
    // Starts at every press and becomes visible once the pointer leaves the key.
    Mouse { from: usize, over: Option<usize> },
    // Follows the selection.
    Keyboard { from: usize },
}

// What a mouse event amounts to.
enum Pointed {
    Command(Command),
    Toolbar(Tool),
    None,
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
// The caption under a key, shortened to fit before it is truncated.
fn label_text(key: &Key, i: usize, width: usize) -> String {
    if key.args.is_empty() && key.icon.is_none() && !key.invalid() && !key.needs_replacement() {
        return format!("{:02}", i + 1);
    }
    let (name, shorter) = describe::names(key);
    if text_width(&name) <= width {
        return name;
    }
    short(&shorter, width)
}
impl Grid {
    pub fn invalidate(&mut self) {
        self.painted = false
    }
    // The carried key and the key a drop would land on, once the carry is visible.
    fn moving(&self) -> Option<(usize, Option<usize>)> {
        match self.carry? {
            Carry::Keyboard { from } => Some((from, Some(self.selected).filter(|&o| o != from))),
            Carry::Mouse { from, over } => {
                let to = over.filter(|&o| o != from)?;
                Some((from, Some(to)))
            }
        }
    }
    fn style(&self, i: usize) -> Style {
        match self.moving() {
            Some((from, _)) if from == i => Style::Source,
            Some((_, to)) if to == Some(i) => Style::Target,
            Some(_) => Style::Plain,
            None if self.selected == i => Style::Selected,
            None => Style::Plain,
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
    fn carry_note(&self, keys: &[Key], from: usize, to: Option<usize>) -> String {
        let name = |i: usize| label_text(&keys[i], i, 24);
        let moving = format!("Moving key {:02} ({})", from + 1, name(from));
        let (drop, cancel) = match self.carry {
            Some(Carry::Mouse { .. }) => ("release", ""),
            _ => ("↵", "  ·  Esc cancels"),
        };
        let what = match to {
            None => "arrows choose a key".into(),
            Some(o) if keys[o].args.is_empty() && keys[o].icon.is_none() => {
                format!("{drop} to move it to key {:02}", o + 1)
            }
            Some(o) => format!("{drop} to swap with key {:02} ({})", o + 1, name(o)),
        };
        format!("{moving}  ·  {what}{cancel}")
    }
    fn detail_line(&self, f: &mut String, g: &Geometry, keys: &[Key], status: &Status) {
        let r = g
            .dock
            .saturating_sub(if one_bar(g.w) { 2 } else { 3 })
            .max(1);
        let (note, color) = if let Some((from, to)) = self.moving() {
            (self.carry_note(keys, from, to), LILAC)
        } else if !status.text().is_empty() {
            (status.text().to_owned(), status.color())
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
    fn footer(&self, f: &mut String, g: &Geometry, keys: &[Key], status: &Status) {
        at(f, g.bottom + 1, 1);
        write!(f, "{CANVAS}\x1b[J").unwrap();
        self.detail_line(f, g, keys, status);
        if one_bar(g.w) {
            button_row(f, g.dock, g.w, &dock_items(), START)
        } else {
            button_row(f, g.dock.saturating_sub(1).max(1), g.w, EDIT, START);
            button_row(f, g.dock, g.w, DECK, START)
        }
    }
    pub fn draw(&self, keys: &[Key], title: &str, status: &Status) -> io::Result<()> {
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
    fn toolbar(&self, g: &Geometry, x: usize, y: usize) -> Option<Tool> {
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
            .then_some(Tool::Do(Action::Command))
        })
    }
    // Mouse presses, drags and releases: a command once one is complete, or the toolbar
    // button clicked.
    fn pointer(&mut self, g: &Geometry, event: &Event, now: Instant) -> Pointed {
        match *event {
            Event::Click(x, y) => {
                let Some(i) = g.hit(x, y).filter(|_| !self.zoom) else {
                    self.carry = None;
                    return self
                        .toolbar(g, x, y)
                        .map_or(Pointed::None, Pointed::Toolbar);
                };
                if let Some(Carry::Keyboard { from }) = self.carry.take() {
                    return if i != from {
                        Pointed::Command(Command::Move(from, i))
                    } else {
                        Pointed::None
                    };
                }
                let double = self
                    .last_click
                    .is_some_and(|(j, at)| j == i && now.duration_since(at) < DOUBLE_CLICK);
                self.last_click = (!double).then_some((i, now));
                if double {
                    return Pointed::Command(Command::Do(Action::Command));
                }
                self.selected = i;
                self.carry = Some(Carry::Mouse {
                    from: i,
                    over: None,
                });
            }
            Event::Drag(x, y) => {
                if let Some(Carry::Mouse { over, .. }) = &mut self.carry {
                    *over = g.hit(x, y)
                }
            }
            Event::Release(x, y) => {
                if let Some(Carry::Mouse { from, .. }) =
                    self.carry.take_if(|c| matches!(c, Carry::Mouse { .. }))
                    && let Some(to) = g.hit(x, y).filter(|&to| to != from)
                {
                    self.last_click = None;
                    return Pointed::Command(Command::Move(from, to));
                }
            }
            _ => (),
        }
        Pointed::None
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
    fn help(&mut self, t: &mut Terminal, keys: &[Key], title: &str) -> io::Result<()> {
        let groups = [("KEYBOARD", help::GRID_KEYS), ("MOUSE", help::GRID_MOUSE)];
        help::show(t, "Workspace", &groups)?;
        self.draw(keys, title, &Status::default())
    }
    fn repaint(&mut self, g: &mut Geometry, (keys, title): (&[Key], &str)) -> io::Result<()> {
        self.draw(keys, title, &Status::default())?;
        *g = Geometry::new(self.zoom);
        Ok(())
    }
    fn tool(
        &mut self,
        t: &mut Terminal,
        g: &mut Geometry,
        (keys, title): (&[Key], &str),
        tool: Tool,
    ) -> io::Result<Option<Command>> {
        match tool {
            Tool::Do(action) => return Ok(Some(Command::Do(action))),
            Tool::Zoom => {
                self.zoom = !self.zoom;
                self.repaint(g, (keys, title))?
            }
            Tool::Help => self.help(t, keys, title)?,
        }
        Ok(None)
    }
    // Keys while a key is carried by keyboard: arrows choose where, Enter or m drops it.
    fn carrying(
        &mut self,
        t: &mut Terminal,
        view: (&[Key], &str),
        from: usize,
        event: Event,
    ) -> io::Result<Option<Command>> {
        if self.step(&event) {
            return Ok(None);
        }
        match event {
            Event::Char('?') => self.help(t, view.0, view.1)?,
            Event::Esc => {
                self.selected = from;
                self.carry = None
            }
            Event::Enter | Event::Char('m') => {
                self.carry = None;
                if self.selected != from {
                    return Ok(Some(Command::Move(from, self.selected)));
                }
            }
            Event::Interrupt => return Ok(Some(Command::Do(Action::Quit))),
            _ => (),
        }
        Ok(None)
    }
    fn idle(
        &mut self,
        t: &mut Terminal,
        g: &mut Geometry,
        view: (&[Key], &str),
        event: Event,
    ) -> io::Result<Option<Command>> {
        if self.step(&event) {
            return Ok(None);
        }
        Ok(match event {
            Event::Char('m') if !self.zoom && g.fits() => {
                self.carry = Some(Carry::Keyboard {
                    from: self.selected,
                });
                None
            }
            Event::Char(c) => match Tool::from_key(c) {
                Some(tool) => self.tool(t, g, view, tool)?,
                None => None,
            },
            Event::Ctrl('v') => Some(Command::Do(Action::Paste)),
            Event::Enter => Some(Command::Do(Action::Command)),
            Event::Interrupt => Some(Command::Do(Action::Quit)),
            _ => None,
        })
    }
    pub fn browse(
        &mut self,
        t: &mut Terminal,
        keys: &[Key],
        title: &str,
        status: &Status,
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
        let view = (keys, title);
        loop {
            let old = self.selected;
            let styles: [Style; KEYS] = std::array::from_fn(|i| self.style(i));
            let carried = self.carry;
            let event = t.event()?;
            let command = match self.pointer(&g, &event, Instant::now()) {
                Pointed::Command(command) => Some(command),
                Pointed::Toolbar(tool) => self.tool(t, &mut g, view, tool)?,
                Pointed::None if matches!(event, Event::Resize | Event::Redraw) => {
                    // Ctrl-L also resends the bitmaps, in case the terminal lost them.
                    if event == Event::Redraw {
                        graphics::forget()
                    }
                    self.repaint(&mut g, view)?;
                    None
                }
                Pointed::None => match self.carry {
                    Some(Carry::Keyboard { from }) => self.carrying(t, view, from, event)?,
                    _ => self.idle(t, &mut g, view, event)?,
                },
            };
            if let Some(command) = command {
                return Ok(command);
            }
            if self.zoom && old != self.selected {
                self.draw(keys, title, &Status::default())?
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
                self.detail_line(&mut f, &g, keys, &Status::default());
                terminal::output(&f)?
            }
        }
    }
}
fn dock_items() -> Vec<(Tool, &'static str)> {
    [EDIT, DECK].concat()
}
fn one_bar(w: usize) -> bool {
    all_fit(&dock_items(), w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(grid: &mut Grid, g: &Geometry, event: Event, at: Instant) -> Option<Command> {
        match grid.pointer(g, &event, at) {
            Pointed::Command(command) => Some(command),
            _ => None,
        }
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
            Some(Command::Do(Action::Command))
        ));
        // A third click starts over instead of editing again.
        assert!(click(&mut grid, &g, Event::Click(bx, by), quick).is_none());
    }

    #[test]
    fn labels_shorten_known_names_before_truncating() {
        let mut key = Key {
            args: vec!["deck:blank".into()],
            ..Key::default()
        };
        assert_eq!(label_text(&key, 0, 15), "Deck sleep");
        assert_eq!(label_text(&key, 0, 9), "Sleep");
        key.args = vec!["deck:live".into(), "clock".into()];
        assert_eq!(label_text(&key, 0, 9), "clock");
        assert_eq!(label_text(&Key::default(), 6, 9), "07");
    }
}
