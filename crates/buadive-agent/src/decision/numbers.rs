//! Dive 3 Phase 3 zero-LLM `"Show numbers"` / `"Click number 7"` voice command engine
//! (inspired by OpenDive `numbers.js`). Executes numbered control clicks in <20 ms locally.

use buadive_cursor::{SomCandidate, MAX_SOM_BADGES};
use buadive_uia::UiSnapshot;
use parking_lot::Mutex;
use std::time::{Duration, Instant};

pub const NUMBER_OVERLAY_TTL: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NumberVoiceCommand {
    Show,
    Hide,
    Click(usize),
    /// Malformed or out-of-range number selection while numbers are active — cancel cleanly
    /// without guessing or forwarding to a model.
    Invalid,
}

fn parse_number_token(raw: &str) -> Option<usize> {
    let clean = raw
        .trim()
        .trim_start_matches('#')
        .replace('-', " ")
        .to_ascii_lowercase();
    if let Ok(n) = clean.parse::<usize>() {
        return (1..=MAX_SOM_BADGES).contains(&n).then_some(n);
    }
    let ones = [
        ("zero", 0usize),
        ("one", 1),
        ("two", 2),
        ("three", 3),
        ("four", 4),
        ("five", 5),
        ("six", 6),
        ("seven", 7),
        ("eight", 8),
        ("nine", 9),
        ("ten", 10),
        ("eleven", 11),
        ("twelve", 12),
        ("thirteen", 13),
        ("fourteen", 14),
        ("fifteen", 15),
        ("sixteen", 16),
        ("seventeen", 17),
        ("eighteen", 18),
        ("nineteen", 19),
    ];
    if let Some((_, v)) = ones.iter().find(|(w, _)| *w == clean) {
        return (*v >= 1 && *v <= MAX_SOM_BADGES).then_some(*v);
    }
    let tens = [("twenty", 20usize), ("thirty", 30), ("forty", 40)];
    let parts: Vec<&str> = clean.split_whitespace().collect();
    if let Some((_, t)) = tens.iter().find(|(w, _)| Some(*w) == parts.first().copied()) {
        let total = match parts.len() {
            1 => *t,
            2 => {
                let u = ones
                    .iter()
                    .find(|(w, v)| *w == parts[1] && *v >= 1 && *v <= 9)
                    .map(|(_, v)| *v)?;
                t + u
            }
            _ => return None,
        };
        return (1..=MAX_SOM_BADGES).contains(&total).then_some(total);
    }
    None
}

/// Parses spoken/typed number commands locally. Returns `None` for normal commands unrelated
/// to number badges.
pub fn parse_number_command(input: &str, overlay_active: bool) -> Option<NumberVoiceCommand> {
    let text = input
        .trim()
        .trim_end_matches(['.', '!', '?', ','])
        .to_ascii_lowercase();
    let text = text.strip_prefix("please ").unwrap_or(&text).trim();

    if matches!(text, "show numbers" | "show the numbers" | "number controls") {
        return Some(NumberVoiceCommand::Show);
    }
    if matches!(text, "hide numbers" | "hide the numbers" | "clear numbers") {
        return Some(NumberVoiceCommand::Hide);
    }
    let rest = text
        .strip_prefix("click number ")
        .or_else(|| text.strip_prefix("press number "))
        .or_else(|| text.strip_prefix("tap number "))
        .or_else(|| text.strip_prefix("click #"))
        .or_else(|| {
            if overlay_active {
                text.strip_prefix("click ")
                    .or_else(|| text.strip_prefix("press "))
                    .or_else(|| text.strip_prefix("number "))
            } else {
                None
            }
        });
    if let Some(arg) = rest {
        return Some(match parse_number_token(arg) {
            Some(n) => NumberVoiceCommand::Click(n),
            None => NumberVoiceCommand::Invalid,
        });
    }
    if overlay_active && matches!(text, "click" | "click number" | "number") {
        return Some(NumberVoiceCommand::Invalid);
    }
    None
}

/// Builds up to `MAX_SOM_BADGES` interactive candidates from a `UiSnapshot`.
pub fn build_som_candidates(snap: &UiSnapshot) -> Vec<SomCandidate> {
    snap.nodes
        .iter()
        .filter(|n| n.is_interactive() && n.is_enabled && !n.is_protected && !n.rect.is_empty())
        .take(MAX_SOM_BADGES)
        .enumerate()
        .map(|(i, n)| SomCandidate {
            index: i + 1,
            element_id: n.id.clone(),
            name: n.name.clone(),
            role: n.role.clone(),
            rect: (n.rect.left, n.rect.top, n.rect.right, n.rect.bottom),
        })
        .collect()
}

