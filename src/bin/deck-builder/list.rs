use super::{
    terminal::{self, Event},
    theme::*,
};

pub const TOP: usize = 6;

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
    pub fn fit(h: usize, w: usize) -> Self {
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
    pub start: usize,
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
    pub fn window(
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

    pub fn step(&mut self, visible: &[usize], delta: isize) {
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

    // Clicks on the dock become its buttons, with Filter and Help taken as their keys, and a
    // click on the preview chooses the cursor row. Everything else goes through handle.
    pub fn route(
        &mut self,
        event: Event,
        l: &Layout,
        visible: &[usize],
        buttons: &[(char, &str)],
    ) -> Routed {
        let event = match event {
            Event::Click(x, y) if y == l.dock() => match button_at(buttons, l.w, x) {
                Some('/') => {
                    self.filtering = true;
                    Event::Other
                }
                Some('?') => Event::Char('?'),
                Some(c) => return Routed::Button(c),
                None => Event::Other,
            },
            Event::Click(x, y)
                if l.preview.is_some_and(|px| x >= px) && (TOP..l.hint()).contains(&y) =>
            {
                Event::Enter
            }
            other => other,
        };
        Routed::Event(self.handle(event, l, visible))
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

pub enum Routed {
    // A dock button the list does not handle itself.
    Button(char),
    Event(Event),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_layouts_drop_the_preview_and_keep_at_least_one_row() {
        let wide = Layout::fit(40, 120);
        assert_eq!((wide.per, wide.list, wide.preview), (29, 48, Some(54)));
        let narrow = Layout::fit(20, 70);
        assert_eq!((narrow.per, narrow.list, narrow.preview), (9, 65, None));
        assert_eq!(Layout::fit(5, 20).per, 1);
    }
}
