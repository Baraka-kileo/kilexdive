//! How the notch looks: a living face, one line of text, and only as much space as it needs.
use super::*;
use buadive_cursor::face::{Face, Mood};
use buadive_cursor::typography::{draw_text_at, fit, measure_text};

type Area = (f32, f32, f32, f32);

/// The open notch always has this width, so that it does not grow and shrink with its words.
pub(super) const MAX_W: f32 = 400.;
/// Width and height while nothing happens.
pub(super) const REST: [f32; 2] = [66., 28.];
/// Height of the first row, with the face, the text and the buttons at the right.
const ROW: f32 = 42.;
const TEXT_X: f32 = 51.;
const TEXT: f32 = 15.;
const SMALL: f32 = 13.;
const LINE: f32 = 19.;
const SIDE: f32 = 16.;
const STOP_W: f32 = 30.;
const MIC_W: f32 = 26.;
const BUTTON_H: f32 = 30.;
/// How long a line stays before the next one may take its place during a job.
const HOLD: f32 = 1.1;
/// One part of the job, as a dot.
const DOT: f32 = 5.;
const PART: f32 = 25.;

/// Where the line of text comes from. It decides when the next one may replace it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// The user's words, as they are heard.
    Heard,
    /// What it does now, in the words of the AI or of the step.
    Work,
    /// Only "Thinking" or "Checking".
    Plain,
    /// Results, questions and all the rest.
    Said,
}

/// Everything in the open notch, in units. Items at the right follow the current width.
pub(super) struct Layout {
    pub size: [f32; 2],
    pub mood: Mood,
    text: String,
    kind: Kind,
    /// Left of the progress seen from the right edge, the width of one part, how many are done and
    /// how many there are.
    progress: Option<(f32, f32, f32, usize)>,
    stop: bool,
    listening: bool,
    /// Where the small loader is in its round, while something is watched.
    loader: Option<f32>,
    /// A question or result that is too long for the first row.
    question: (f32, Vec<String>),
    /// The parts of the job, and whether each is done.
    list: (f32, Vec<(String, bool)>),
    buttons: Vec<(Area, String)>,
    output: (f32, Vec<String>),
}

/// How the label begins while it waits for the internet.
const RETRYING: &str = "Trying again";

/// What it is doing, as a face and a few words.
fn line(rows: &NotchRows<'_>) -> (Mood, Kind, String) {
    let (mood, text, plain) = say(rows);
    let kind = if plain { Kind::Plain } else if rows.running && !rows.stopped { Kind::Work } else { Kind::Said };
    (mood, kind, text)
}

/// The last part tells whether the words say nothing about this job.
fn say(rows: &NotchRows<'_>) -> (Mood, String, bool) {
    if rows.stopped {
        return (Mood::Surprised, "Stopped".into(), false);
    }
    if !rows.question.is_empty() {
        return (Mood::Asking, rows.output.trim().replace('\n', " "), false);
    }
    if let Some(net) = rows.network_badge.filter(|s| rows.running && s.starts_with(RETRYING)) {
        return (Mood::Thinking, net.into(), false);
    }
    if let Some(what) = rows.watched.filter(|_| !rows.running) {
        return (Mood::Working, format!("Watching {what}"), false);
    }
    if rows.running {
        let first = |text: &'_ str| text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
        let (mood, plain) = match rows.activity {
            Activity::StartingCli => return (Mood::Thinking, "Getting ready".into(), true),
            Activity::Thinking => (Mood::Thinking, "Thinking"),
            Activity::Reading => (Mood::Curious, "Reading"),
            Activity::Verifying => (Mood::Working, "Checking"),
            Activity::Watching => (Mood::Working, "Waiting"),
            Activity::Acting | Activity::Idle => (Mood::Working, "Working"),
        };
        // Without words from the AI, the step itself says what is happening.
        let step = matches!(rows.activity, Activity::Acting).then(|| first(rows.tools)).flatten();
        let thought = first(rows.thinking).or(step);
        let mood = if rows.speaking { Mood::Listening } else { mood };
        let quiet = thought.is_none();
        return (mood, thought.unwrap_or_else(|| plain.into()), quiet);
    }
    // Room noise must not hide how a job ended.
    let said = rows.output.trim().replace('\n', " ");
    if rows.failed {
        return (Mood::Sorry, said, false);
    }
    if rows.finished {
        let short = if rows.show_compact_output { "Done".into() } else if rows.on_card { "Here is your answer".into() } else { said };
        return (Mood::Happy, short, false);
    }
    if rows.speaking {
        return (Mood::Listening, "Listening".into(), false);
    }
    if let Some(cli) = rows.cli_startup {
        return (Mood::Thinking, cli.into(), false);
    }
    // A slow connection only matters once something waits for it.
    if let Some(net) = rows.network_badge.filter(|s| *s == "No internet") {
        return (Mood::Thinking, net.into(), false);
    }
    if rows.listening {
        return (Mood::Listening, "Listening".into(), false);
    }
    if rows.show_compact_output {
        return (Mood::Done, "Done".into(), false);
    }
    (Mood::Resting, "Microphone off".into(), false)
}

