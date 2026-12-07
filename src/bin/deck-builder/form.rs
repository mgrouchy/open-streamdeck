use super::{
    graphics,
    terminal::{self, Event, Terminal},
    theme::{
        CANVAS, FG, FOCUS, MINT, PANEL, ROSE, at, button_at, button_row, cells, clipped, field, row,
    },
};
use std::io;

struct Draft {
    lines: Vec<Vec<char>>,
    y: usize,
    x: usize,
}
impl Draft {
    fn new(lines: Vec<String>) -> Self {
        let mut lines: Vec<Vec<_>> = lines.into_iter().map(|s| s.chars().collect()).collect();
        if lines.is_empty() {
            lines.push(vec![])
        }
        let x = lines[0].len();
        Self { lines, y: 0, x }
    }
    fn edit(&mut self, event: Event) {
        let count = self.lines.len();
        let line = &mut self.lines[self.y];
        match event {
            Event::Char(c) if !c.is_control() => {
                line.insert(self.x, c);
                self.x += 1
            }
            Event::ClearLine => {
                line.clear();
                self.x = 0
            }
            Event::Backspace if self.x > 0 => {
                self.x -= 1;
                line.remove(self.x);
            }
            Event::Backspace if self.y > 0 => {
                let tail = self.lines.remove(self.y);
                self.y -= 1;
                self.x = self.lines[self.y].len();
                self.lines[self.y].extend(tail)
            }
            Event::Delete if self.x < line.len() => {
                line.remove(self.x);
            }
            Event::Delete if self.y + 1 < count => {
                let tail = self.lines.remove(self.y + 1);
                self.lines[self.y].extend(tail)
            }
            Event::Enter => {
                let tail = line.split_off(self.x);
                self.y += 1;
                self.lines.insert(self.y, tail);
                self.x = 0
            }
            Event::Home => self.x = 0,
            Event::End => self.x = line.len(),
            Event::Left => self.x = self.x.saturating_sub(1),
            Event::Right => self.x = (self.x + 1).min(line.len()),
            Event::Up => self.y = self.y.saturating_sub(1),
            Event::Down => self.y = (self.y + 1).min(self.lines.len() - 1),
            _ => (),
        };
        self.x = self.x.min(self.lines[self.y].len())
    }
    // First visible char of the cursor line in `cols` cells, and the cursor's cell offset from it.
    fn scroll(&self, cols: usize) -> (usize, usize) {
        let line = &self.lines[self.y];
        let width = |i: usize| cells(line[i], line.get(i + 1).copied());
        let (mut left, mut used) = (self.x, 0);
        while left > 0 && used + width(left - 1) < cols {
            left -= 1;
            used += width(left);
        }
        (left, used)
    }
    fn click(&mut self, y: usize, left: usize, col: usize) {
        let line = &self.lines[y];
        let mut used = 0;
        self.y = y;
        self.x = (left..line.len())
            .find(|&i| {
                used += cells(line[i], line.get(i + 1).copied());
                used > col
            })
            .unwrap_or(line.len())
    }
    // Pasted text never confirms a form; only the multi-line editor keeps its newlines.
    fn paste(&mut self, text: &str, multi: bool) {
        for c in text.replace("\r\n", "\n").chars() {
            self.edit(match c {
                '\r' | '\n' if multi => Event::Enter,
                c => Event::Char(c),
            })
        }
    }
}

