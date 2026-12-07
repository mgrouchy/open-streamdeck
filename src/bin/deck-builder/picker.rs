use super::{
    graphics, help, keycap,
    library::Entry,
    model::{self, Key},
    screen::{draw_image, frame, short},
    terminal::{self, Event, Terminal},
    theme::*,
};
use open_streamdeck::layout::{COLS, ROWS};
use std::{
    env, io,
    path::{Path, PathBuf},
};

pub const TOP: usize = 6;

pub enum Pick {
    Open(PathBuf),
    New,
    Back,
}

pub struct Layout {
    h: usize,
    pub w: usize,
    pub per: usize,
    pub list: usize,
    pub preview: Option<usize>,
}
impl Layout {
    pub fn new() -> Self {
        let (h, w) = terminal::size();
        Self::fit(h, w)
    }
    fn fit(h: usize, w: usize) -> Self {
        let wide = w >= 88;
        let list = if wide {
            (w / 2 - 4).clamp(34, 48)
        } else {
            w.saturating_sub(5)
        };
        Self {
            h,
            w,
            per: h.saturating_sub(11).max(1),
            list,
            preview: wide.then_some(3 + list + 3),
        }
    }
    pub fn hint(&self) -> usize {
        self.h.saturating_sub(3).max(1)
    }
    pub fn dock(&self) -> usize {
        self.h.saturating_sub(1).max(1)
    }
}

pub fn filter_hint(choose: &str) -> String {
    hints(&[
        ("Type", "Filter"),
        ("↑ ↓", "Select"),
        ("↵", choose),
        ("Esc", "Clear filter"),
    ])
}

pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

// Cursor, scrolling and filter state shared by the full-screen lists.
#[derive(Default)]
pub struct List {
    pub cursor: usize,
    start: usize,
    pub query: String,
    pub filtering: bool,
}

impl List {
    pub fn at(cursor: usize) -> Self {
        Self {
            cursor,
            ..Self::default()
        }
    }

    pub fn matches(&self, label: &str) -> bool {
        label.to_lowercase().contains(&self.query.to_lowercase())
    }

    // First visible row: scrolls only as far as needed, and shows the cursor row's parent when it fits.
    fn window(
        &self,
        visible: &[usize],
        per: usize,
        parent: impl Fn(usize) -> Option<usize>,
    ) -> usize {
        let Some(row) = visible.iter().position(|&i| i == self.cursor) else {
            return 0;
        };
        let mut start = self.start.min(row).max((row + 1).saturating_sub(per));
        if let Some(parent) = parent(visible[row])
            && let Some(top) = visible.iter().position(|&i| i == parent)
            && top < start
            && row - top < per
        {
            start = top
        }
        start.min(visible.len().saturating_sub(per))
    }

    // Keeps the cursor on a visible row and scrolls to it; returns the first row shown.
    pub fn settle(
        &mut self,
        visible: &[usize],
        per: usize,
        parent: impl Fn(usize) -> Option<usize>,
    ) -> usize {
        if !visible.contains(&self.cursor)
            && let Some(&first) = visible.first()
        {
            self.cursor = first
        }
        self.start = self.window(visible, per, parent);
        self.start
    }

    fn step(&mut self, visible: &[usize], delta: isize) {
        if let Some(row) = visible.iter().position(|&i| i == self.cursor) {
            let row = row.saturating_add_signed(delta).min(visible.len() - 1);
            self.cursor = visible[row]
        }
    }

