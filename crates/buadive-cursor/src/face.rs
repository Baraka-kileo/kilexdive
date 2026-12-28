//! The living face: a soft pink shape with eyes that shows how the assistant feels.
//!
//! A `Face` never cuts from one feeling to the next. Each part of it is on its own spring, so it
//! leans back a little, goes a little too far and settles. It uses no clock and no outside chance:
//! the same updates always give the same picture.
use std::f32::consts::{PI, TAU};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, Rect, SpreadMode, Transform,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    Resting,
    /// Resting for a long time.
    Sleepy,
    Listening,
    Thinking,
    /// Reading.
    Curious,
    Working,
    Asking,
    /// Content, after the end of a job.
    Done,
    /// A job just ended well.
    Happy,
    /// A job failed.
    Sorry,
    /// Told to stop.
    Surprised,
}

// The parts that move, for a body with a radius of 32.
const OPEN: usize = 0; // eye height, 1 is normal
const LID: usize = 1; // how far the upper lids are down
const SLANT: usize = 2; // lids hang at the outside
const SMILE: usize = 3; // eyes become two arcs
const CHEEK: usize = 4;
const WOBBLE: usize = 5;
const PACE: usize = 6;
const LEAN: usize = 7;
const DROOP: usize = 8;
const STRETCH: usize = 9; // taller and thinner, or the opposite below 0
const HOP: usize = 10;
const BREATH: usize = 11;
const EYE_X: usize = 12;
const EYE_Y: usize = 13;
const BODY_X: usize = 14;
const BODY_Y: usize = 15;
const SPEAK: usize = 16;
const PARTS: usize = 17;

/// How fast a part goes to its place. Most take about a quarter of a second. Eyes lead, the body follows.
fn rate(part: usize) -> f32 {
    match part {
        EYE_X | EYE_Y => 32.,
        BODY_X | BODY_Y => 11.,
        _ => 18.,
    }
}
/// Below 1 a part goes slightly too far before it settles.
const DAMPING: f32 = 0.68;
/// How long the happy hop takes.
const HAPPY_HOP: f32 = 1.;

pub struct Face {
    mood: Mood,
    at: [f32; PARTS],
    speed: [f32; PARTS],
    time: f32,
    /// Position of the moving outline. Kept apart from the time so that a new pace does not make it jump.
    phase: f32,
    /// Seconds since the happy hop began.
    hop: f32,
    blink_in: f32,
    /// Seconds since the last blink began.
    blink: f32,
    blink_twice: bool,
    dart: (f32, f32),
    dart_in: f32,
    seed: u32,
}

