//! Finds a blank part of the screen for text.

/// Points per sample. Small enough that thin text still shows up.
pub const CELL: i32 = 2;
/// The open notch reaches this far down. It is left out of captures, so it would look blank.
pub const NOTCH: i32 = 170;
/// Left, top, right and bottom.
pub type Bounds = (i32, i32, i32, i32);
/// Clear space between a note and its item or other notes.
const GAP: i32 = 14 / CELL;
/// Clear space kept around the text.
const PAD: usize = (8 / CELL) as usize;
/// Covered detail that is too little to matter, such as a faint line. One short word is several times this.
const TRACE: i64 = 300;

/// A position in samples, and how much content the text would cover there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub covered: i64,
}

impl Area {
    pub fn is_blank(&self) -> bool {
        self.covered <= TRACE
    }

    /// Whether moving here is worth it for text already at `now`.
    pub fn beats(&self, now: &Area) -> bool {
        !now.is_blank() && self.covered * 3 < now.covered * 2
    }
}

/// Fills an area with hard edges, so that it counts as full of content.
pub fn block(bgra: &mut [u8], cols: usize, rows: usize, (l, t, r, b): Bounds) {
    let within = |v: i32, most: usize| v.clamp(0, most as i32) as usize;
    for y in within(t, rows)..within(b, rows) {
        for x in within(l, cols)..within(r, cols) {
            let shade = if (x + y) % 2 == 0 { 0 } else { 255 };
            bgra[(y * cols + x) * 4..][..3].fill(shade);
        }
    }
}

/// The closest points of two areas that do not overlap.
pub fn link(from: Bounds, to: Bounds) -> ((i32, i32), (i32, i32)) {
    let nearest = |a: (i32, i32), b: (i32, i32)| {
        if a.1 < b.0 {
            (a.1, b.0)
        } else if b.1 < a.0 {
            (a.0, b.1)
        } else {
            let shared = (a.0.max(b.0) + a.1.min(b.1)) / 2;
            (shared, shared)
        }
    };
    let (x0, x1) = nearest((from.0, from.2), (to.0, to.2));
    let (y0, y1) = nearest((from.1, from.3), (to.1, to.3));
    ((x0, y0), (x1, y1))
}

/// How far a note is from being clearly about its item: level beside it is best, then in line above or
/// below it. Off a corner it could belong to something else.
fn misaligned(own: Bounds, target: Bounds) -> i64 {
    let beside = (own.1 + own.3 - target.1 - target.3).abs() / 2;
    let in_line = (own.0 - target.0).abs().min((own.0 + own.2 - target.0 - target.2).abs() / 2);
    let shares = |a: (i32, i32), b: (i32, i32)| a.1.min(b.1) - a.0.max(b.0) > 4;
    i64::from(if shares((own.1, own.3), (target.1, target.3)) {
        beside
    } else if shares((own.0, own.2), (target.0, target.2)) {
        in_line + 6
    } else {
        beside + 60
    })
}

pub(crate) fn touches(a: Bounds, b: Bounds, gap: i32) -> bool {
    a.0 < b.2 + gap && b.0 < a.2 + gap && a.1 < b.3 + gap && b.1 < a.3 + gap
}

pub struct ScreenMap {
    cols: usize,
    rows: usize,
    /// Totals above and left of each sample, so any area costs four lookups.
    detail: Vec<i64>,
}

impl ScreenMap {
    pub fn new(bgra: &[u8], cols: usize, rows: usize) -> Option<Self> {
        if cols == 0 || rows == 0 || bgra.len() < cols * rows * 4 {
            return None;
        }
        let luma_at = |x: usize, y: usize| {
            let p = &bgra[(y * cols + x) * 4..][..3];
            (i64::from(p[0]) + 6 * i64::from(p[1]) + 3 * i64::from(p[2])) / 10
        };
        let stride = cols + 1;
        let mut detail = vec![0; stride * (rows + 1)];
        for y in 0..rows {
            let mut edges = 0;
            for x in 0..cols {
                let here = luma_at(x, y);
                let across = (here - luma_at((x + 1).min(cols - 1), y)).abs();
                let down = (here - luma_at(x, (y + 1).min(rows - 1))).abs();
                // Soft gradients count as blank, and one hard edge counts no more than text.
                edges += (across + down - 8).clamp(0, 60);
                let at = (y + 1) * stride + x + 1;
                detail[at] = detail[at - stride] + edges;
            }
        }
        Some(Self { cols, rows, detail })
    }

    fn sum(&self, of: &[i64], x: usize, y: usize, w: usize, h: usize) -> i64 {
        let at = |x: usize, y: usize| of[y * (self.cols + 1) + x];
        at(x + w, y + h) - at(x, y + h) - at(x + w, y) + at(x, y)
    }

