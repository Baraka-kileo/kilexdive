//! Click-through reply history. The panel exists only while messages are visible. An answer on its card, or a
//! question in a bubble, always comes first: the same words are never on the screen twice.
use crate::{
    panel::{Panel, escape_down, pump_messages},
    typography::{draw_text, fit, inter, measure_text},
};
use std::{
    collections::VecDeque,
    sync::{OnceLock, mpsc},
    time::{Duration, Instant},
};
use tiny_skia::{FillRule, Paint, Pixmap, Transform};

static TX: OnceLock<mpsc::Sender<Option<String>>> = OnceLock::new();

pub fn clear() {
    if let Some(tx) = TX.get() {
        let _ = tx.send(None);
    }
}

pub fn show(text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || run(rx));
        tx
    });
    let _ = tx.send(Some(text.chars().take(1500).collect()));
}

/// Whether the answer is shown somewhere else already.
fn taken() -> bool {
    crate::caption::area().is_some() || crate::bubble::bubble_area().is_some()
}

fn run(rx: mpsc::Receiver<Option<String>>) {
    while let Ok(first) = rx.recv() {
        let Some(first) = first else { continue };
        // The card of the same answer may be on its way.
        std::thread::sleep(Duration::from_millis(250));
        if taken() {
            continue;
        }
        let Ok(panel) = Panel::new("BUADiveBubbles", "BUA Dive Answer") else {
            continue;
        };
        let mut history = VecDeque::from([first]);
        loop {
            let Some((x, y)) = crate::cursor_pos() else {
                break;
            };
            let Some((left, top, right, bottom)) = crate::panel::monitor_at(x, y) else {
                break;
            };
            let width = (right - left - 32).clamp(140, 390);
            let Some(image) = render(&history, width) else {
                break;
            };
            // Notes lie in the same corner. The messages go above them.
            let (x, high) = (right - width - 16, image.height() as i32);
            let mut y = bottom - high - 64;
            let mut notes = crate::slips::areas();
            notes.sort_by_key(|n| -n.3);
            for n in notes.into_iter().filter(|n| n.2 > x && n.0 < right) {
                if n.1 < y + high && n.3 > y { y = n.1 - high - 10; }
            }
            panel.present(
                x,
                y.max(top),
                &image,
                1.,
            );
            panel.set_visible(true);
            let end = Instant::now() + Duration::from_secs(18);
            loop {
                pump_messages();
                if taken() || Instant::now() >= end || (escape_down() && !crate::is_synthetic_escape_active())
                {
                    history.clear();
                    break;
                }
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(Some(text)) => {
                        if history.len() == 4 {
                            history.pop_front();
                        }
                        history.push_back(text);
                        break;
                    }
                    Ok(None) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        history.clear();
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            if history.is_empty() {
                break;
            }
        }
        panel.set_visible(false);
    }
}

fn render(history: &VecDeque<String>, width: i32) -> Option<Pixmap> {
    let font = inter(false)?;
    let limit = (width - 32) as f32;
    let mut groups = Vec::new();
    let mut height = 0;
    for msg in history {
        let mut lines = vec![String::new()];
        for word in msg.split_whitespace() {
            let line = lines.last_mut()?;
            let longer = format!("{line} {word}");
            if !line.is_empty() && measure_text(&longer, 15., Some(font)) > limit {
                if lines.len() == 4 {
                    let last = lines.last_mut()?;
                    *last = format!("{}...", fit(last, 15., Some(font), limit - 16.));
                    break;
                }
                lines.push(fit(word, 15., Some(font), limit));
            } else {
                *line = fit(longer.trim_start(), 15., Some(font), limit);
            }
        }
        height += 28 + lines.len() as u32 * 21;
        groups.push(lines);
    }
    let mut image = Pixmap::new(width as u32, height)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(16, 24, 26, 238);
    let mut y = 0;
    for lines in groups {
        let h = 20 + lines.len() as i32 * 21;
        let path = crate::annotate::rounded_rect(0., y as f32, width as f32, h as f32, 16.)?;
        image.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        for (i, line) in lines.iter().enumerate() {
            draw_text(
                &mut image,
                font,
                line,
                15.,
                16,
                y + 26 + i as i32 * 21,
                crate::caption::WHITE,
            );
        }
        y += h + 8;
    }
    Some(image)
}

#[test]
fn four_messages_fit_with_transparent_gaps() {
    let msgs = VecDeque::from(["one".into(), "two".into(), "three".into(), "four".into()]);
    let image = render(&msgs, 340).unwrap();
    assert_eq!(image.height(), 196);
    assert_eq!(image.pixel(90, 44).unwrap().alpha(), 0);
    assert!(image.pixel(90, 50).unwrap().alpha() > 0);
}