pub(super) fn layout(rows: &NotchRows<'_>, regular: Option<&Font>, bold: Option<&Font>) -> Layout {
    let (mood, mut kind, full) = line(rows);
    let asking = !rows.question.is_empty();
    let stop = rows.running || rows.listening || rows.speaking || rows.watched.is_some();
    let (done, total) = rows.steps;
    let shown = total.min(12);
    let right = MIC_W + if stop { STOP_W } else { 0. } + 10. + if rows.loader.is_some() { 18. } else { 0. };
    let room = MAX_W - TEXT_X - right - 8.;
    // Small dots under the words. A click opens the list they stand for.
    let progress = (rows.running && total > 1).then(|| (MAX_W - TEXT_X, DOT, done.min(total) as f32 * shown as f32 / total as f32, shown));

    let mut question = (ROW, Vec::new());
    // Most lines below, and what the first row says then.
    let below = match mood {
        Mood::Asking => Some((4, "I have a question")),
        Mood::Sorry => Some((3, "That did not work")),
        Mood::Happy => Some((3, "Done")),
        _ => None,
    };
    let heard = rows.partial.trim();
    let text = if rows.listening && !asking && !rows.stopped && !heard.is_empty() && let Some(font) = bold {
        kind = Kind::Heard;
        truncate_tail(heard, font, TEXT, room - 12.)
    } else if let Some((most, title)) = below.filter(|_| measure_text(&full, TEXT, bold) > room) {
        question.1 = wrap_text_lines(&full, bold, TEXT, MAX_W - SIDE * 2. - 14., most);
        title.to_string()
    } else {
        fit(&full, TEXT, bold, room)
    };
    let mut h = ROW;
    if !question.1.is_empty() {
        question.0 = h;
        h += question.1.len() as f32 * LINE + 8.;
    }
    let list = (h, rows.list.iter().map(|(text, done)| (fit(text, SMALL, bold, MAX_W - TEXT_X - SIDE), *done)).collect::<Vec<_>>());
    if !list.1.is_empty() {
        h += list.1.len() as f32 * PART + 9.;
    }
    let mut buttons: Vec<(Area, String)> = Vec::new();
    if asking {
        let mut x = SIDE;
        for label in rows.question {
            let label = fit(label, SMALL, bold, MAX_W - SIDE * 2. - 30.);
            let wide = measure_text(&label, SMALL, bold) + 30.;
            if x > SIDE && x + wide > MAX_W - SIDE {
                x = SIDE;
                h += BUTTON_H + 8.;
            }
            buttons.push(((x, h, x + wide, h + BUTTON_H), label));
            x += wide + 8.;
        }
        h += BUTTON_H + 13.;
    }
    let mut output = (h, Vec::new());
    if rows.show_compact_output && !asking {
        output.1 = wrap_text_lines(rows.output.trim(), regular, SMALL, MAX_W - SIDE * 2. - 52., 5);
        if !output.1.is_empty() {
            h += output.1.len() as f32 * LINE + 14.;
        }
    }
    Layout { size: [MAX_W, h], mood, text, kind, progress, stop, listening: rows.listening, loader: rows.loader, question, list, buttons, output }
}

