use super::{
    help,
    model::Key,
    picker::{Layout, List, TOP, filter_hint},
    screen::{frame, short},
    terminal::{self, Event, Terminal},
    theme::*,
};
use std::{env, io, process::Command};

pub const SHORTCUTS: &str = "/usr/bin/shortcuts";
const BUTTONS: &[(char, &str)] = &[('/', "/ Filter"), ('?', "? Help"), ('q', "q Back")];

pub fn action(name: &str) -> Vec<String> {
    vec![SHORTCUTS.into(), "run".into(), name.into()]
}

pub fn name(args: &[String]) -> Option<&str> {
    match args {
        [exe, run, name] if exe == SHORTCUTS && run == "run" => Some(name),
        _ => None,
    }
}

fn parse(stdout: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

// Asked only when the chooser opens. DECK_BUILDER_SHORTCUTS names a stand-in lister for tests.
pub fn list() -> io::Result<Vec<String>> {
    let exe = env::var_os("DECK_BUILDER_SHORTCUTS").unwrap_or_else(|| SHORTCUTS.into());
    let out = Command::new(exe).arg("list").output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let first = stderr.lines().find(|l| !l.trim().is_empty());
        return Err(io::Error::other(
            first.unwrap_or("shortcuts list failed").to_owned(),
        ));
    }
    Ok(parse(&out.stdout))
}

pub struct Chooser {
    names: Vec<String>,
    key: usize,
    current: Option<String>,
    replaces: Option<String>,
    list: List,
}

impl Chooser {
    pub fn new(names: Vec<String>, key: &Key, n: usize) -> Self {
        let current = name(&key.args).map(str::to_owned);
        let cursor = names
            .iter()
            .position(|s| Some(s) == current.as_ref())
            .unwrap_or(0);
        Self {
            names,
            key: n,
            replaces: (!key.args.is_empty()).then(|| key.caption()),
            current,
            list: List::at(cursor),
        }
    }

    fn visible(&self) -> Vec<usize> {
        (0..self.names.len())
            .filter(|&i| self.list.matches(&self.names[i]))
            .collect()
    }

