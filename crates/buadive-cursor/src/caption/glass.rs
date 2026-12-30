//! The card behind an answer: frosted glass that takes its colours from what is below it, dark on a dark
//! page and light on a light one.
use super::{Bounds, CELL, Color, FillRule, Paint, Pixmap, SHADOW, Stroke, TITLE, Transform, capture_without};
use tiny_skia::{FilterQuality, Pattern, PremultipliedColorU8, SpreadMode};

pub(super) const ROUND: f32 = 18.;
/// Samples that become one spot of colour.
const SPOT: usize = 8;

pub(super) struct Glass {
    /// A few large spots of colour. Drawn large they are the blur.
    spots: Pixmap,
    pub light: bool,
}

impl Glass {
    /// What is on the screen there now.
    pub fn behind((l, t, r, b): Bounds) -> Option<Self> {
        let (cols, rows) = ((r - l) / CELL, (b - t) / CELL);
        if cols <= 0 || rows <= 0 {
            return None;
        }
        let seen = capture_without(Some(TITLE), (l, t, r - l, b - t), cols, rows).ok()?;
        Self::of(&seen, cols as usize, rows as usize)
    }

    pub fn of(bgra: &[u8], cols: usize, rows: usize) -> Option<Self> {
        if cols == 0 || rows == 0 || bgra.len() < cols * rows * 4 {
            return None;
        }
        let (wide, high) = (cols.div_ceil(SPOT), rows.div_ceil(SPOT));
        let mut sums = vec![[0f32; 4]; wide * high];
        for (i, p) in bgra[..cols * rows * 4].chunks_exact(4).enumerate() {
            let sum = &mut sums[i / cols / SPOT * wide + i % cols / SPOT];
            for (to, from) in sum.iter_mut().zip([p[2], p[1], p[0], 1]) {
                *to += f32::from(from);
            }
        }
        let mut colors: Vec<[f32; 3]> = sums.iter().map(|s| [s[0] / s[3], s[1] / s[3], s[2] / s[3]]).collect();
        for _ in 0..2 {
            colors = (0..wide * high).map(|i| {
                let (x, y) = (i % wide, i / wide);
                let (mut sum, mut count) = ([0f32; 3], 0f32);
                for ny in y.saturating_sub(1)..(y + 2).min(high) {
                    for nx in x.saturating_sub(1)..(x + 2).min(wide) {
                        for (to, from) in sum.iter_mut().zip(colors[ny * wide + nx]) { *to += from }
                        count += 1.;
                    }
                }
                sum.map(|v| v / count)
            }).collect();
        }
        let bright = colors.iter().map(|c| c[0] * 0.3 + c[1] * 0.6 + c[2] * 0.1).sum::<f32>() / colors.len() as f32;
        let mut spots = Pixmap::new(wide as u32, high as u32)?;
        for (to, c) in spots.pixels_mut().iter_mut().zip(&colors) {
            *to = PremultipliedColorU8::from_rgba(c[0] as u8, c[1] as u8, c[2] as u8, 255)?;
        }
        Some(Self { spots, light: bright > 140. })
    }

    /// Whether it would look different now.
    pub fn differs(&self, new: &Self) -> bool {
        let (a, b) = (self.spots.data(), new.spots.data());
        self.light != new.light || a.len() != b.len()
            || a.iter().zip(b).map(|(a, b)| u64::from(a.abs_diff(*b))).sum::<u64>() > 3 * a.len() as u64
    }
}

/// Shadow, glass and edge. Sizes are in units.
pub(super) fn draw(glass: Option<&Glass>, width: f32, height: f32, scale: f32) -> Option<Pixmap> {
    let full = ((width + SHADOW * 2.) * scale, (height + SHADOW * 2.) * scale);
    let mut pixmap = Pixmap::new(full.0.ceil() as u32, full.1.ceil() as u32)?;
    let (x, y, w, h) = (SHADOW * scale, SHADOW * scale, width * scale, height * scale);
    let light = glass.is_some_and(|g| g.light);
    let round = ROUND.min(height * 0.5) * scale;
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    for step in (1..=12).rev() {
        let spread = step as f32 * 1.1 * scale;
        let path = crate::annotate::rounded_rect(x - spread, y - spread + 4. * scale, w + spread * 2., h + spread * 2., round + spread)?;
        paint.set_color(Color::from_rgba8(0, 0, 0, if light { 2 } else { 4 }));
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
    let shape = crate::annotate::rounded_rect(x, y, w, h, round)?;
    if let Some(glass) = glass {
        let (sx, sy) = (w / glass.spots.width() as f32, h / glass.spots.height() as f32);
        let shader = Pattern::new(glass.spots.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, 1., Transform::from_row(sx, 0., 0., sy, x, y));
        pixmap.fill_path(&shape, &Paint { anti_alias: true, shader, ..Paint::default() }, FillRule::Winding, Transform::identity(), None);
    }
    paint.set_color(match glass {
        None => Color::from_rgba8(32, 32, 36, 255),
        Some(_) if light => Color::from_rgba8(255, 255, 255, 216),
        Some(_) => Color::from_rgba8(33, 33, 37, 212),
    });
    pixmap.fill_path(&shape, &paint, FillRule::Winding, Transform::identity(), None);
    let half = scale * 0.5;
    let edge = crate::annotate::rounded_rect(x + half, y + half, w - scale, h - scale, round - half)?;
    paint.set_color(if light { Color::from_rgba8(0, 0, 0, 26) } else { Color::from_rgba8(255, 255, 255, 36) });
    pixmap.stroke_path(&edge, &paint, &Stroke { width: scale, ..Stroke::default() }, Transform::identity(), None);
    Some(pixmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_follows_the_page_and_words_can_always_be_read() {
        for (shade, light) in [(250u8, true), (28, false)] {
            // The worst page: half of it is black, the other half white, in the same place.
            let page: Vec<u8> = (0..160 * 80).flat_map(|i| if i % 4 == 0 { [255 - shade; 4] } else { [shade; 4] }).collect();
            let glass = Glass::of(&page, 160, 80).unwrap();
            assert_eq!(glass.light, light);
            let card = draw(Some(&glass), 160., 80., 2.).unwrap();
            let middle = card.pixel(card.width() / 2, card.height() / 2).unwrap();
            assert!(middle.alpha() == 255 && if light { middle.red() > 225 } else { middle.red() < 75 }, "{middle:?}");
            assert_eq!(card.pixel(0, 0).unwrap().alpha(), 0);
        }
        assert!(Glass::of(&[], 0, 4).is_none() && draw(None, 90., 40., 1.25).is_some());
    }

    #[test]
    fn it_is_only_drawn_again_when_the_page_changed() {
        let page = |shade: u8| Glass::of(&vec![shade; 64 * 64 * 4], 64, 64).unwrap();
        assert!(!page(30).differs(&page(32)) && page(30).differs(&page(60)) && page(30).differs(&page(250)));
    }
}