impl Layout {
    fn mic_x(&self, w: f32) -> f32 {
        w - 10. - if self.stop { STOP_W } else { 0. } - MIC_W * 0.5
    }

    fn hide_area(&self, w: f32) -> Area {
        (w - 56., self.output.0 + 4., w - 12., self.output.0 + 24.)
    }

    /// What is at a point, in units, while the notch has this size.
    pub fn hit(&self, [w, h]: [f32; 2], x: f32, y: f32) -> NotchHit {
        if !(0. ..=w).contains(&x) || !(0. ..=h).contains(&y) {
            return NotchHit::None;
        }
        if y <= ROW {
            if self.stop && x >= w - 10. - STOP_W {
                return NotchHit::Stop;
            }
            if (x - self.mic_x(w)).abs() <= MIC_W * 0.5 {
                return NotchHit::Mic;
            }
        }
        let inside = |a: &Area| x >= a.0 - 3. && x <= a.2 + 3. && y >= a.1 - 3. && y <= a.3 + 3.;
        if let Some(i) = self.buttons.iter().position(|(area, _)| inside(area)) {
            return NotchHit::Button(i);
        }
        if !self.output.1.is_empty() && inside(&self.hide_area(w)) {
            return NotchHit::HideOutput;
        }
        NotchHit::Body
    }
}

/// What moves inside the notch: the face, the text that changes and the progress that fills.
pub(super) struct Motion {
    face: Face,
    text: String,
    kind: Kind,
    /// Seconds since the line changed.
    held: f32,
    before: String,
    /// From 0, when the text just changed, to 1.
    turn: f32,
    filled: f32,
}

impl Motion {
    pub fn new(mood: Mood) -> Self {
        Self { face: Face::new(mood), text: String::new(), kind: Kind::Said, held: HOLD, before: String::new(), turn: 1., filled: 0. }
    }

    /// Everything already in place.
    fn settled(layout: &Layout) -> Self {
        Self { text: layout.text.clone(), kind: layout.kind, filled: layout.progress.map_or(0., |p| p.2), ..Self::new(layout.mood) }
    }

    /// `open` goes from 0 at rest to 1. The text only changes smoothly while it can be read.
    pub fn update(&mut self, dt: f32, layout: &Layout, open: f32, closing: bool, look: (f32, f32), voice: f32) {
        self.face.update(dt, layout.mood, look, voice, buadive_voice::is_speaking());
        self.turn = (self.turn + dt / 0.24).min(1.);
        if !closing {
            self.held += dt;
            // During a job the line stays long enough to read, and "Checking" never wipes it out.
            let wait = self.kind == Kind::Work
                && (layout.kind == Kind::Plain || (layout.kind == Kind::Work && self.held < HOLD && !grows(&self.text, &layout.text)));
            if !wait {
                if layout.text != self.text {
                    self.held = 0.;
                }
                self.say(&layout.text, open > 0.6 && layout.kind != Kind::Heard);
                self.kind = layout.kind;
            }
        }
        match layout.progress {
            Some((_, _, done, _)) => self.filled += (done - self.filled) * (1. - (-9. * dt).exp()),
            None => self.filled = 0.,
        }
    }

    pub fn startle(&mut self) {
        self.face.startle();
    }

    pub fn is_still(&self) -> bool {
        self.turn >= 1.
    }

    fn say(&mut self, text: &str, smooth: bool) {
        if text == self.text {
            return;
        }
        if smooth && !grows(&self.text, text) {
            // During a change, the text that is leaving keeps leaving.
            if self.turn >= 0.5 {
                self.before = std::mem::take(&mut self.text);
                self.turn = 0.;
            }
        } else if !smooth {
            self.turn = 1.;
        }
        self.text = text.to_string();
    }
}