const CONTROLS: &[(char, &str)] = &[('s', "Save ^S"), ('c', "Cancel Esc")];
// Six terminal rows below the deck; the selected key stays visible during edits.
// `submit` turns the lines into the result, or an error that keeps the form open with
// its text intact. None when cancelled.
pub fn input<T>(
    t: &mut Terminal,
    title: &str,
    initial: Vec<String>,
    multi: bool,
    background: impl Fn() -> io::Result<()>,
    mut submit: impl FnMut(&[String]) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let mut draft = Draft::new(initial);
    let mut error = String::new();
    loop {
        let (h, w) = terminal::size();
        let top = h.saturating_sub(5).max(1);
        let count = if multi { 3 } else { 1 };
        let first = (draft.y + 1).saturating_sub(count);
        let cols = w.saturating_sub(5).max(1);
        let (left, cursor) = draft.scroll(cols);
        let mut frame = String::new();
        at(&mut frame, top, 1);
        frame.push_str("\x1b[J");
        field(
            &mut frame,
            top,
            1,
            w.saturating_sub(1),
            &format!("  {title}"),
            PANEL,
            MINT,
        );
        for (i, line) in draft.lines.iter().enumerate().skip(first).take(count) {
            let skip = if i == draft.y { left } else { 0 };
            let text: String = line[skip..].iter().collect();
            field(
                &mut frame,
                top + 1 + i - first,
                1,
                w.saturating_sub(1),
                &format!("{:02}: {}", i + 1, clipped(&text, cols)),
                if i == draft.y { FOCUS } else { PANEL },
                FG,
            );
        }
        let controls = top + 1 + count;
        button_row(&mut frame, controls, w, CONTROLS, Some('s'));
        row(
            &mut frame,
            controls + 1,
            w,
            if !error.is_empty() {
                &error
            } else if multi {
                "Enter: split line | arrows: edit | Ctrl-U: clear line"
            } else {
                "Enter: save | Ctrl-U: clear line"
            },
        );
        if !error.is_empty() {
            field(
                &mut frame,
                controls + 1,
                1,
                w.saturating_sub(1),
                &error,
                CANVAS,
                ROSE,
            )
        }
        at(&mut frame, top + 1 + draft.y - first, 5 + cursor);
        frame.push_str("\x1b[?25h");
        terminal::output(&frame)?;
        let mut event = t.event()?;
        if let Event::Click(x, y) = event {
            if y == controls {
                event = match button_at(CONTROLS, w, x) {
                    Some('s') => Event::Save,
                    Some('c') => Event::Esc,
                    _ => Event::Other,
                }
            } else if y > top && y <= top + count {
                let i = first + y - top - 1;
                if i < draft.lines.len() {
                    draft.click(i, if i == draft.y { left } else { 0 }, x.saturating_sub(5))
                }
            }
        }
        match event {
            Event::Esc | Event::Interrupt => {
                terminal::output("\x1b[?25l")?;
                return Ok(None);
            }
            Event::Resize => background()?,
            Event::Redraw => {
                graphics::forget();
                background()?
            }
            // The release of a click, or motion with a button held, changes nothing.
            Event::Release(..) | Event::Drag(..) => (),
            Event::Paste(text) => {
                error.clear();
                draft.paste(&text, multi)
            }
            Event::Save | Event::Enter if event == Event::Save || !multi => {
                let values: Vec<String> = draft.lines.iter().map(|s| s.iter().collect()).collect();
                match submit(&values) {
                    Ok(done) => {
                        terminal::output("\x1b[?25l")?;
                        return Ok(Some(done));
                    }
                    Err(e) => error = e.to_string(),
                }
            }
            other => {
                if other != Event::Other {
                    error.clear()
                }
                draft.edit(other)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(draft: &Draft) -> Vec<String> {
        draft.lines.iter().map(|l| l.iter().collect()).collect()
    }

    #[test]
    fn pasted_newlines_split_only_multi_line_drafts() {
        let mut single = Draft::new(vec!["x".into()]);
        single.paste("run\r\n", false);
        assert_eq!(text(&single), ["xrun"]);
        let mut multi = Draft::new(vec!["/bin/echo".into()]);
        multi.paste("\ra\r\nb\tc\n", true);
        assert_eq!(text(&multi), ["/bin/echo", "a", "bc", ""]);
    }

    #[test]
    fn cursor_scroll_and_clicks_count_terminal_cells() {
        let mut draft = Draft::new(vec!["日本語abc".into()]);
        assert_eq!(draft.scroll(5), (3, 3));
        assert_eq!(draft.scroll(20), (0, 9));
        draft.click(0, 0, 1);
        assert_eq!((draft.x, draft.scroll(20)), (0, (0, 0)));
        draft.click(0, 0, 2);
        assert_eq!((draft.x, draft.scroll(20)), (1, (0, 2)));
        draft.click(0, 3, 1);
        assert_eq!(draft.x, 4);
        draft.click(0, 0, 99);
        assert_eq!(draft.x, 6);
        let mut hearts = Draft::new(vec!["❤\u{FE0F}⚡x".into()]);
        assert_eq!(hearts.scroll(20), (0, 5));
        hearts.click(0, 0, 3);
        assert_eq!(hearts.x, 2);
        let mut emoji = Draft::new(vec!["a🎵e\u{301}x".into()]);
        emoji.click(0, 0, 2);
        assert_eq!(emoji.x, 1);
        emoji.click(0, 0, 4);
        assert_eq!((emoji.x, emoji.scroll(20)), (4, (0, 4)));
    }
}