    pub fn choose(mut self, t: &mut Terminal) -> io::Result<Option<String>> {
        loop {
            let visible = self.visible();
            let l = Layout::new();
            let start = self.list.settle(&visible, l.per, |_| None);
            self.draw(&l, &visible, start)?;
            let mut event = t.event()?;
            if let Event::Click(x, y) = event {
                if y == l.dock() {
                    event = match button_at(BUTTONS, l.w, x) {
                        Some('q') => return Ok(None),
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
                Event::Enter => return Ok(Some(self.names.swap_remove(self.list.cursor))),
                Event::Esc => return Ok(None),
                Event::Char('?') => {
                    let groups = [("KEYBOARD", help::LIST_KEYS), ("MOUSE", help::LIST_MOUSE)];
                    help::show(t, "Shortcuts", &groups)?
                }
                _ => (),
            }
        }
    }

    fn draw(&self, l: &Layout, visible: &[usize], start: usize) -> io::Result<()> {
        let mut f = frame();
        header(&mut f, l.w, "Shortcuts");
        let title = format!("Run Shortcut on key {:02}", self.key);
        let shown = (start, visible.len(), self.names.len());
        self.list.heading(&mut f, l, &title, shown, "shortcut");
        field(
            &mut f,
            4,
            3,
            l.w.saturating_sub(5),
            "From the Shortcuts app. Choosing saves the key; it does not run the shortcut.",
            CANVAS,
            MUTED,
        );
        if visible.is_empty() {
            let text = format!(
                "No shortcuts match “{}”. Esc clears the filter.",
                self.list.query
            );
            field(&mut f, TOP, 3, l.w.saturating_sub(5), &text, CANVAS, MUTED)
        }
        for (row, &i) in visible.iter().enumerate().skip(start).take(l.per) {
            let y = TOP + row - start;
            let bg = self.list.bar(&mut f, l, y, i);
            let name = &self.names[i];
            let mut room = l.list.saturating_sub(3);
            if self.current.as_ref() == Some(name) && l.list >= 30 {
                room -= 11;
                field(&mut f, y, 3 + l.list - 11, 9, "● current", bg, MINT);
            }
            let fg = if i == self.list.cursor { TITLE } else { FG };
            field(&mut f, y, 5, room, &short(name, room), bg, fg)
        }
        if let Some(x) = l.preview
            && visible.contains(&self.list.cursor)
        {
            self.preview(&mut f, l, x)
        }
        let hint = if self.list.filtering {
            filter_hint("Choose")
        } else {
            hints(&[
                ("↑ ↓", "Select"),
                ("↵", "Choose"),
                ("/", "Filter"),
                ("?", "Help"),
                ("Esc", "Back to editor"),
            ])
        };
        field(
            &mut f,
            l.hint(),
            3,
            l.w.saturating_sub(5),
            &hint,
            CANVAS,
            MUTED,
        );
        button_row(&mut f, l.dock(), l.w, BUTTONS);
        terminal::output(&f)
    }

    fn preview(&self, f: &mut String, l: &Layout, x: usize) {
        let name = &self.names[self.list.cursor];
        let w = l.w.saturating_sub(x + 2);
        let mut lines = vec![
            (name.as_str(), TITLE),
            ("Shortcut", MUTED),
            ("", FG),
            ("ACTION", MUTED),
            (SHORTCUTS, FG),
            ("run", FG),
            (name, FG),
            ("", FG),
        ];
        let current = format!("● Already on key {:02}", self.key);
        if self.current.as_ref() == Some(name) {
            lines.push((&current, MINT))
        } else if let Some(old) = &self.replaces {
            lines.extend([("REPLACES", MUTED), (old.as_str(), FG)])
        }
        for (r, (text, color)) in lines.into_iter().enumerate() {
            if TOP + r < l.hint().saturating_sub(1) {
                field(f, TOP + r, x, w, &short(text, w), CANVAS, color)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound(args: &[&str]) -> Key {
        let mut key = Key::default();
        key.args = args.iter().map(|&s| s.to_owned()).collect();
        key
    }

    #[test]
    fn parses_one_name_per_line_and_keeps_spaces_and_emoji() {
        let out = "Movie time\r\n\n🎬 Night · 映画\n  \n Lights off \n".as_bytes();
        assert_eq!(
            parse(out),
            ["Movie time", "🎬 Night · 映画", " Lights off "]
        );
        assert!(parse(b"").is_empty() && parse(b"\n\n").is_empty());
    }

    #[test]
    fn preselects_the_bound_shortcut() {
        let names = || vec!["Focus".to_owned(), "Movie time".into(), "Lights".into()];
        let key = bound(&[SHORTCUTS, "run", "Movie time"]);
        assert_eq!(Chooser::new(names(), &key, 3).list.cursor, 1);
        let gone = Chooser::new(names(), &bound(&[SHORTCUTS, "run", "Gone"]), 3);
        assert_eq!(
            (gone.list.cursor, gone.replaces.as_deref()),
            (0, Some("Shortcut: Gone"))
        );
        let app = Chooser::new(names(), &bound(&["/usr/bin/open", "-a", "Finder"]), 3);
        assert_eq!(
            (app.list.cursor, app.replaces.as_deref()),
            (0, Some("Finder"))
        );
        assert_eq!(name(&bound(&[SHORTCUTS, "list"]).args), None);
        assert_eq!(name(&bound(&[SHORTCUTS, "run", "a", "b"]).args), None);
    }

    #[test]
    fn saves_the_three_line_action_and_reads_it_back() {
        let dir = env::temp_dir().join(format!("deck-shortcut-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut key = Key::default();
        let saved = key.save_action(&dir, 4, action("🎬 Movie time"));
        let text = std::fs::read_to_string(dir.join("04.action"));
        let keys = super::super::model::load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        saved.unwrap();
        assert_eq!(text.unwrap(), "/usr/bin/shortcuts\nrun\n🎬 Movie time\n");
        let keys = keys.unwrap();
        assert_eq!(name(&keys[3].args), Some("🎬 Movie time"));
        assert_eq!(keys[3].caption(), "Shortcut: 🎬 Movie time");
    }
}
