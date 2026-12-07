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
}