    // Navigation, filtering and row clicks. Returns Enter to choose the cursor row, Esc to
    // leave, Other once handled, or any event the caller owns.
    pub fn handle(&mut self, event: Event, l: &Layout, visible: &[usize]) -> Event {
        let page = l.per as isize;
        match event {
            Event::Click(x, y)
                if (TOP..TOP + l.per).contains(&y) && (3..3 + l.list).contains(&x) =>
            {
                if let Some(&i) = visible.get(self.start + y - TOP) {
                    if i == self.cursor {
                        return Event::Enter;
                    }
                    self.cursor = i
                }
            }
            Event::Up => self.step(visible, -1),
            Event::Down => self.step(visible, 1),
            Event::PageUp => self.step(visible, -page),
            Event::PageDown => self.step(visible, page),
            Event::Home => self.step(visible, -isize::MAX),
            Event::End => self.step(visible, isize::MAX),
            Event::Enter => {
                if visible.contains(&self.cursor) {
                    return Event::Enter;
                }
            }
            Event::Esc if self.filtering || !self.query.is_empty() => {
                self.query.clear();
                self.filtering = false
            }
            Event::Esc | Event::Interrupt => return Event::Esc,
            Event::Backspace if self.filtering => {
                self.query.pop();
            }
            Event::ClearLine if self.filtering => self.query.clear(),
            Event::Paste(text) if self.filtering => {
                self.query.extend(text.chars().filter(|c| !c.is_control()))
            }
            Event::Char(c) if self.filtering => self.query.push(c),
            Event::Char('/') => self.filtering = true,
            Event::Char('k') => self.step(visible, -1),
            Event::Char('j') => self.step(visible, 1),
            Event::Char('g') => self.step(visible, -isize::MAX),
            Event::Char('G') => self.step(visible, isize::MAX),
            Event::Char('q') => return Event::Esc,
            other => return other,
        }
        Event::Other
    }

    // The title row with a count, and the filter bar once filtering starts.
    pub fn heading(
        &self,
        f: &mut String,
        l: &Layout,
        title: &str,
        (start, shown, total): (usize, usize, usize),
        noun: &str,
    ) {
        field(f, 3, 3, l.list, title, CANVAS, TITLE);
        let count = if shown > l.per {
            let end = (start + l.per).min(shown);
            format!("{}-{end} of {shown}", start + 1)
        } else if self.query.is_empty() {
            match total {
                0 => String::new(),
                n => plural(n, noun),
            }
        } else {
            format!("{shown} of {total}")
        };
        let width = text_width(&count);
        if l.list > width + 18 {
            field(f, 3, 3 + l.list - width, width, &count, CANVAS, MUTED)
        }
        if self.filtering || !self.query.is_empty() {
            let bg = if self.filtering { FOCUS } else { PANEL };
            field(
                f,
                TOP - 1,
                3,
                l.list,
                &format!(" / {}{}", self.query, if self.filtering { "▏" } else { "" }),
                bg,
                TITLE,
            );
        }
    }

    // Paints a row's background and selection bar; returns the background for its text.
    pub fn bar(&self, f: &mut String, l: &Layout, y: usize, i: usize) -> &'static str {
        let selected = i == self.cursor;
        let bg = if selected { FOCUS } else { CANVAS };
        field(f, y, 3, l.list, "", bg, FG);
        field(f, y, 3, 1, if selected { "▌" } else { " " }, bg, LILAC);
        bg
    }
}

pub struct Picker {
    root: PathBuf,
    entries: Vec<Entry>,
    current: Option<PathBuf>,
    list: List,
    pub status: String,
}

impl Picker {
    pub fn new(root: &Path, entries: Vec<Entry>, current: Option<&Path>) -> Self {
        Self {
            list: List::at(
                entries
                    .iter()
                    .position(|e| Some(e.path.as_path()) == current)
                    .unwrap_or(0),
            ),
            root: root.to_owned(),
            entries,
            current: current.map(Path::to_owned),
            status: String::new(),
        }
    }

    // A child stays with its matching profile, and a profile with its matching children.
    fn visible(&self) -> Vec<usize> {
        let hit = |e: &Entry| self.list.matches(&e.label);
        (0..self.entries.len())
            .filter(|&i| {
                let e = &self.entries[i];
                hit(e)
                    || e.parent.is_some_and(|p| hit(&self.entries[p]))
                    || self.entries.iter().any(|c| c.parent == Some(i) && hit(c))
            })
            .collect()
    }

    fn window(&self, visible: &[usize], per: usize) -> usize {
        self.list.window(visible, per, |i| self.entries[i].parent)
    }