/// Stores the currently visible `"Show numbers"` overlay mapping with a strict 20s TTL.
#[derive(Default)]
pub struct NumberOverlayStore {
    inner: Mutex<Option<(isize, Instant, Vec<SomCandidate>)>>,
    /// The part of the screen in the picture that the planner saw last, and the size of that picture.
    picture: Mutex<Option<([i32; 4], [u32; 2])>>,
    /// The one before it. Planners sometimes answer with a position from that one.
    earlier: Mutex<Option<([i32; 4], [u32; 2])>>,
    /// The last picture itself, to find a moving thing again where the planner saw it.
    last_shot: Mutex<Option<(String, [i32; 4])>>,
}

impl NumberOverlayStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, hwnd: isize, items: Vec<SomCandidate>) {
        *self.inner.lock() = Some((hwnd, Instant::now() + NUMBER_OVERLAY_TTL, items));
    }

    pub fn set_picture(&self, shot: &buadive_cursor::ScreenshotResult) {
        let now = (
            [shot.orig_left, shot.orig_top, shot.orig_width, shot.orig_height],
            [shot.img_width.max(1), shot.img_height.max(1)],
        );
        *self.last_shot.lock() = Some((shot.base64_data.clone(), now.0));
        let last = self.picture.lock().replace(now);
        if last != Some(now) {
            *self.earlier.lock() = last;
        }
    }

    /// Turns a box in the last picture, `[left, top, right, bottom]`, into one on the screen.
    pub fn box_on_screen(&self, px: &serde_json::Value) -> anyhow::Result<(i32, i32, i32, i32)> {
        let side = |i: usize| px.get(i).and_then(|v| v.as_f64());
        let (Some(l), Some(t), Some(r), Some(b)) = (side(0), side(1), side(2), side(3)) else {
            anyhow::bail!("px needs [left,top,right,bottom] in the last picture.");
        };
        let Some(([left, top, width, height], [w, h])) = *self.picture.lock() else {
            anyhow::bail!("There is no picture yet for px. Take a screenshot first.");
        };
        let (w, h) = (w as f64, h as f64);
        anyhow::ensure!(r > l && b > t && l >= -1. && t >= -1. && r <= w + 1. && b <= h + 1.,
            "px [{l},{t},{r},{b}] is not a box [left,top,right,bottom] in the last picture, which is {w}x{h}.");
        let on_screen = |i: f64, from: i32, size: i32, of: f64| from + (i.clamp(0., of) * size as f64 / of).round() as i32;
        Ok((on_screen(l, left, width, w), on_screen(t, top, height, h),
            on_screen(r, left, width, w), on_screen(b, top, height, h)))
    }

    /// The last picture in grey.
    pub fn last_picture(&self) -> Option<buadive_cursor::anchor::Gray> {
        let (data, [left, top, width, height]) = self.last_shot.lock().clone()?;
        buadive_cursor::screenshot::decode_gray(&data, (left, top, left + width, top + height))
    }

    /// Turns `px`, a position in the last picture, into the `x` and `y` on the screen. Planners make
    /// mistakes in this sum. `None` when there is no `px`.
    pub fn with_screen_position(&self, args: &serde_json::Value) -> anyhow::Result<Option<serde_json::Value>> {
        let Some(px) = args.get("px").filter(|v| !v.is_null()) else { return Ok(None) };
        let at = |i: usize| px.get(i).and_then(|v| v.as_f64());
        let (Some(ix), Some(iy)) = (at(0), at(1)) else {
            return Ok(None);
        };
        // The example value, copied along with the id or name that is really meant.
        let named = args.get("id").or_else(|| args.get("name")).is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()));
        if named && ((ix, iy) == (0., 0.) || self.picture.lock().is_none()) {
            return Ok(None);
        }
        let Some(([left, top, width, height], [w, h])) = *self.picture.lock() else {
            anyhow::bail!("There is no picture yet for px. Use an id, or take a screenshot first.");
        };
        // Too far out for the last picture, but it fits the bigger one of the same place before it.
        let bigger = self.earlier.lock().filter(|(area, [bw, bh])| {
            *area == [left, top, width, height] && (ix > w as f64 || iy > h as f64) && ix <= *bw as f64 && iy <= *bh as f64
        });
        let [w, h] = bigger.map_or([w, h], |(_, size)| size);
        anyhow::ensure!(
            ix >= 0. && iy >= 0. && ix <= w as f64 && iy <= h as f64,
            "px ({ix},{iy}) is outside the last picture, which is {w}x{h}."
        );
        let mut args = args.clone();
        if let Some(map) = args.as_object_mut() {
            map.remove("px");
            // The middle of the picture's pixel, which stands for several on the screen.
            let on_screen = |i: f64, from: i32, size: i32, of: u32| {
                from + (((i + 0.5) * size as f64 / of as f64) as i32).min(size - 1)
            };
            map.insert("x".into(), on_screen(ix, left, width, w).into());
            map.insert("y".into(), on_screen(iy, top, height, h).into());
        }
        Ok(Some(args))
    }

    pub fn clear(&self) {
        *self.inner.lock() = None;
    }

    pub fn is_active(&self) -> bool {
        let mut g = self.inner.lock();
        if let Some((_, exp, _)) = *g {
            if Instant::now() < exp {
                return true;
            }
            *g = None;
        }
        false
    }

    pub fn resolve(&self, index: usize) -> Option<(isize, SomCandidate)> {
        let mut g = self.inner.lock();
        let (hwnd, exp, items) = g.as_ref()?;
        if Instant::now() >= *exp {
            *g = None;
            return None;
        }
        let item = items.iter().find(|c| c.index == index)?.clone();
        Some((*hwnd, item))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_in_a_picture_become_positions_on_the_screen() {
        let store = NumberOverlayStore::new();
        let args = serde_json::json!({"name": "Create", "px": [320, 90]});
        assert!(store.with_screen_position(&serde_json::json!({"px": [320, 90]})).is_err(), "nothing was seen yet");
        assert!(store.with_screen_position(&args).unwrap().is_none(), "the name is enough");
        *store.picture.lock() = Some(([-1920, 100, 1920, 1080], [640, 360]));
        let placed = store.with_screen_position(&args).unwrap().unwrap();
        assert_eq!(placed, serde_json::json!({"name": "Create", "x": -1920 + 961, "y": 100 + 271}));
        assert!(store.with_screen_position(&serde_json::json!({"px": [700, 90]})).is_err());
        assert!(store.with_screen_position(&serde_json::json!({"x": 5, "y": 6})).unwrap().is_none());
    }

    #[test]
    fn a_box_in_a_picture_becomes_one_on_the_screen() {
        let store = NumberOverlayStore::new();
        assert!(store.box_on_screen(&serde_json::json!([1, 2, 3, 4])).is_err(), "nothing was seen yet");
        *store.picture.lock() = Some(([100, 50, 1280, 720], [640, 360]));
        assert_eq!(store.box_on_screen(&serde_json::json!([10, 20, 60, 80])).unwrap(), (120, 90, 220, 210));
        assert!(store.box_on_screen(&serde_json::json!([60, 20, 10, 80])).is_err(), "inside out");
        assert!(store.box_on_screen(&serde_json::json!([10, 20, 700, 80])).is_err(), "outside");
    }

    #[test]
    fn parses_digits_words_and_rejects_out_of_range_numbers() {
        assert_eq!(parse_number_command("Show numbers.", false), Some(NumberVoiceCommand::Show));
        assert_eq!(parse_number_command("Hide the numbers", true), Some(NumberVoiceCommand::Hide));
        assert_eq!(parse_number_command("Click number 7", false), Some(NumberVoiceCommand::Click(7)));
        assert_eq!(parse_number_command("Click number twenty-three", false), Some(NumberVoiceCommand::Click(23)));
        assert_eq!(parse_number_command("Click seven", true), Some(NumberVoiceCommand::Click(7)));
        assert_eq!(parse_number_command("Click #48", false), Some(NumberVoiceCommand::Click(48)));
        // Out of range (0 or >48) -> Invalid, never guessed
        assert_eq!(parse_number_command("Click number 0", true), Some(NumberVoiceCommand::Invalid));
        assert_eq!(parse_number_command("Click number 99", true), Some(NumberVoiceCommand::Invalid));
        // Normal speech when inactive stays None
        assert_eq!(parse_number_command("Click Save", false), None);
    }

    #[test]
    fn store_resolves_active_badges_and_clears_cleanly() {
        let store = NumberOverlayStore::new();
        assert!(!store.is_active());
        store.set(
            55,
            vec![SomCandidate {
                index: 3,
                element_id: "e3".into(),
                name: "Submit".into(),
                role: "btn".into(),
                rect: (10, 10, 80, 40),
            }],
        );
        assert!(store.is_active());
        let (hwnd, cand) = store.resolve(3).unwrap();
        assert_eq!(hwnd, 55);
        assert_eq!(cand.element_id, "e3");
        assert!(store.resolve(4).is_none());
        store.clear();
        assert!(!store.is_active());
    }
}