    /// What text of this size would cover at a position. `None` if it doesn't fit on the screen.
    pub fn at(&self, x: usize, y: usize, w: usize, h: usize) -> Option<Area> {
        if x + w > self.cols || y + h > self.rows {
            return None;
        }
        let (left, top) = (x.saturating_sub(PAD), y.saturating_sub(PAD));
        let (right, bottom) = ((x + w + PAD).min(self.cols), (y + h + PAD).min(self.rows));
        Some(Area { x, y, covered: self.sum(&self.detail, left, top, right - left, bottom - top) })
    }

    /// The place at the side of the screen that covers the least. Upper right is preferred, because
    /// pages start reading at the left. All sizes are in samples.
    pub fn side(&self, w: usize, h: usize, margin: usize, head: usize) -> Option<Area> {
        let right = self.cols.checked_sub(w + margin)?;
        let low = self.rows.checked_sub(h + margin)?;
        let high = head.min(low);
        let mut best: Option<Area> = None;
        for (x, y) in [(right, high), (right, low), (right, (high + low) / 2), (margin, low), (margin, high), (margin, (high + low) / 2)] {
            if let Some(area) = self.at(x, y, w, h) && best.is_none_or(|b| area.beats(&b)) {
                best = Some(area);
            }
        }
        best
    }