    fn buttons(&self) -> [(char, &'static str); 4] {
        let back = if self.current.is_some() {
            "q Back"
        } else {
            "q Quit"
        };
        [
            ('n', "n New profile"),
            ('/', "/ Filter"),
            ('?', "? Help"),
            ('q', back),
        ]
    }

    pub fn pick(&mut self, t: &mut Terminal) -> io::Result<Pick> {
        loop {
            let visible = self.visible();
            let l = Layout::new();
            self.list
                .settle(&visible, l.per, |i| self.entries[i].parent);
            self.draw(!t.typeahead())?;
            let mut event = t.event()?;
            // A failed open stays visible through the release of the click that caused it.
            if !matches!(
                event,
                Event::Resize | Event::Release(..) | Event::Drag(..) | Event::Other
            ) {
                self.status.clear()
            }
            if let Event::Click(x, y) = event {
                if y == l.dock() {
                    event = match button_at(&self.buttons(), l.w, x) {
                        Some('n') => return Ok(Pick::New),
                        Some('q') => return Ok(Pick::Back),
                        Some('?') => Event::Char('?'),
                        Some(_) => {
                            self.list.filtering = true;
                            Event::Other
                        }
                        None => Event::Other,
                    }
                } else if l.preview.is_some_and(|px| x >= px) && (TOP..l.hint()).contains(&y) {
                    event = Event::Enter
                }
            }
            match self.list.handle(event, &l, &visible) {
                Event::Enter => return Ok(Pick::Open(self.entries[self.list.cursor].path.clone())),
                Event::Esc => return Ok(Pick::Back),
                Event::Char('n') => return Ok(Pick::New),
                Event::Char('?') => {
                    let mut keys = help::LIST_KEYS.to_vec();
                    keys.push(("n", "New profile"));
                    let groups = [("KEYBOARD", &keys[..]), ("MOUSE", help::LIST_MOUSE)];
                    help::show(t, "Profile library", &groups)?
                }
                _ => (),
            }
        }
    }

    pub fn draw(&self, preview: bool) -> io::Result<()> {
        let l = Layout::new();
        let visible = self.visible();
        let start = self.window(&visible, l.per);
        let mut f = frame();
        header(&mut f, l.w, "Library");
        let shown = (start, visible.len(), self.entries.len());
        self.list
            .heading(&mut f, &l, "Profile library", shown, "layout");
        let root = match env::var_os("HOME").map(PathBuf::from) {
            Some(home) if self.root.starts_with(&home) && home.parent().is_some() => {
                Path::new("~").join(self.root.strip_prefix(&home).unwrap_or(&self.root))
            }
            _ => self.root.clone(),
        };
        let root = root.display().to_string();
        field(
            &mut f,
            4,
            3,
            l.w.saturating_sub(5),
            &short(&root, l.w.saturating_sub(5)),
            CANVAS,
            MUTED,
        );
        if self.entries.is_empty() {
            for (r, text) in [
                "",
                "  No profiles yet.",
                "  Press n or click New profile to start a blank layout.",
                "",
            ]
            .iter()
            .enumerate()
            {
                field(
                    &mut f,
                    TOP + 1 + r,
                    3,
                    l.w.saturating_sub(5),
                    text,
                    PANEL,
                    FG,
                )
            }
        } else if visible.is_empty() {
            let text = format!(
                "No layouts match “{}”. Esc clears the filter.",
                self.list.query
            );
            field(&mut f, TOP, 3, l.list, &text, CANVAS, MUTED)
        }
        for row in start..(start + l.per).min(visible.len()) {
            let last = visible
                .get(row + 1)
                .is_none_or(|&next| self.entries[next].parent.is_none());
            self.row(&mut f, &l, TOP + row - start, visible[row], last)
        }
        if let Some(x) = l.preview
            && preview
            && visible.contains(&self.list.cursor)
        {
            self.preview(&mut f, &l, x)
        }
        let leave = if self.current.is_some() {
            ("Esc", "Back to editor")
        } else {
            ("q", "Quit")
        };
        let (hint, color) = if !self.status.is_empty() {
            (self.status.clone(), ROSE)
        } else if self.entries.is_empty() {
            (hints(&[("n", "New profile"), ("?", "Help"), leave]), MUTED)
        } else if self.list.filtering {
            (filter_hint("Open"), MUTED)
        } else {
            let pairs = [
                ("↑ ↓", "Select"),
                ("↵", "Open"),
                ("/", "Filter"),
                ("?", "Help"),
                leave,
            ];
            (hints(&pairs), MUTED)
        };
        field(
            &mut f,
            l.hint(),
            3,
            l.w.saturating_sub(5),
            &hint,
            CANVAS,
            color,
        );
        button_row(&mut f, l.dock(), l.w, &self.buttons());
        terminal::output(&f)
    }

    fn row(&self, f: &mut String, l: &Layout, y: usize, i: usize, last: bool) {
        let e = &self.entries[i];
        let selected = i == self.list.cursor;
        let bg = self.list.bar(f, l, y, i);
        // A fixed column fits "15 keys", so names truncate at the same place on every row.
        let mut right = 0;
        if l.list >= 30 {
            let keys = match e.keys {
                0 => "empty".into(),
                n => plural(n, "key"),
            };
            right = 8;
            let pad = 7 - text_width(&keys);
            field(
                f,
                y,
                3 + l.list - right,
                7,
                &format!("{:pad$}{keys}", ""),
                bg,
                MUTED,
            );
            if self.current.as_deref() == Some(e.path.as_path()) {
                right += 8;
                field(f, y, 3 + l.list - right, 6, "● open", bg, MINT);
            }
        }
        let mut x = 5;
        if e.parent.is_some() {
            field(f, y, x, 2, if last { "└" } else { "├" }, bg, EDGE);
            x += 2
        }
        let room = (3 + l.list).saturating_sub(x + right + 1);
        let name = short(&e.label, room);
        field(f, y, x, room, &name, bg, if selected { TITLE } else { FG });
        if let Some(opener) = &e.opener {
            let used = text_width(&name) + 1;
            let note = short(&format!("· {opener}"), room.saturating_sub(used));
            field(f, y, x + used, text_width(&note), &note, bg, MUTED);
        }
    }

    fn preview(&self, f: &mut String, l: &Layout, x: usize) {
        let e = &self.entries[self.list.cursor];
        let w = l.w.saturating_sub(x + 2);
        let parent = e.parent.map(|p| &self.entries[p]);
        let title = match parent {
            Some(p) => format!("{} / {}", p.label, e.label),
            None => e.label.clone(),
        };
        field(f, TOP, x, w, &short(&title, w), CANVAS, TITLE);
        let kind = match (parent, &e.opener) {
            (None, _) if e.imported => {
                let (folders, pages): (Vec<_>, Vec<_>) = self
                    .entries
                    .iter()
                    .filter(|c| c.parent == Some(self.list.cursor))
                    .partition(|c| c.folder());
                let mut kind = format!("Imported profile · {}", plural(pages.len() + 1, "page"));
                if !folders.is_empty() {
                    kind += &format!(" · {}", plural(folders.len(), "folder"))
                }
                kind
            }
            (None, _) => "Profile".into(),
            (Some(_), Some(opener)) => format!("Folder, opened by {opener}"),
            (Some(_), None) if e.folder() => "Folder".into(),
            (Some(_), None) => "Imported page".into(),
        };
        field(f, TOP + 1, x, w, &kind, CANVAS, MUTED);
        let keys = match model::read(&e.path) {
            Ok(keys) => keys,
            Err(err) => {
                field(
                    f,
                    TOP + 2,
                    x,
                    w,
                    &format!("Cannot read: {err}"),
                    CANVAS,
                    ROSE,
                );
                return;
            }
        };
        let count = |test: fn(&Key) -> bool| keys.iter().filter(|k| test(k)).count();
        let assigned = count(|k| !k.invalid() && !k.args.is_empty());
        let mut stats = format!("{assigned} of {} keys assigned", keys.len());
        for (n, what) in [
            (count(Key::needs_replacement), "to map"),
            (count(Key::invalid), "to repair"),
        ] {
            if n > 0 {
                stats += &format!(" · {n} {what}")
            }
        }
        field(f, TOP + 2, x, w, &stats, CANVAS, FG);
        let first = TOP + 4;
        let rows = l.hint().saturating_sub(1 + first);
        // Three rows of half-height keys, with gaps and a border only when they leave keys of 4 or more.
        let fit = |pad: usize| {
            let tall = rows.saturating_sub(4 * pad) / ROWS * 2;
            let wide = w.saturating_sub(4 + 2 * pad) / COLS;
            tall.min(wide).min(12) & !1
        };
        let pad = usize::from(fit(1) >= 4);
        let side = fit(pad);
        if side < 4 {
            return;
        }
        let (pitch_x, pitch_y) = (side + 1, side / 2 + pad);
        for r in 0..ROWS * pitch_y + pad {
            field(f, first + r, x, COLS * pitch_x - 1 + 2 * pad, "", BED, FG)
        }
        for (i, key) in keys.iter().enumerate() {
            let kx = x + pad + i % COLS * pitch_x;
            let ky = first + pad + i / COLS * pitch_y;
            // Thumbnails stay at panel size: each cursor move resends changed keys,
            // about 20 KB each instead of 83 KB at 2x.
            let cap = keycap::render(key, 1);
            draw_image(f, &cap, graphics::MINI + i, kx, ky, side)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(label: &str, parent: Option<usize>) -> Entry {
        Entry {
            path: PathBuf::from(label),
            label: label.into(),
            parent,
            keys: 0,
            imported: parent.is_none(),
            opener: None,
        }
    }

    fn picker() -> Picker {
        let entries = vec![
            entry("Desk", None),
            entry("Music", None),
            entry("Page 2", Some(1)),
            entry("Folder 1", Some(1)),
            entry("Travel", None),
            entry("Page 2", Some(4)),
        ];
        Picker::new(Path::new("/"), entries, Some(Path::new("Folder 1")))
    }

    #[test]
    fn filter_keeps_tree_context() {
        let mut p = picker();
        assert_eq!(p.list.cursor, 3);
        p.list.query = "MUS".into();
        assert_eq!(p.visible(), [1, 2, 3]);
        p.list.query = "folder".into();
        assert_eq!(p.visible(), [1, 3]);
        p.list.query = "page".into();
        assert_eq!(p.visible(), [1, 2, 4, 5]);
        p.list.query = "nothing".into();
        let l = Layout::fit(40, 120);
        assert!(p.visible().is_empty());
        assert_eq!(p.list.handle(Event::Enter, &l, &p.visible()), Event::Other);
    }

    #[test]
    fn navigation_clamps_and_scrolling_keeps_the_profile_in_view() {
        let mut p = picker();
        let all = p.visible();
        p.list.step(&all, isize::MAX);
        assert_eq!(p.list.cursor, 5);
        p.list.step(&all, -isize::MAX);
        assert_eq!(p.list.cursor, 0);
        p.list.step(&all, 3);
        assert_eq!(p.list.cursor, 3);
        // Three rows: the cursor's profile, Music, stays above Folder 1.
        assert_eq!(p.window(&all, 3), 1);
        p.list.start = 1;
        p.list.step(&all, 1);
        assert_eq!(p.window(&all, 3), 2);
        // Two rows cannot hold Music and Folder 1 with Page 2 between them.
        p.list.start = 0;
        p.list.cursor = 3;
        assert_eq!(p.window(&all, 2), 2);
        p.list.cursor = 0;
        p.list.start = 4;
        assert_eq!(p.window(&all, 2), 0);
        assert_eq!(p.window(&all, 10), 0);
    }

    #[test]
    fn narrow_layouts_drop_the_preview_and_keep_at_least_one_row() {
        let wide = Layout::fit(40, 120);
        assert_eq!((wide.per, wide.list, wide.preview), (29, 48, Some(54)));
        let narrow = Layout::fit(20, 70);
        assert_eq!((narrow.per, narrow.list, narrow.preview), (9, 65, None));
        assert_eq!(Layout::fit(5, 20).per, 1);
    }
}