/// Whether a sentence is still being written, so that it only gets longer.
fn grows(old: &str, new: &str) -> bool {
    let (new, old) = (new.trim_end_matches('…'), old.trim_end_matches('…'));
    !new.is_empty() && !old.is_empty() && (new.starts_with(old) || old.starts_with(new))
}

/// Draws the notch at its current size. `open` goes from 0 at rest to 1.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    layout: &Layout, [w, h]: [f32; 2], open: f32, scale: f32, motion: &Motion, hovered: NotchHit,
    regular: Option<&Font>, bold: Option<&Font>,
) -> Option<Pixmap> {
    let (pw, ph) = ((w * scale).round().max(1.), (h * scale).round().max(1.));
    let mut frame = Pixmap::new(pw as u32, ph as u32)?;
    let open = open.clamp(0., 1.);
    let mut ink = Paint { anti_alias: true, ..Paint::default() };
    ink.set_color(Color::from_rgba8(16, 24, 26, 255));
    let body = notch_path(pw, ph, (13. + open * 6.) * scale)?;
    frame.fill_path(&body, &ink, FillRule::Winding, Transform::identity(), None);

    let mix = |a: f32, b: f32| a + (b - a) * open;
    motion.face.draw(&mut frame, mix(w * 0.5, 27.) * scale, mix(h * 0.5, ROW * 0.5 + 1.) * scale, mix(10., 14.5) * scale);

    let show = ((open - 0.55) / 0.45).clamp(0., 1.);
    if let Some(turn) = layout.loader {
        let x = if open < 0.5 { w - 12. } else { layout.mic_x(w) - MIC_W * 0.5 - 9. };
        // It fades while the notch opens, and is drawn at its other place then.
        let seen = ((open - 0.5).abs() * 4. - 1.).clamp(0., 1.);
        loader(&mut frame, x * scale, (if open < 0.5 { h * 0.5 } else { ROW * 0.5 }) * scale, turn, scale, seen);
    }
    if show <= 0. {
        return Some(frame);
    }
    let units = Transform::from_scale(scale, scale);
    let fade = |a: f32| (a * show) as u8;
    let mut fill = |frame: &mut Pixmap, a: Area, r: f32, color: Color| {
        if let Some(path) = rounded_rect(a.0, a.1, a.2 - a.0, a.3 - a.1, r) {
            ink.set_color(color);
            frame.fill_path(&path, &ink, FillRule::Winding, units, None);
        }
    };
    let (r, g, b) = buadive_cursor::style::accent().main;
    let accent = Color::from_rgba8(r, g, b, fade(255.));
    let write = |frame: &mut Pixmap, font: Option<&Font>, text: &str, size: f32, x: f32, baseline: f32, rgb: (u8, u8, u8), opacity: f32| {
        if let Some(font) = font {
            draw_text_at(frame, font, text, size * scale, x * scale, (baseline * scale).round() as i32, rgb, opacity * show);
        }
    };

    // The old text leaves upwards while the new one comes from below.
    let line = ROW * 0.5 + 5.5;
    let turned = 1. - (1. - motion.turn).powi(3);
    if motion.turn < 0.5 {
        write(&mut frame, bold, &motion.before, TEXT, TEXT_X, line - 6. * turned, (255, 255, 255), 1. - motion.turn * 2.);
    }
    write(&mut frame, bold, &motion.text, TEXT, TEXT_X, line + 6. * (1. - turned), (255, 255, 255), turned);
    if let Some((from_right, part, _, total)) = layout.progress {
        for i in 0..total {
            let left = w - from_right + i as f32 * (part + 3.);
            let (top, bottom) = (ROW - 9., ROW - 9. + DOT);
            fill(&mut frame, (left, top, left + part, bottom), DOT * 0.5, Color::from_rgba8(255, 255, 255, fade(68.)));
            let full = (motion.filled - i as f32).clamp(0., 1.) * part;
            if full > 0.5 {
                fill(&mut frame, (left, top, left + full, bottom), DOT * 0.5, accent);
            }
        }
    }
    draw_mic(&mut frame, layout.mic_x(w), ROW * 0.5, scale, fade(if hovered == NotchHit::Mic { 255. } else { 200. }), layout.listening);
    if layout.stop {
        let (x, y) = (w - 10. - STOP_W * 0.5, ROW * 0.5);
        let shade = if hovered == NotchHit::Stop { 255 } else { 236 };
        fill(&mut frame, (x - 11., y - 11., x + 11., y + 11.), 11., Color::from_rgba8(shade, shade, shade, fade(255.)));
        fill(&mut frame, (x - 4., y - 4., x + 4., y + 4.), 2., Color::from_rgba8(16, 24, 26, fade(255.)));
    }
    for (i, line) in layout.question.1.iter().enumerate() {
        write(&mut frame, bold, line, TEXT, SIDE, layout.question.0 + i as f32 * LINE + 14., (255, 255, 255), 1.);
    }
    let now = layout.list.1.iter().position(|(_, done)| !done);
    for (i, (text, done)) in layout.list.1.iter().enumerate() {
        let y = layout.list.0 + (i as f32 + 0.5) * PART;
        let dot = |r: f32| (27. - r, y - r, 27. + r, y + r);
        if i > 0 {
            fill(&mut frame, (26., y - PART + 7., 28., y - 7.), 1., Color::from_rgba8(255, 255, 255, fade(48.)));
        }
        let current = now == Some(i);
        fill(&mut frame, dot(4.5), 4.5, if *done || current { accent } else { Color::from_rgba8(255, 255, 255, fade(90.)) });
        if !done {
            fill(&mut frame, dot(2.6), 2.6, Color::from_rgba8(16, 24, 26, fade(255.)));
        }
        let shade = if current { 1. } else { 0.7 };
        write(&mut frame, if current { bold } else { regular }, text, SMALL, TEXT_X, y + 4.5, (255, 255, 255), shade);
    }
    for (i, (area, label)) in layout.buttons.iter().enumerate() {
        let over = hovered == NotchHit::Button(i);
        let (back, text) = if i == 0 {
            (Color::from_rgba8(255, 255, 255, fade(if over { 255. } else { 236. })), (16, 24, 26))
        } else {
            (Color::from_rgba8(255, 255, 255, fade(if over { 80. } else { 48. })), (255, 255, 255))
        };
        fill(&mut frame, *area, 9., back);
        write(&mut frame, bold, label, SMALL, area.0 + 15., area.1 + 19.5, text, 1.);
    }
    if !layout.output.1.is_empty() {
        let hide = layout.hide_area(w);
        let over = hovered == NotchHit::HideOutput;
        fill(&mut frame, hide, 7., Color::from_rgba8(255, 255, 255, fade(if over { 70. } else { 36. })));
        let wide = measure_text("Hide", 11., bold);
        write(&mut frame, bold, "Hide", 11., (hide.0 + hide.2 - wide) * 0.5, hide.1 + 14., (230, 236, 236), 1.);
        for (i, line) in layout.output.1.iter().enumerate() {
            write(&mut frame, regular, line, SMALL, SIDE, layout.output.0 + i as f32 * LINE + 17., (240, 244, 244), 1.);
        }
    }
    Some(frame)
}

