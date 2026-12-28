//! Reads the `draw` tool: a named drawing on a place of the screen, which can stick to what is there.
use anyhow::{anyhow, ensure, Result};
use buadive_cursor::annotate::parse_color;
use buadive_cursor::sketch::{Mark, Place, Sketch};
use buadive_uia::UiSnapshot;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::numbers::NumberOverlayStore;

type Edges = (i32, i32, i32, i32);

const MAX_MARKS: usize = 40;
const MAX_POINTS: usize = 400;
const MAX_WORDS: usize = 60;
/// How long a drawing stays that nobody asked to keep.
const STAY: Duration = Duration::from_secs(20);

/// Where each named drawing was put, so that new words for it need no place.
static PLACES: Mutex<Option<HashMap<String, (Edges, bool)>>> = Mutex::new(None);

pub fn forget(name: Option<&str>) {
    let mut places = PLACES.lock();
    match name {
        Some(name) => {
            if let Some(places) = places.as_mut() { places.remove(name); }
        }
        None => *places = None,
    }
}

pub fn parse(args: &Value, snap: Option<&UiSnapshot>, numbers: &NumberOverlayStore) -> Result<Vec<Sketch>> {
    let items: Vec<&Value> = match args.get("items").and_then(|v| v.as_array()) {
        Some(items) => items.iter().collect(),
        None => vec![args],
    };
    ensure!((1..=12).contains(&items.len()), "draw takes 1 to 12 drawings at once.");
    items.into_iter().enumerate().map(|(i, item)| sketch(item, i, snap, numbers)).collect()
}

fn sketch(item: &Value, index: usize, snap: Option<&UiSnapshot>, numbers: &NumberOverlayStore) -> Result<Sketch> {
    let text = |key: &str| item.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let flag = |key: &str| item.get(key).and_then(|v| v.as_bool());
    let name = text("name").map_or_else(|| format!("drawing {}", index + 1), str::to_lowercase);
    let known = PLACES.lock().as_ref().and_then(|places| places.get(&name).copied())
        .filter(|_| buadive_cursor::sketch::is_shown(&name));
    let mut found_in = None;
    let mut follow = flag("follow").unwrap_or(false);
    let at = if let Some(px) = item.get("px").filter(|v| !v.is_null()) {
        let at = numbers.box_on_screen(px)?;
        if follow { found_in = numbers.last_picture().map(Arc::new); }
        at
    } else if let Some(at) = text("at").or_else(|| text("id")) {
        let snap = snap.ok_or_else(|| anyhow!("There is no list of items yet. Use px."))?;
        let node = snap.find_node(Some(at), None).or_else(|| snap.find_node(None, Some(at)))
            .filter(|n| !n.rect.is_empty())
            .ok_or_else(|| anyhow!("'{at}' is not on the screen. Use an id from the current list, or px."))?;
        (node.rect.left, node.rect.top, node.rect.right, node.rect.bottom)
    } else if let Some((at, followed)) = known {
        follow = flag("follow").unwrap_or(followed);
        at
    } else {
        return Err(anyhow!("draw needs a place: \"px\":[left,top,right,bottom] in the last picture, or \"at\":\"e5\"."));
    };
    ensure!(at.2 - at.0 >= 4 && at.3 - at.1 >= 4, "The place to draw on is too small.");

    let marks = item.get("marks").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or_default();
    ensure!(!marks.is_empty(), "draw needs \"marks\".");
    ensure!(marks.len() <= MAX_MARKS, "At most {MAX_MARKS} marks in one drawing.");
    let mut out = Vec::new();
    for mark in marks {
        parse_mark(mark, &mut out)?;
    }
    let points: usize = out.iter().map(|m| if let Mark::Stroke { points, .. } = m { points.len() } else { 0 }).sum();
    ensure!(points <= MAX_POINTS, "At most {MAX_POINTS} points in one drawing.");
    let words: usize = out.iter()
        .map(|m| if let Mark::Write { text, .. } = m { text.split_whitespace().count() } else { 0 }).sum();
    ensure!(words <= MAX_WORDS, "At most {MAX_WORDS} words in one drawing. Say the rest with done.");

    PLACES.lock().get_or_insert_with(HashMap::new).insert(name.clone(), (at, follow));
    // What follows something is meant to stay with it.
    let stay = if flag("stay").unwrap_or(follow) { None } else { Some(STAY) };
    Ok(Sketch { name, at, follow, marks: out, stay, found_in })
}

