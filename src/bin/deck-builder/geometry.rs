use super::terminal;
use open_streamdeck::layout::{COLS, ROWS, SIDE};

pub struct Geometry {
    pub w: usize,
    pub title: usize,
    pub top: usize,
    pub bottom: usize,
    pub bed_width: usize,
    pub aside: Option<usize>,
    pub slot: usize,
    pub cols: usize,
    pub rows: usize,
    pub side: usize,
    pub x: usize,
    pub y: usize,
    pub pitch_y: usize,
    pub dock: usize,
}
impl Geometry {
    pub fn new(zoom: bool) -> Self {
        let (h, w) = terminal::size();
        Self::fit(h, w, zoom)
    }
    pub fn fit(h: usize, w: usize, zoom: bool) -> Self {
        let (rows, cols) = if zoom { (1, 1) } else { (ROWS, COLS) };
        // Short windows drop the blank rows around the title to keep the keybed.
        let top = if h < 24 { 3 } else { 5 };
        let bottom = h.saturating_sub(6).min(if zoom { 50 } else { 41 });
        let room = w.saturating_sub(4);
        let aside_width = (w / 4).clamp(25, 36);
        let aside = w >= 88 && h >= 22;
        let bed_width = room.saturating_sub(if aside { aside_width + 2 } else { 0 });
        let inner = bed_width.saturating_sub(4);
        let slot = inner / cols;
        let gap = usize::from(h >= 30);
        let row_height = (bottom.saturating_sub(top + 2 + gap * (rows - 1))) / rows;
        let side = (row_height.saturating_sub(1) * 2)
            .min(slot.saturating_sub(1))
            .min(SIDE)
            & !1;
        let pitch_y = side / 2 + 1 + gap;
        let x = 5 + inner.saturating_sub(slot * cols) / 2;
        let y =
            top + 2 + bottom.saturating_sub(top + 2 + rows * (side / 2 + 1) + (rows - 1) * gap) / 2;
        Self {
            w,
            title: top - 2 + usize::from(h < 24),
            top,
            bottom,
            bed_width,
            aside: aside.then_some(3 + bed_width + 2),
            slot,
            cols,
            rows,
            side,
            x,
            y,
            pitch_y,
            dock: h.saturating_sub(1).max(1),
        }
    }
    pub fn fits(&self) -> bool {
        self.side >= 4 && self.slot >= 5
    }
    pub fn origin(&self, i: usize) -> (usize, usize) {
        (
            self.x + i % self.cols * self.slot,
            self.y + i / self.cols * self.pitch_y,
        )
    }
    pub fn hit(&self, x: usize, y: usize) -> Option<usize> {
        if !self.fits() || x < self.x || y < self.y {
            return None;
        }
        let col = (x - self.x) / self.slot;
        let row = (y - self.y) / self.pitch_y;
        let dy = (y - self.y) % self.pitch_y;
        (col < self.cols
            && row < self.rows
            && dy <= self.side / 2
            && (x - self.x) % self.slot < self.slot - 1)
            .then_some(row * self.cols + col)
    }
    // The smallest window that shows all keys, for the message shown instead.
    pub fn minimum() -> (usize, usize) {
        let rows = (1..200).find(|&h| Self::fit(h, 200, false).fits());
        let cols = (1..200).find(|&w| Self::fit(60, w, false).fits());
        (rows.unwrap_or(0), cols.unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_and_faces_use_the_same_hit_targets() {
        assert!(Geometry::fit(20, 33, false).fits() && Geometry::fit(16, 33, true).fits());
        assert!(!Geometry::fit(19, 120, false).fits() && !Geometry::fit(40, 32, false).fits());
        assert_eq!(Geometry::minimum(), (20, 33));
        for (h, w) in [(20, 70), (22, 88), (24, 80), (30, 100), (34, 96), (40, 120)] {
            for zoom in [false, true] {
                let g = Geometry::fit(h, w, zoom);
                assert!(g.fits());
                assert_eq!(g.aside.is_some(), w >= 88);
                assert!(g.title < g.top && g.bottom < g.dock - 2);
                for i in 0..g.cols * g.rows {
                    let (x, y) = g.origin(i);
                    assert_eq!(g.hit(x, y), Some(i));
                    assert_eq!(g.hit(x + g.slot - 2, y + g.side / 2), Some(i));
                    assert_eq!(g.hit(x + g.slot - 1, y), None);
                    assert!(y > g.top && y + g.side / 2 <= g.bottom);
                }
            }
        }
    }
}