/// Something is watched until it is finished. `turn` goes from 0 to 1 for one round.
fn loader(frame: &mut Pixmap, x: f32, y: f32, turn: f32, scale: f32, seen: f32) {
    let (r, g, b) = buadive_cursor::style::accent().light;
    let mut ink = Paint { anti_alias: true, ..Paint::default() };
    let start = turn * std::f32::consts::TAU;
    for (from, to, alpha) in [(0., std::f32::consts::TAU, 70.), (start, start + 1.9, 255.)] {
        ink.set_color(Color::from_rgba8(r, g, b, (alpha * seen) as u8));
        let mut path = tiny_skia::PathBuilder::new();
        for i in 0..=24 {
            let angle: f32 = from + (to - from) * i as f32 / 24.;
            let (px, py) = (x + angle.cos() * 3.6 * scale, y + angle.sin() * 3.6 * scale);
            if i == 0 { path.move_to(px, py) } else { path.line_to(px, py) }
        }
        if let Some(path) = path.finish() {
            let stroke = tiny_skia::Stroke { width: 1.7 * scale, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
            frame.stroke_path(&path, &ink, &stroke, Transform::identity(), None);
        }
    }
}

/// The notch in its usual states, for pictures and tests.
pub(super) fn samples() -> Vec<(&'static str, bool, NotchRows<'static>)> {
    static LABELS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| vec!["Send".into(), "Not yet".into()]);
    static PARTS: std::sync::LazyLock<Vec<(String, bool)>> = std::sync::LazyLock::new(|| {
        vec![("Find a ferry".into(), true), ("Find a hotel under $80".into(), false), ("Put it in the calendar".into(), false)]
    });
    let base = NotchRows {
        activity: Activity::Idle,
        partial: "",
        thinking: "",
        tools: "",
        output: "",
        show_compact_output: false,
        network_badge: None,
        cli_startup: None,
        speaking: false,
        running: false,
        listening: false,
        steps: (0, 0),
        list: &[],
        question: &[],
        finished: false,
        failed: false,
        on_card: false,
        stopped: false,
        look: (0.6, 0.7),
        loader: None,
        watched: None,
    };
    vec![
        ("resting", false, base),
        ("watching", false, NotchRows { loader: Some(0.1), ..base }),
        ("watched", true, NotchRows { loader: Some(0.6), watched: Some("your export"), ..base }),
        ("watching-too", true, NotchRows { loader: Some(0.3), listening: true, ..base }),
        ("listening", true, NotchRows { listening: true, speaking: true, partial: "Which bag is best for a week away", ..base }),
        ("working", true, NotchRows { running: true, activity: Activity::Acting, thinking: "Comparing three bags", steps: (1, 3), ..base }),
        ("list", true, NotchRows { running: true, activity: Activity::Acting, thinking: "Comparing hotels", steps: (1, 3), list: &PARTS, ..base }),
        ("asking", true, NotchRows { output: "Send this to Sam?", question: &LABELS, ..base }),
        ("done", true, NotchRows { finished: true, listening: true, output: "Here it is. YouTube is open and playing.", ..base }),
        ("answer", true, NotchRows { finished: true, on_card: true, output: "The newest video is a live recording.", ..base }),
        ("failed", true, NotchRows { failed: true, output: "I could not open the page because the internet is off.", ..base }),
        ("reply", true, NotchRows { show_compact_output: true, output: "Drew the house in Paint with a red roof and two windows.", ..base }),
    ]
}

