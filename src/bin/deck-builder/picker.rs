use super::{
    graphics::{self, draw_image},
    help, keycap,
    library::Entry,
    list::{Layout, List, Routed, TOP, filter_hint, plural},
    model::{self, Key},
    terminal::{self, Event, Terminal},
    theme::*,
};
use open_streamdeck::layout::{COLS, ROWS};
use std::{
    env, io,
    path::{Path, PathBuf},
};

pub enum Pick {
    Open(PathBuf),
    New,
    Back,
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
            let event = t.event()?;
            // A failed open stays visible through the release of the click that caused it.
            if !matches!(
                event,
                Event::Resize | Event::Redraw | Event::Release(..) | Event::Drag(..) | Event::Other
            ) {
                self.status.clear()
            }
            match self.list.route(event, &l, &visible, &self.buttons()) {
                Routed::Button('n') | Routed::Event(Event::Char('n')) => return Ok(Pick::New),
                Routed::Button(_) | Routed::Event(Event::Esc) => return Ok(Pick::Back),
                Routed::Event(Event::Enter) => {
                    return Ok(Pick::Open(self.entries[self.list.cursor].path.clone()));
                }
                Routed::Event(Event::Char('?')) => {
                    let mut keys = help::LIST_KEYS.to_vec();
                    keys.push(("n", "New profile"));
                    let groups = [("KEYBOARD", &keys[..]), ("MOUSE", help::LIST_MOUSE)];
                    help::show(t, "Profile library", &groups)?
                }
                Routed::Event(Event::Redraw) => graphics::forget(),
                Routed::Event(_) => (),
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
        button_row(&mut f, l.dock(), l.w, &self.buttons(), Some('n'));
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
    use super::{super::library::Kind, *};

    fn entry(label: &str, parent: Option<usize>) -> Entry {
        Entry {
            path: PathBuf::from(label),
            label: label.into(),
            kind: if parent.is_none() {
                Kind::Profile
            } else {
                Kind::Page
            },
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
}