    /// The best place beside `target`: covering nothing matters most, then being close and level with
    /// it, then an arrow that crosses nothing. All sizes are in samples.
    pub fn near(&self, target: Bounds, w: usize, h: usize, taken: &[Bounds]) -> Option<Area> {
        let edge = GAP as usize;
        if self.cols < w + edge * 2 || self.rows < h + edge * 2 {
            return None;
        }
        let mut best: Option<(i64, Area)> = None;
        for y in (edge..=self.rows - h - edge).step_by(4) {
            for x in (edge..=self.cols - w - edge).step_by(4) {
                let own = (x as i32, y as i32, (x + w) as i32, (y + h) as i32);
                if touches(own, target, GAP) || taken.iter().any(|t| touches(own, *t, GAP)) {
                    continue;
                }
                let (from, to) = link(own, target);
                let far = ((to.0 - from.0) as f32).hypot((to.1 - from.1) as f32) as i64;
                let level = misaligned(own, target);
                let limit = best.map_or(i64::MAX, |b| b.0);
                let mut cost = far * 2 + level;
                if cost >= limit {
                    continue;
                }
                let Some(area) = self.at(x, y, w, h) else { continue };
                if !area.is_blank() {
                    cost += 400 + area.covered / 50;
                }
                if cost >= limit {
                    continue;
                }
                cost += self.crossed(from, to, taken);
                if cost < limit {
                    best = Some((cost, area));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// The best place on the whole screen, never on `off`: a blank one close to `from`, else one that
    /// covers about as little as any place does. All sizes are in samples.
    pub fn clear(&self, from: Bounds, w: usize, h: usize, off: &[Bounds]) -> Option<Area> {
        let edge = GAP as usize;
        if self.cols < w + edge * 2 || self.rows < h + edge * 2 {
            return None;
        }
        let mut places = Vec::new();
        for y in (edge..=self.rows - h - edge).step_by(4) {
            for x in (edge..=self.cols - w - edge).step_by(4) {
                let own = (x as i32, y as i32, (x + w) as i32, (y + h) as i32);
                if off.iter().any(|t| touches(own, *t, GAP)) {
                    continue;
                }
                let Some(area) = self.at(x, y, w, h) else { continue };
                let (a, b) = link(own, from);
                let far = ((b.0 - a.0) as f32).hypot((b.1 - a.1) as f32) as i64;
                places.push((far * 2 + misaligned(own, from), area));
            }
        }
        let least = places.iter().map(|p| p.1.covered).min()?;
        let enough = if least <= TRACE { TRACE } else { least + least / 4 };
        places.into_iter().filter(|p| p.1.covered <= enough).min_by_key(|p| p.0).map(|p| p.1)
    }

    /// How much an arrow between two points would cross.
    fn crossed(&self, from: (i32, i32), to: (i32, i32), taken: &[Bounds]) -> i64 {
        let (dx, dy) = ((to.0 - from.0) as f32, (to.1 - from.1) as f32);
        let steps = (dx.hypot(dy) / 4.) as i32;
        let mut cost = 0;
        for i in 1..steps {
            let part = i as f32 / steps as f32;
            let (x, y) = (from.0 + (dx * part) as i32, from.1 + (dy * part) as i32);
            if taken.iter().any(|t| touches((x, y, x + 1, y + 1), *t, 0)) {
                cost += 60;
            }
            let (left, top) = ((x - 2).max(0) as usize, (y - 2).max(0) as usize);
            if left + 5 <= self.cols && top + 5 <= self.rows {
                cost += self.sum(&self.detail, left, top, 5, 5) / 40;
            }
        }
        cost
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const COLS: usize = 400;
    const ROWS: usize = 300;

    /// A plain screen with text-like marks wherever `text` is true.
    fn screen(base: u8, ink: u8, text: impl Fn(usize, usize) -> bool) -> ScreenMap {
        let mut bgra = vec![base; COLS * ROWS * 4];
        for y in 0..ROWS {
            for x in 0..COLS {
                if text(x, y) && x % 3 == 0 && y % 8 < 4 { bgra[(y * COLS + x) * 4..][..3].fill(ink); }
            }
        }
        ScreenMap::new(&bgra, COLS, ROWS).unwrap()
    }

    #[test]
    fn an_answer_goes_at_the_side_and_never_in_the_middle() {
        let map = screen(20, 0, |_, _| false);
        let area = map.side(100, 60, 10, 40).unwrap();
        assert_eq!((area.x, area.y), (290, 40), "upper right of a plain screen");
        assert!(map.side(395, 60, 10, 40).is_none() && map.at(350, 0, 100, 40).is_none());
        assert!(ScreenMap::new(&[0; 10], COLS, ROWS).is_none());
        // Faint text at the upper right moves it down, and text all along the right moves it left.
        let map = screen(20, 60, |x, y| x > 200 && y < 150);
        assert_eq!(map.side(100, 60, 10, 40).map(|a| (a.x, a.y)), Some((290, 230)));
        let map = screen(20, 60, |x, _| x > 200);
        assert_eq!(map.side(100, 60, 10, 40).unwrap().x, 10);
        // On a full page every side is as bad, so it stays at the usual one.
        let map = screen(20, 60, |_, _| true);
        assert_eq!(map.side(100, 60, 10, 40).unwrap().x, 290);
        // A tall card still fits.
        assert_eq!(map.side(100, 280, 10, 40).unwrap().y, 10);
    }

    #[test]
    fn a_note_goes_level_beside_its_item() {
        let map = screen(250, 0, |x, y| x < 80 && y > 60);
        let target = (10, 100, 80, 112);
        let area = map.near(target, 100, 20, &[]).unwrap();
        assert!(area.is_blank() && area.x >= 80 && area.x < 110, "{area:?}");
        assert!((area.y as i32 + 10 - 106).abs() <= 4, "{area:?}");
        // The next note does not go on top of the first one.
        let first = (area.x as i32, area.y as i32, area.x as i32 + 100, area.y as i32 + 20);
        let second = map.near((10, 116, 80, 128), 100, 20, &[first]).unwrap();
        let second = (second.x as i32, second.y as i32, second.x as i32 + 100, second.y as i32 + 20);
        assert!(!touches(first, second, 1), "{first:?} {second:?}");
    }

    #[test]
    fn a_note_works_in_a_corner_and_on_a_full_page() {
        let blank = screen(250, 0, |_, _| false);
        for target in [(0, 0, 20, 10), (380, 290, 400, 300)] {
            let area = blank.near(target, 100, 20, &[]).unwrap();
            assert!(area.x + 100 <= COLS && area.y + 20 <= ROWS);
        }
        let full = screen(250, 0, |_, _| true);
        assert!(full.near((100, 100, 140, 110), 100, 20, &[]).is_some());
        assert!(full.near((0, 0, 400, 300), 100, 20, &[]).is_none());
    }

    #[test]
    fn a_note_between_two_items_is_in_line_with_its_own() {
        // Two cards side by side, and another item level with the space left of them.
        let map = screen(250, 0, |x, y| (80..160).contains(&y) && ((0..90).contains(&x) || (120..200).contains(&x) || (230..310).contains(&x)));
        let target = (230, 80, 310, 160);
        let area = map.near(target, 60, 20, &[(310, 0, 400, 300)]).unwrap();
        assert!(area.is_blank() && area.x as i32 + 4 >= target.0 && (area.x as i32) < target.2 - 4, "{area:?}");
    }

    #[test]
    fn a_blocked_area_is_avoided() {
        let mut bgra = vec![250; COLS * ROWS * 4];
        block(&mut bgra, COLS, ROWS, (-20, 0, 300, 900));
        let map = ScreenMap::new(&bgra, COLS, ROWS).unwrap();
        assert!(!map.at(100, 100, 50, 20).unwrap().is_blank());
        assert!(map.at(320, 100, 50, 20).unwrap().is_blank());
        assert_eq!(link((0, 0, 10, 10), (30, 2, 40, 6)), ((10, 4), (30, 4)));
    }
}