pub(super) fn picture(open: bool, rows: &NotchRows<'_>, scale: f32) -> Option<Pixmap> {
    let (regular, bold) = (inter(false), inter(true));
    let mut layout = layout(rows, regular, bold);
    if !open {
        (layout.size, layout.mood) = (REST, Mood::Resting);
    }
    let open = if open { 1. } else { 0. };
    paint(&layout, layout.size, open, scale, &Motion::settled(&layout), NotchHit::None, regular, bold)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> NotchRows<'static> {
        samples().into_iter().find(|s| s.0 == name).unwrap().2
    }

    fn fitted(rows: &NotchRows<'_>) -> Layout {
        layout(rows, inter(false), inter(true))
    }

    #[test]
    fn the_notch_keeps_its_width() {
        let sizes: Vec<[f32; 2]> = samples().iter().map(|(_, _, rows)| fitted(rows).size).collect();
        assert!(sizes.iter().all(|s| s[0] == MAX_W), "the width never changes");
        assert_eq!(fitted(&sample("working")).size[1], ROW);
        assert_eq!(fitted(&sample("listening")).size[1], ROW);
        assert!(fitted(&sample("list")).size[1] > ROW + PART * 3., "the list opens below");
        assert!(fitted(&sample("asking")).size[1] > ROW);
        let long = "Reading every section of this very long page ".repeat(6);
        let rows = NotchRows { thinking: &long, ..sample("working") };
        assert!(fitted(&rows).size[0] <= MAX_W);
        for (name, open, rows) in samples() {
            let pixmap = picture(open, &rows, 2.).unwrap();
            assert!(pixmap.pixels().iter().any(|p| p.red() > 200 && p.green() < 80), "{name} has a face");
            if let Ok(dir) = std::env::var("BUADIVE_PREVIEW_DIR") {
                pixmap.save_png(std::path::Path::new(&dir).join(format!("notch-{name}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn a_small_ring_shows_that_something_is_watched() {
        let (regular, bold) = (inter(false), inter(true));
        let draw = |loader| {
            let mut layout = fitted(&NotchRows { loader, ..sample("resting") });
            (layout.size, layout.mood) = (REST, Mood::Resting);
            paint(&layout, REST, 0., 2., &Motion::settled(&layout), NotchHit::None, regular, bold).unwrap()
        };
        let (none, one) = (draw(None), draw(Some(0.)));
        assert!(one != draw(Some(0.5)), "it moves");
        let changed: Vec<usize> = none.pixels().iter().zip(one.pixels()).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i % 132).collect();
        assert!(!changed.is_empty() && changed.iter().all(|x| *x > 92), "only at the right side, away from the face");
        // The mouse on it says what is watched, and the button there ends that.
        let open = fitted(&sample("watched"));
        assert_eq!(open.text, "Watching your export");
        assert_eq!(open.hit(open.size, open.size[0] - 25., 21.), NotchHit::Stop);
        assert_eq!(fitted(&NotchRows { watched: Some("your export"), ..sample("working") }).text, "Comparing three bags", "a job comes first");
    }

    #[test]
    fn it_says_what_it_does() {
        let said = |rows: &NotchRows<'_>| {
            let (mood, text, _) = say(rows);
            (mood, text)
        };
        assert_eq!(said(&sample("working")), (Mood::Working, "Comparing three bags".into()));
        let quiet = NotchRows { thinking: "", activity: Activity::Reading, ..sample("working") };
        assert_eq!(said(&quiet), (Mood::Curious, "Reading".into()));
        assert_eq!(said(&NotchRows { speaking: true, ..quiet }).0, Mood::Listening);
        assert_eq!(said(&NotchRows { network_badge: Some("Trying again, 1 of 3"), ..quiet }).1, "Trying again, 1 of 3");
        let boot = NotchRows { activity: Activity::StartingCli, thinking: "First-time CLI", ..quiet };
        assert_eq!(said(&boot).1, "Getting ready");
        let step = NotchRows { activity: Activity::Acting, tools: "Opening youtube.com…", ..quiet };
        assert_eq!(said(&step).1, "Opening youtube.com…");
        assert_eq!(said(&sample("asking")), (Mood::Asking, "Send this to Sam?".into()));
        assert_eq!(said(&sample("done")), (Mood::Happy, "Here it is. YouTube is open and playing.".into()));
        assert_eq!(said(&sample("answer")).1, "Here is your answer");
        assert_eq!(said(&sample("failed")).0, Mood::Sorry);
        assert_eq!(said(&NotchRows { stopped: true, ..quiet }).1, "Stopped");
    }

    #[test]
    fn changes_are_smooth() {
        let working = fitted(&sample("working"));
        let mut motion = Motion::settled(&working);
        let step = |motion: &mut Motion, layout: &Layout| motion.update(0.016, layout, 1., false, (0., 0.), 0.);
        // More of the same sentence does not slide.
        let grown = NotchRows { thinking: "Comparing three bags by price", steps: (2, 3), ..sample("working") };
        step(&mut motion, &fitted(&grown));
        assert!(motion.is_still() && motion.text == "Comparing three bags by price");
        assert!(motion.filled > 1. && motion.filled < 1.5, "progress fills over several frames");
        let done = fitted(&sample("done"));
        step(&mut motion, &done);
        assert!(!motion.is_still() && motion.before == "Comparing three bags by price" && motion.text == done.text);
        (0..20).for_each(|_| step(&mut motion, &done));
        assert!(motion.is_still() && motion.face.mood() == Mood::Happy);
    }

    #[test]
    fn a_line_stays_long_enough_to_read() {
        let mut motion = Motion::settled(&fitted(&sample("working")));
        let mut pass = |rows: NotchRows<'static>, frames: usize| {
            let layout = fitted(&rows);
            (0..frames).for_each(|_| motion.update(0.016, &layout, 1., false, (0., 0.), 0.));
            motion.text.clone()
        };
        let quiet = NotchRows { thinking: "", activity: Activity::Verifying, ..sample("working") };
        assert_eq!(pass(NotchRows { thinking: "Opening the shop", ..quiet }, 1), "Opening the shop");
        assert_eq!(pass(quiet, 200), "Opening the shop", "a plain word does not wipe it out");
        assert_eq!(pass(NotchRows { thinking: "Reading prices", ..quiet }, 1), "Reading prices");
        assert_eq!(pass(NotchRows { thinking: "Adding to the cart", ..quiet }, 10), "Reading prices");
        assert_eq!(pass(NotchRows { thinking: "Adding to the cart", ..quiet }, 80), "Adding to the cart");
        assert_eq!(pass(NotchRows { partial: "no the", listening: true, ..quiet }, 1), "no the", "the user comes first");
        assert_eq!(pass(sample("failed"), 1), fitted(&sample("failed")).text);
    }

    #[test]
    fn clicks_land_on_what_is_drawn() {
        let asking = fitted(&sample("asking"));
        assert_eq!(asking.buttons.len(), 2);
        for (i, (a, _)) in asking.buttons.iter().enumerate() {
            assert_eq!(asking.hit(asking.size, (a.0 + a.2) / 2., (a.1 + a.3) / 2.), NotchHit::Button(i));
            assert!(a.2 < asking.size[0] && a.3 < asking.size[1]);
        }
        let working = fitted(&sample("working"));
        let [w, h] = working.size;
        assert_eq!(working.hit([w, h], w - 25., 21.), NotchHit::Stop);
        assert_eq!(working.hit([w, h], working.mic_x(w), 21.), NotchHit::Mic);
        assert_eq!(working.hit([w, h], 60., 21.), NotchHit::Body);
        assert_eq!(working.hit([w, h], w + 5., 21.), NotchHit::None);
        // Nothing runs, so there is no stop button, and the reply can be hidden.
        let reply = fitted(&sample("reply"));
        let hide = reply.hide_area(reply.size[0]);
        assert_eq!(reply.hit(reply.size, hide.0 + 10., hide.1 + 10.), NotchHit::HideOutput);
        assert!(!reply.stop);
    }

    #[test]
    fn a_long_question_wraps_above_its_buttons() {
        let long = "I found three trains that arrive before noon. Should I pick the one at 08:10, which is the cheapest?";
        let asked = fitted(&NotchRows { output: long, ..sample("asking") });
        assert!(!asked.question.1.is_empty() && asked.text == "I have a question");
        let long = "Here it is. YouTube is open and the newest live recording of the choir is playing in the first tab.";
        let done = fitted(&NotchRows { output: long, ..sample("done") });
        assert!(done.question.1.len() >= 2 && done.text == "Done" && done.buttons.is_empty());
        assert!(asked.buttons[0].0.1 >= asked.question.0 + asked.question.1.len() as f32 * LINE);
    }
}