fn parse_mark(mark: &Value, out: &mut Vec<Mark>) -> Result<()> {
    let text = |key: &str| mark.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let number = |key: &str| mark.get(key).and_then(|v| v.as_f64()).map(|v| v as f32).filter(|v| v.is_finite());
    let color = parse_color(text("color"));
    let width = number("width").unwrap_or(4.).clamp(1., 40.);
    let filled = mark.get("fill").and_then(|v| v.as_bool()).unwrap_or(false);
    if let Some(words) = text("write") {
        let place = match text("place").unwrap_or("right") {
            "above" => Place::Above,
            "below" => Place::Below,
            "left" => Place::Left,
            "inside" => Place::Inside,
            _ => Place::Right,
        };
        out.push(Mark::Write {
            text: words.to_owned(), place, color: text("color").map(|c| parse_color(Some(c))),
            size: number("size").unwrap_or(17.).clamp(11., 96.),
            plain: mark.get("plain").and_then(|v| v.as_bool()).unwrap_or(false),
        });
        return Ok(());
    }
    let mut stroke = |points: Vec<(f32, f32)>, filled: bool| out.push(Mark::Stroke { points, color, width, filled });
    if let Some(line) = mark.get("line").and_then(|v| v.as_array()) {
        let points: Vec<(f32, f32)> = line.iter().filter_map(|p| {
            let at = |i: usize| p.get(i).and_then(|v| v.as_f64()).filter(|v| (-300. ..=400.).contains(v));
            Some((at(0)? as f32 / 100., at(1)? as f32 / 100.))
        }).collect();
        ensure!(!points.is_empty() && points.len() == line.len(),
            "\"line\" is a list of [x,y] in percent of the place, such as [[0,50],[50,30],[100,50]].");
        stroke(points, filled);
        return Ok(());
    }
    match text("shape") {
        Some("circle" | "ellipse" | "oval") => stroke(ring(), filled),
        Some("box" | "rect" | "square") => {
            for (from, to) in [((0., 0.), (1., 0.)), ((1., 0.), (1., 1.)), ((1., 1.), (0., 1.)), ((0., 1.), (0., 0.))] {
                stroke(vec![from, to], false);
            }
        }
        Some("cross" | "x") => {
            stroke(vec![(0.1, 0.1), (0.9, 0.9)], false);
            stroke(vec![(0.9, 0.1), (0.1, 0.9)], false);
        }
        Some("check" | "tick") => {
            stroke(vec![(0.1, 0.55), (0.4, 0.9)], false);
            stroke(vec![(0.4, 0.9), (0.95, 0.1)], false);
        }
        Some("underline") => stroke(vec![(0., 1.06), (0.5, 1.1), (1., 1.04)], false),
        Some("strike") => stroke(vec![(0., 0.5), (1., 0.48)], false),
        Some("arrow") => {
            let (tail, tip, wings) = match text("from").unwrap_or("left") {
                "right" => ((1.7, 0.4), (1.05, 0.5), [(1.2, 0.35), (1.2, 0.65)]),
                "above" => ((0.4, -0.9), (0.5, -0.05), [(0.35, -0.3), (0.65, -0.3)]),
                "below" => ((0.4, 1.9), (0.5, 1.05), [(0.35, 1.3), (0.65, 1.3)]),
                _ => ((-0.7, 0.4), (-0.05, 0.5), [(-0.2, 0.35), (-0.2, 0.65)]),
            };
            stroke(vec![tail, tip], false);
            stroke(vec![wings[0], tip], false);
            stroke(vec![wings[1], tip], false);
        }
        other => return Err(anyhow!(
            "Unknown mark {}. Use \"line\":[[x,y]], \"shape\":\"circle|box|arrow|cross|check|underline\" or \"write\":\"words\".",
            other.unwrap_or("without line, shape or write"))),
    }
    Ok(())
}

/// A little further than once round, like a circle drawn by hand.
fn ring() -> Vec<(f32, f32)> {
    (0..=26).map(|i| {
        let turn = -1.9 + i as f32 / 25. * std::f32::consts::TAU;
        let r = 0.56 + i as f32 * 0.001;
        (0.5 + r * turn.cos(), 0.5 + r * turn.sin())
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn marks(mark: Value) -> Result<Vec<Mark>> {
        let mut out = Vec::new();
        parse_mark(&mark, &mut out).map(|()| out)
    }

    #[test]
    fn lines_are_in_percent_of_the_place() {
        let out = marks(json!({"line": [[0, 50], [50, 30], [100, 50]], "color": "black", "width": 7})).unwrap();
        let Mark::Stroke { points, color, width, filled } = &out[0] else { panic!() };
        assert_eq!(points.as_slice(), &[(0., 0.5), (0.5, 0.3), (1., 0.5)]);
        assert_eq!((*color, *width, *filled), ((17, 17, 17), 7., false));
        assert!(marks(json!({"line": [[0, 50], "x"]})).is_err());
        assert!(marks(json!({"line": [[90000, 50]]})).is_err());
    }

    #[test]
    fn words_and_shapes_are_read() {
        let out = marks(json!({"write": "Hello there", "place": "below"})).unwrap();
        assert!(matches!(&out[0], Mark::Write { text, place: Place::Below, color: None, .. } if text == "Hello there"));
        for shape in ["circle", "box", "arrow", "cross", "check", "underline"] {
            assert!(!marks(json!({"shape": shape})).unwrap().is_empty(), "{shape}");
        }
        assert!(marks(json!({"shape": "horse"})).is_err());
        assert!(marks(json!({})).is_err());
    }

    #[test]
    fn a_drawing_needs_a_place() {
        let numbers = NumberOverlayStore::new();
        let args = json!({"name": "nowhere", "marks": [{"write": "Hi"}]});
        assert!(parse(&args, None, &numbers).unwrap_err().to_string().contains("place"));
    }
}