impl Face {
    /// A face that already feels this way.
    pub fn new(mood: Mood) -> Self {
        let mut face = Self {
            mood, at: [0.; PARTS], speed: [0.; PARTS], time: 0., phase: 0., hop: HAPPY_HOP, blink_in: 1.8, blink: 9.,
            blink_twice: false, dart: (0., 0.), dart_in: 0.4, seed: 0x9E37_79B9,
        };
        face.at = face.goal((0., 0.), 0., false);
        face
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// Moves the face on by `dt` seconds. `look` points from -1 to 1 and is followed while working.
    /// `voice` is how loud the user speaks, from 0 to 1. `speaking` is whether the app talks.
    pub fn update(&mut self, dt: f32, mood: Mood, look: (f32, f32), voice: f32, speaking: bool) {
        let dt = dt.clamp(0., 0.1);
        self.time = (self.time + dt) % (20. * PI);
        self.phase = (self.phase + dt * self.at[PACE].max(0.)) % (10. * PI);
        self.hop = (self.hop + dt).min(HAPPY_HOP);
        self.blink = (self.blink + dt).min(9.);
        self.blink_in -= dt;
        self.dart_in -= dt;
        if self.blink_in <= 0. {
            self.blink = 0.;
            self.blink_twice = self.chance() < 0.25;
            self.blink_in = 2.2 + self.chance() * 3.6;
        } else if self.blink_twice && self.blink > self.blink_time() + 0.08 {
            self.blink = 0.;
            self.blink_twice = false;
        }
        if self.dart_in <= 0. {
            self.dart = (self.chance() * 2. - 1., self.chance() * 2. - 1.);
            self.dart_in = 0.35 + self.chance() * 0.7;
        }

        let changed = mood != self.mood;
        self.mood = mood;
        let goal = self.goal(look, voice.clamp(0., 1.), speaking);
        if changed {
            // A small move the other way first.
            for part in [OPEN, SMILE, LEAN, DROOP, STRETCH] {
                self.speed[part] -= (goal[part] - self.at[part]) * 5.;
            }
            match mood {
                Mood::Happy => self.hop = 0.,
                Mood::Surprised => self.startle(),
                _ => {}
            }
        }
        let steps = (dt / 0.004).ceil().max(1.);
        let step = dt / steps;
        for _ in 0..steps as usize {
            for part in 0..PARTS {
                let w = rate(part);
                let pull = (goal[part] - self.at[part]) * w * w - self.speed[part] * 2. * DAMPING * w;
                self.speed[part] += pull * step;
                self.at[part] += self.speed[part] * step;
            }
        }
    }

    /// A quick jolt, for when the user suddenly speaks. The mood stays.
    pub fn startle(&mut self) {
        self.speed[OPEN] += 9.;
        self.speed[STRETCH] += 4.5;
        self.blink = 9.;
        self.blink_twice = false;
        self.blink_in = self.blink_in.max(0.9);
    }

    /// Where every part wants to be now.
    fn goal(&self, look: (f32, f32), voice: f32, speaking: bool) -> [f32; PARTS] {
        let t = self.time;
        let mut p = [0f32; PARTS];
        (p[OPEN], p[WOBBLE], p[PACE]) = (1., 0.05, 0.7);
        // Eyes are never perfectly still.
        let mut eyes: (f32, f32) = (self.dart.0 * 0.08, self.dart.1 * 0.05);
        match self.mood {
            Mood::Resting => {
                (p[OPEN], p[LID], p[WOBBLE], p[BREATH]) = (0.8, 0.5, 0.025, 1.);
                eyes.1 += 0.15;
            }
            Mood::Sleepy => {
                (p[OPEN], p[LID], p[WOBBLE], p[PACE], p[BREATH], p[DROOP]) = (0.75, 0.74, 0.02, 0.4, 1., 0.5);
                eyes = (0., 0.35);
            }
            Mood::Listening => (p[OPEN], p[WOBBLE], p[PACE], p[LEAN]) = (1.15, 0.05 + 0.11 * voice, 1.6, 0.06),
            Mood::Thinking => {
                (p[OPEN], p[WOBBLE], p[PACE], p[LEAN]) = (0.88, 0.09, 2.6, -0.06);
                eyes = (self.dart.0 * 0.75, -0.8 + self.dart.1 * 0.25);
            }
            Mood::Curious => {
                (p[OPEN], p[LID], p[LEAN]) = (1.05, 0.08, 0.13);
                // Three lines, read in small steps, then back to the left.
                let line = t / 1.4;
                let word = (line.fract() / 0.84 * 5.).floor();
                let x = if word > 4. { -0.85 } else { -0.85 + word * 0.425 };
                eyes = (x, 0.1 + 0.25 * (line.floor() % 3.));
            }
            Mood::Working => {
                p[WOBBLE] = 0.06;
                eyes = (look.0.clamp(-1., 1.), look.1.clamp(-1., 1.));
            }
            Mood::Asking => (p[OPEN], p[WOBBLE], p[LEAN], p[HOP]) = (1.2, 0.04, 0.08, 1.),
            Mood::Done => (p[SMILE], p[WOBBLE], p[BREATH]) = (1., 0.02, 1.),
            Mood::Happy => (p[SMILE], p[WOBBLE], p[CHEEK], p[BREATH]) = (1., 0.025, 1., 1.),
            Mood::Sorry => {
                (p[OPEN], p[LID], p[SLANT], p[WOBBLE], p[PACE], p[DROOP], p[LEAN]) = (0.95, 0.22, 1., 0.03, 0.35, 1., -0.05);
                eyes = (self.dart.0 * 0.15, 0.75);
            }
            Mood::Surprised => (p[OPEN], p[WOBBLE], p[PACE], p[STRETCH]) = (1.45, 0.03, 1.6, 0.1),
        }
        (p[EYE_X], p[EYE_Y]) = eyes;
        // The body only turns to what is worth it, and after the eyes.
        if matches!(self.mood, Mood::Working | Mood::Curious | Mood::Thinking) {
            (p[BODY_X], p[BODY_Y]) = eyes;
        }
        p[SPEAK] = if speaking { 1. } else { 0. };
        p
    }

    /// The next number from 0 to 1 of a fixed row that looks random.
    fn chance(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / 16_777_216.
    }

    fn blink_time(&self) -> f32 {
        if matches!(self.mood, Mood::Resting | Mood::Sleepy) { 0.7 } else { 0.18 }
    }

    /// How far a blink has closed the eyes. They close faster than they open.
    fn shut(&self) -> f32 {
        let p = self.blink / self.blink_time();
        if p >= 1. { 0. } else if p < 0.35 { p / 0.35 } else { 1. - (p - 0.35) / 0.65 }
    }

    /// Height and stretch of the happy hop: down, up, and soft on landing.
    fn happy_hop(&self) -> (f32, f32) {
        let a = self.hop;
        if a >= HAPPY_HOP {
            (0., 0.)
        } else if a < 0.12 {
            (0., -0.16 * (a / 0.12 * PI / 2.).sin())
        } else if a < 0.44 {
            let u = (a - 0.12) / 0.32;
            let air = (u * 5.).min(1.);
            (-52. * u * (1. - u), -0.16 * (1. - air) + 0.13 * (1. - u) * air)
        } else {
            let v = a - 0.44;
            (0., -0.24 * (v * 18.).sin() * (v * -8.).exp())
        }
    }

    /// Draws the face around `cx`, `cy`. `radius` is that of the body, in pixels.
    pub fn draw(&self, pixmap: &mut Pixmap, cx: f32, cy: f32, radius: f32) {
        let (p, t) = (&self.at, self.time);
        let (jump, bend) = self.happy_hop();
        let bounce = (t * 5.).sin().abs();
        let stretch = (p[STRETCH] + bend + p[HOP] * (bounce - 0.6) * 0.12 + p[BREATH] * (t * 1.4).sin() * 0.02).clamp(-0.3, 0.3);
        let droop = p[DROOP];
        // It stands on its lowest point when it is pressed together.
        let rise = jump - p[HOP] * bounce * 8. - stretch * 32. + droop * 2.5;
        let settle = |x: f32, y: f32| (x * (1. - stretch * 0.7), y * (1. + stretch) + rise);

        let pulse = 1. + p[SPEAK] * (0.035 * (t * 9.).sin() + 0.02 * (t * 5.3).sin());
        let scale = radius / 32. * pulse;
        let (sin, cos) = (p[LEAN] + p[BODY_X] * 0.05).sin_cos();
        let place = Transform::from_row(scale * cos, scale * sin, -scale * sin, scale * cos, cx, cy);
        let mut paint = Paint { anti_alias: true, ..Paint::default() };

        let mut body = PathBuilder::new();
        let points = 48;
        for i in 0..points {
            let q = i as f32 / points as f32 * TAU;
            let (down, side) = q.sin_cos();
            let a = p[WOBBLE].max(0.);
            let r = 32. * (1. + a * (5. * q + self.phase * 2.).sin() + a * 0.6 * (3. * q - self.phase * 1.4).sin()
                + 0.1 * (side * p[BODY_X] + down * p[BODY_Y]));
            // Sagging makes it wider below and flatter above.
            let (x, y) = if down > 0. { (side * (1. + 0.13 * droop * down), down) } else { (side, down * (1. - 0.1 * droop)) };
            let (x, y) = settle(x * r, y * r);
            if i == 0 { body.move_to(x, y) } else { body.line_to(x, y) }
        }
        body.close();
        if let Some(path) = body.finish() {
            let accent = crate::style::accent();
            paint.set_color(crate::style::color(255));
            let stops = [(0., accent.light), (0.5, accent.main), (1., accent.deep)]
                .map(|(at, (r, g, b))| GradientStop::new(at, Color::from_rgba8(r, g, b, 255)));
            let (top, bottom) = (Point::from_xy(0., rise - 34.), Point::from_xy(0., rise + 34.));
            if let Some(shader) = LinearGradient::new(top, bottom, stops.to_vec(), SpreadMode::Pad, Transform::identity()) {
                paint.shader = shader;
            }
            pixmap.fill_path(&path, &paint, FillRule::Winding, place, None);
        }

        let mut spot = |x: f32, y: f32, wide: f32, tall: f32, color: Color| {
            let oval = Rect::from_ltrb(x - wide, y - tall, x + wide, y + tall).and_then(PathBuilder::from_oval);
            if let Some(path) = oval {
                paint.set_color(color);
                pixmap.fill_path(&path, &paint, FillRule::Winding, place, None);
            }
        };
        let (x, y) = settle(-13., -21.);
        spot(x, y, 4.6, 2.6, Color::from_rgba8(255, 255, 255, 120));
        let (ex, ey) = settle(p[EYE_X] * 8., p[EYE_Y] * 7. - 2.);
        let cheek = p[CHEEK].clamp(0., 1.);
        if cheek > 0.02 {
            for side in [-1f32, 1.] {
                spot(side * 19. + ex, ey + 9., 4.6 * cheek, 2.8 * cheek, Color::from_rgba8(255, 172, 210, (cheek * 220.) as u8));
            }
        }

        // One eye shape that turns from an oval, cut by the lid, into the arc of a smile.
        let smile = p[SMILE].clamp(0., 1.1);
        let mix = |a: f32, b: f32| a + (b - a) * smile;
        let open = p[OPEN].clamp(0.1, 1.8);
        let tall = (open * 9. * (1. - 0.93 * self.shut())).max(1.2);
        let wide = mix(5.2 * (1. + (open - 1.) * 0.7), 7.6);
        let lid = p[LID].clamp(0., 0.9);
        paint.set_color(Color::WHITE);
        for side in [-1f32, 1.] {
            let edge = |i: usize, low: bool| {
                let u = -(i as f32 / 14. * PI).cos();
                let sign: f32 = if low { 1. } else { -1. };
                let cut = tall * (2. * lid - 1. + p[SLANT] * side * u * 0.55);
                let oval = (sign * tall * (1. - u * u).max(0.).sqrt()).max(cut.min(tall));
                let arc = 3. - 5. * (1. - u * u) + sign * 2.2 * (1. - u.powi(6)).max(0.).sqrt();
                (side * 10. + ex + u * wide, ey + mix(oval, arc))
            };
            let mut eye = PathBuilder::new();
            let (x, y) = edge(0, false);
            eye.move_to(x, y);
            for (i, low) in (1..=14).map(|i| (i, false)).chain((0..14).rev().map(|i| (i, true))) {
                let (x, y) = edge(i, low);
                eye.line_to(x, y);
            }
            eye.close();
            if let Some(path) = eye.finish() {
                pixmap.fill_path(&path, &paint, FillRule::Winding, place, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOODS: [Mood; 11] = [
        Mood::Resting, Mood::Sleepy, Mood::Listening, Mood::Thinking, Mood::Curious, Mood::Working,
        Mood::Asking, Mood::Done, Mood::Happy, Mood::Sorry, Mood::Surprised,
    ];
    const SIDE: u32 = 160;
    const FRAME: f32 = 1. / 60.;

    fn run(face: &mut Face, seconds: f32, mood: Mood) {
        for _ in 0..(seconds / FRAME).round() as usize {
            face.update(FRAME, mood, (0.8, 0.5), 0.5, false);
        }
    }

    fn picture(face: &Face) -> Pixmap {
        let mut pixmap = Pixmap::new(SIDE, SIDE).unwrap();
        face.draw(&mut pixmap, 80., 84., 44.);
        pixmap
    }

    #[test]
    fn each_mood_looks_different_and_can_be_seen() {
        let all: Vec<Pixmap> = MOODS.iter().map(|mood| picture(&Face::new(*mood))).collect();
        for (i, a) in all.iter().enumerate() {
            let white = a.pixels().iter().filter(|p| p.red() > 240 && p.green() > 240).count();
            assert!(white > 20, "{:?} has eyes", MOODS[i]);
            assert!(all[i + 1..].iter().all(|b| a.data() != b.data()), "{:?}", MOODS[i]);
        }
        let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") else { return };
        // One strip for each mood: four moments after it starts.
        for mood in MOODS {
            let mut strip = Pixmap::new(SIDE * 4, SIDE).unwrap();
            strip.fill(Color::from_rgba8(16, 24, 26, 255));
            let mut face = Face::new(if mood == Mood::Working { Mood::Resting } else { Mood::Working });
            let mut before = 0f32;
            for (i, moment) in [0.08f32, 0.28, 0.5, 1.6].into_iter().enumerate() {
                run(&mut face, moment - before, mood);
                before = moment;
                let one = picture(&face);
                strip.draw_pixmap((i as u32 * SIDE) as i32, 0, one.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
            }
            let name = format!("face-{}.png", format!("{mood:?}").to_lowercase());
            strip.save_png(std::path::Path::new(&dir).join(name)).unwrap();
        }
    }

    #[test]
    fn moods_flow_into_each_other() {
        for from in MOODS {
            for to in MOODS.into_iter().filter(|to| *to != from) {
                let mut face = Face::new(from);
                let start = face.at;
                run(&mut face, FRAME, to);
                let goal = Face::new(to).at;
                for part in OPEN..=BREATH {
                    let far = (goal[part] - start[part]).abs();
                    // The pop of a surprise is quick on purpose.
                    let extra: f32 = if to == Mood::Surprised { 0.2 } else { 0.03 };
                    assert!((face.at[part] - start[part]).abs() <= far * 0.2 + extra, "{from:?} to {to:?} cuts part {part}");
                }
                run(&mut face, 1., to);
                assert!((face.at[OPEN] - goal[OPEN]).abs() < 0.03 && (face.at[SMILE] - goal[SMILE]).abs() < 0.03, "{from:?} to {to:?}");
            }
        }
    }

    #[test]
    fn a_change_starts_backwards_and_goes_slightly_too_far() {
        let mut face = Face::new(Mood::Working);
        let (mut least, mut most) = (0f32, 0f32);
        for _ in 0..60 {
            face.update(FRAME / 2., Mood::Done, (0., 0.), 0., false);
            (least, most) = (least.min(face.at[SMILE]), most.max(face.at[SMILE]));
        }
        assert!(least < -0.005 && (1.01..1.12).contains(&most), "{least} {most}");
    }

    #[test]
    fn the_eyes_move_before_the_body() {
        let mut face = Face::new(Mood::Working);
        for _ in 0..5 {
            face.update(FRAME, Mood::Working, (1., 0.), 0., false);
        }
        assert!(face.at[EYE_X] > 0.6 && face.at[BODY_X] < 0.4, "{} {}", face.at[EYE_X], face.at[BODY_X]);
    }

    #[test]
    fn blinks_are_uneven_and_sometimes_double() {
        let mut face = Face::new(Mood::Working);
        let mut at: Vec<f32> = Vec::new();
        let mut was = 9f32;
        for i in 0..60 * 90 {
            face.update(FRAME, Mood::Working, (0., 0.), 0., false);
            if face.blink < was {
                at.push(i as f32 * FRAME);
            }
            was = face.blink;
        }
        let gaps: Vec<f32> = at.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().any(|g| *g < 0.4) && gaps.iter().any(|g| *g > 4.), "{gaps:?}");
    }

    #[test]
    fn a_happy_hop_leaves_the_ground_once_and_lands() {
        let mut face = Face::new(Mood::Working);
        let heights: Vec<f32> = (0..90).map(|_| {
            face.update(FRAME, Mood::Happy, (0., 0.), 0., false);
            face.happy_hop().0
        }).collect();
        assert!(heights.iter().any(|h| *h < -11.) && heights[60..].iter().all(|h| *h == 0.));
    }

    #[test]
    fn it_moves_with_voices() {
        let after = |voice: f32, speaking: bool| {
            let mut face = Face::new(Mood::Listening);
            (0..20).for_each(|_| face.update(FRAME, Mood::Listening, (0., 0.), voice, speaking));
            picture(&face)
        };
        assert!(after(0., false).data() != after(1., false).data());
        assert!(after(0., false).data() != after(0., true).data());
    }
}
