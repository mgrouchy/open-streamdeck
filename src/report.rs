use crate::layout::KEYS;
use std::fmt::{Display, Write as _};

// One key row of an import report, such as
// `04 [3,0] mapped: com.elgato.applemusic.next | static icon`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row<'a> {
    pub slot: usize,
    // The Elgato "x,y" position.
    pub position: &'a str,
    // layout::MAPPED or layout::UNSUPPORTED.
    pub status: &'a str,
    // The Elgato action id. write_row escapes it; rows returns it as written.
    pub id: &'a str,
}

const LAUNCHES: &str = "; key launches ";
const SYNC: &str = "Sync:";

impl<'a> Row<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let (slot, rest) = line.split_once(" [")?;
        if slot.len() != 2 || !slot.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let slot = slot.parse().ok().filter(|n| (1..=KEYS).contains(n))?;
        let (position, rest) = rest.split_once("] ")?;
        let (status, rest) = rest.split_once(": ")?;
        let (entry, _art) = rest.rsplit_once(" | ")?;
        // The target is quoted, and an escaped id holds no bare quote.
        let id = entry
            .match_indices(LAUNCHES)
            .find(|(i, _)| entry[i + LAUNCHES.len()..].starts_with('"'))
            .map_or(entry, |(i, _)| &entry[..i]);
        Some(Self {
            slot,
            position,
            status,
            id,
        })
    }
}

fn header(line: &str) -> Option<Option<&str>> {
    let page = line.strip_prefix("Page ")?;
    Some(page.split_once(" -> ").map(|(_, layout)| layout))
}

fn sections(text: &str) -> impl Iterator<Item = &str> {
    text.lines().take_while(|line| *line != SYNC)
}

// The layouts the report has a page for: "." or a child directory name.
pub fn pages(text: &str) -> impl Iterator<Item = &str> {
    sections(text).filter_map(|line| header(line).flatten())
}

// Every key row with the layout its page header names. The sync notes are not rows.
pub fn rows(text: &str) -> impl Iterator<Item = (&str, Row<'_>)> {
    let mut layout = None;
    sections(text).filter_map(move |line| {
        if let Some(name) = header(line) {
            layout = name;
            return None;
        }
        Some((layout?, Row::parse(line)?))
    })
}

// `launches` is the path or URL an Open or Website key launches; `art` says how its
// icon was made.
pub fn write_row(out: &mut String, row: &Row, launches: Option<&str>, art: impl Display) {
    let Row {
        slot,
        position,
        status,
        id,
    } = row;
    write!(
        out,
        "{slot:02} [{position}] {status}: {}",
        id.escape_debug()
    )
    .unwrap();
    if let Some(target) = launches {
        write!(out, "{LAUNCHES}{target:?}").unwrap();
    }
    writeln!(out, " | {art}").unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{MAPPED, UNSUPPORTED};

    fn row<'a>(slot: usize, position: &'a str, status: &'a str, id: &'a str) -> Row<'a> {
        Row {
            slot,
            position,
            status,
            id,
        }
    }

    #[test]
    fn rows_read_back_what_write_row_writes() {
        let mut text = String::from("Intro line\n\nPage 1 -> page-01\n");
        write_row(
            &mut text,
            &row(1, "0,0", UNSUPPORTED, "plugin.a"),
            None,
            "blank icon",
        );
        text.push_str("Skipped invalid position \"9,9\"\n\nPage 2 -> .\n");
        let launch = "/Applications/A | B.app";
        let open = row(9, "3,1", MAPPED, "com.elgato.streamdeck.system.open");
        write_row(&mut text, &open, Some(launch), "static icon");
        let odd = row(15, "4,2", UNSUPPORTED, "x] y: z | w; key launches \"v\"");
        let note = " (no verified native mapping)";
        write_row(&mut text, &odd, None, format_args!("blank icon{note}"));
        text.push_str("\nSummary: 1 mapped, 2 inactive across 2 layouts.\n");
        assert!(text.contains(
            "09 [3,1] mapped: com.elgato.streamdeck.system.open; key launches \"/Applications/A | B.app\" | static icon\n"
        ));
        assert!(text.contains(
            "15 [4,2] UNSUPPORTED (inactive): x] y: z | w; key launches \\\"v\\\" | blank icon (no verified native mapping)\n"
        ));
        let parsed: Vec<_> = rows(&text).collect();
        assert_eq!(
            parsed,
            [
                ("page-01", row(1, "0,0", UNSUPPORTED, "plugin.a")),
                (".", open),
                (
                    ".",
                    row(
                        15,
                        "4,2",
                        UNSUPPORTED,
                        "x] y: z | w; key launches \\\"v\\\""
                    )
                ),
            ]
        );
        assert_eq!(pages(&text).collect::<Vec<_>>(), ["page-01", "."]);
    }

    #[test]
    fn ids_are_returned_as_written() {
        let mut text = String::from("Page 1 -> .\n");
        write_row(
            &mut text,
            &row(2, "1,0", UNSUPPORTED, "a\nb\"c"),
            None,
            "blank icon",
        );
        assert_eq!(
            text,
            "Page 1 -> .\n02 [1,0] UNSUPPORTED (inactive): a\\nb\\\"c | blank icon\n"
        );
        assert_eq!(rows(&text).next().unwrap().1.id, "a\\nb\\\"c");
    }

    #[test]
    fn only_well_formed_rows_under_a_page_count() {
        let text = "\
01 [0,0] mapped: before.any.page | blank icon
Page 1 -> .
01 [0,0] mapped: kept | blank icon
1 [0,0] mapped: short.slot | blank icon
001 [0,0] mapped: long.slot | blank icon
00 [0,0] mapped: zero | blank icon
16 [0,0] mapped: sixteen | blank icon
+1 [0,0] mapped: signed | blank icon
02 [1,0] mapped: no.art
03 [2,0] mapped no.status | blank icon
04 [3,0 mapped: no.bracket | blank icon
Page 2
05 [4,0] mapped: no.layout | blank icon
Page 3 -> folder-01
06 [0,1] mapped: in.folder | blank icon

Sync:
07 [1,1] mapped: after.sync | blank icon
Page 4 -> page-04
";
        let parsed: Vec<_> = rows(text)
            .map(|(layout, row)| (layout, row.slot, row.id))
            .collect();
        assert_eq!(parsed, [(".", 1, "kept"), ("folder-01", 6, "in.folder")]);
        assert_eq!(pages(text).collect::<Vec<_>>(), [".", "folder-01"]);
    }
}
