use super::{
    screen::frame,
    terminal::{self, Event, Terminal},
    theme::*,
};
use std::io;

pub type Entry = (&'static str, &'static str);

pub const GRID_KEYS: &[Entry] = &[
    ("↑↓←→  hjkl", "Select a key"),
    ("↵  a", "Edit command"),
    ("o", "Assign an app"),
    ("r", "Assign a shortcut"),
    ("i", "Set icon"),
    ("d", "Remove action/icon"),
    ("m", "Move; ↵ drops it"),
    ("c", "Copy key"),
    ("^V", "Paste onto key"),
    ("u", "Undo last change"),
    ("v", "Zoom artwork"),
    ("p", "Profiles and pages"),
    ("s", "Start the deck"),
    ("^L", "Redraw"),
    ("?", "This help"),
    ("q", "Quit"),
];
pub const GRID_MOUSE: &[Entry] = &[
    ("Click", "Select key, button"),
    ("Double-click", "Edit command"),
    ("Drag", "Move or swap keys"),
    ("Wheel", "Up or down a row"),
];
pub const LIST_KEYS: &[Entry] = &[
    ("↑ ↓  j k", "Select"),
    ("Home End  g G", "First or last"),
    ("PgUp PgDn", "Scroll a page"),
    ("↵", "Choose"),
    ("/", "Filter by name"),
    ("Esc", "Clear filter, go back"),
    ("?", "This help"),
    ("q", "Go back"),
];
pub const LIST_MOUSE: &[Entry] = &[
    ("Click", "Select a row"),
    ("Click again", "Choose it"),
    ("Click preview", "Choose selected row"),
    ("Wheel", "Move the selection"),
];

// A full screen, so key artwork never covers it. Any key or click goes back.
pub fn show(t: &mut Terminal, screen: &str, groups: &[(&str, &[Entry])]) -> io::Result<()> {
    loop {
        draw(screen, groups)?;
        match t.event()? {
            Event::Resize | Event::Release(..) | Event::Drag(..) | Event::Other => (),
            _ => return Ok(()),
        }
    }
}

fn draw(screen: &str, groups: &[(&str, &[Entry])]) -> io::Result<()> {
    let (h, w) = terminal::size();
    let mut f = frame();
    header(&mut f, w, "Help");
    field(
        &mut f,
        3,
        3,
        w.saturating_sub(5),
        &format!("{screen}: keys and mouse"),
        CANVAS,
        TITLE,
    );
    let keys = groups
        .iter()
        .flat_map(|(_, entries)| entries.iter())
        .map(|(k, _)| text_width(k))
        .max()
        .unwrap_or(0)
        + 2;
    // Groups flow into columns and start a new column rather than split.
    let first = 5;
    let height = h.saturating_sub(first + 2).max(1);
    let mut cells: Vec<(usize, usize, &str, &str)> = vec![];
    let (mut col, mut row) = (0, 0);
    for (title, entries) in groups {
        if row > 0 && row + 1 + entries.len() > height {
            (col, row) = (col + 1, 0)
        } else if row > 0 {
            row += 1
        }
        for (key, what) in std::iter::once(&(*title, "")).chain(entries.iter()) {
            if row == height {
                (col, row) = (col + 1, 0)
            }
            cells.push((col, row, key, what));
            row += 1;
        }
    }
    let columns = col + 1;
    let width = (w.saturating_sub(4) / columns).max(keys + 8);
    for (col, row, key, what) in cells {
        let (x, y) = (3 + col * width, first + row);
        if x + keys >= w {
            break;
        }
        let room = width.min(w - x).saturating_sub(keys + 1);
        if what.is_empty() {
            field(&mut f, y, x, keys + room, key, CANVAS, MUTED);
        } else {
            field(&mut f, y, x, keys, key, CANVAS, LILAC);
            field(
                &mut f,
                y,
                x + keys,
                room,
                &super::screen::short(what, room),
                CANVAS,
                FG,
            );
        }
    }
    let close = hints(&[("Any key", "Go back")]);
    field(
        &mut f,
        h.saturating_sub(1).max(1),
        3,
        w.saturating_sub(5),
        &close,
        CANVAS,
        MUTED,
    );
    terminal::output(&f)
}
