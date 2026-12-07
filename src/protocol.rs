use open_streamdeck::layout::KEYS;
const REPORT: usize = 1024;
const PAYLOAD: usize = REPORT - 8;

#[derive(Default)]
pub struct Buttons([bool; KEYS]);

impl Buttons {
    pub fn update(&mut self, report: &[u8], mut pressed: impl FnMut(usize)) {
        if !report.starts_with(&[1, 0, KEYS as u8, 0]) || report.len() < 4 + KEYS {
            return;
        }
        for (i, held) in self.0.iter_mut().enumerate() {
            let down = report[4 + i] != 0;
            if down && !*held {
                pressed(i);
            }
            *held = down;
        }
    }
}

pub fn image_reports(key: usize, jpeg: &[u8]) -> impl Iterator<Item = [u8; REPORT]> {
    let chunks = jpeg.chunks(PAYLOAD);
    let count = chunks.len();
    chunks.enumerate().map(move |(page, chunk)| {
        let mut report = [0; REPORT];
        report[..4].copy_from_slice(&[2, 7, key as u8, u8::from(page + 1 == count)]);
        report[4..6].copy_from_slice(&(chunk.len() as u16).to_le_bytes());
        report[6..8].copy_from_slice(&(page as u16).to_le_bytes());
        report[8..8 + chunk.len()].copy_from_slice(chunk);
        report
    })
}

// A plugin's stdout, cut into lines as chunks arrive.
#[derive(Default)]
pub struct Lines {
    pending: Vec<u8>,
    // The rest of an oversized line is still arriving and must be skipped.
    overflow: bool,
}

impl Lines {
    // The newest complete line in everything received so far, if a line ended in this
    // chunk. Older lines are dropped: their faces were never shown.
    pub fn push(&mut self, chunk: &[u8]) -> Option<String> {
        self.pending.extend_from_slice(chunk);
        let Some(end) = self.pending.iter().rposition(|b| *b == b'\n') else {
            // Unrelated output, such as a tool's long reply, is discarded and never
            // closes the pipe: that would kill the plugin mid-action.
            if self.pending.len() > 4096 {
                self.pending.clear();
                self.overflow = true;
            }
            return None;
        };
        let complete = &self.pending[..=end];
        let start = if std::mem::take(&mut self.overflow) {
            complete.iter().position(|b| *b == b'\n').unwrap_or(end) + 1
        } else {
            0
        };
        let line = String::from_utf8_lossy(&complete[start..])
            .lines()
            .next_back()
            .map(str::to_owned);
        self.pending.drain(..=end);
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_presses_hold_release_and_bad_reports() {
        let mut buttons = Buttons::default();
        let mut presses = vec![];
        let mut report = [0; 512];
        report[..4].copy_from_slice(&[1, 0, 15, 0]);
        report[4] = 1;
        report[18] = 1;
        for bytes in [
            &report[..],
            &report[..],
            &report[..6],
            &[0; 19],
            &report[..],
        ] {
            buttons.update(bytes, |i| presses.push(i));
        }
        report[4] = 0;
        buttons.update(&report, |i| presses.push(i));
        report[4] = 1;
        buttons.update(&report, |i| presses.push(i));
        assert_eq!(presses, [0, 14, 0]);
    }

    #[test]
    fn image_framing_including_exact_boundary() {
        let data = vec![42; PAYLOAD + 1];
        let pages: Vec<_> = image_reports(14, &data).collect();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0][..8], [2, 7, 14, 0, 248, 3, 0, 0]);
        assert!(pages[0][8..].iter().all(|&b| b == 42));
        assert_eq!(pages[1][..9], [2, 7, 14, 1, 1, 0, 1, 0, 42]);
        assert!(pages[1][9..].iter().all(|&b| b == 0));
        assert_eq!(image_reports(0, &data[..PAYLOAD]).next().unwrap()[3], 1);
    }

    #[test]
    fn lines_yield_only_the_newest_complete_line() {
        let mut lines = Lines::default();
        assert_eq!(lines.push(b"image a"), None);
        assert_eq!(
            lines.push(b".jpg\nimage b.jpg\r\nimage c").as_deref(),
            Some("image b.jpg")
        );
        assert_eq!(lines.push(b".jpg\n").as_deref(), Some("image c.jpg"));
        assert_eq!(lines.push(b"image\n\n").as_deref(), Some(""));
        assert_eq!(lines.push(b"\xffimage\n").as_deref(), Some("\u{fffd}image"));
    }

    #[test]
    fn lines_skip_the_rest_of_an_oversized_line() {
        let mut lines = Lines::default();
        assert_eq!(lines.push(&[b'x'; 4096]), None);
        assert_eq!(lines.push(b"x"), None);
        assert!(lines.pending.is_empty() && lines.overflow);
        assert_eq!(lines.push(b"still the long line\n"), None);
        assert!(!lines.overflow);
        assert_eq!(lines.push(b"image\n").as_deref(), Some("image"));
        lines.push(&[b'x'; 4097]);
        assert_eq!(
            lines.push(b"tail\nimage a.jpg\n").as_deref(),
            Some("image a.jpg")
        );
    }
}
