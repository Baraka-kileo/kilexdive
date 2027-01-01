//! The character on Home: the same living face as in the bar. It looks at the mouse, listens, thinks, is happy
//! or sorry, and falls asleep when nothing happens. Only its picture changes, so the window is not built again.
use super::*;
use buadive_agent::harness::{Activity, LiveStatus};
use buadive_cursor::face::{Face, Mood};
use std::sync::atomic::AtomicUsize;
use std::sync::LazyLock;
use std::time::Instant;

const SIDE: u32 = 200;
static PICTURE: LazyLock<rune::Pixels> = LazyLock::new(|| drawn(&Face::new(Mood::Resting)));
static POKED: AtomicBool = AtomicBool::new(false);
/// How many letters are in the box. It looks down while they change.
static LETTERS: AtomicUsize = AtomicUsize::new(0);

fn bytes(face: &Face) -> Vec<u8> {
    let Some(mut map) = tiny_skia::Pixmap::new(SIDE, SIDE) else { return Vec::new() };
    // Room above for the happy hop.
    face.draw(&mut map, SIDE as f32 / 2., SIDE as f32 * 0.57, SIDE as f32 * 0.3);
    map.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect()
}

fn drawn(face: &Face) -> rune::Pixels { rune::Pixels::from_rgba(SIDE, SIDE, bytes(face)) }

/// What it feels goes by. Times are in seconds.
#[derive(Clone, Copy, Default)]
struct Now {
    listening: bool,
    running: bool,
    activity: Activity,
    asking: bool,
    stopped: bool,
    succeeded: bool,
    /// Since the last job ended.
    ended: Option<f32>,
    poked: Option<f32>,
    typed: Option<f32>,
    /// Since the mouse moved.
    still: f32,
}

fn feels(n: Now) -> Mood {
    let within = |since: Option<f32>, secs: f32| since.is_some_and(|s| s < secs);
    if within(n.poked, 2.2) { return Mood::Happy; }
    if n.running {
        return match n.activity {
            Activity::Thinking | Activity::StartingCli => Mood::Thinking,
            Activity::Reading => Mood::Curious,
            _ => Mood::Working,
        };
    }
    if n.asking && within(n.ended, 30.) { return Mood::Asking; }
    if n.stopped && within(n.ended, 2.5) { return Mood::Surprised; }
    if within(n.ended, 6.) && !n.asking && !n.stopped { return if n.succeeded { Mood::Happy } else { Mood::Sorry }; }
    if n.listening { return Mood::Listening; }
    // Its eyes follow what it is shown in this one.
    if within(n.typed, 2.5) || n.still < 4. { return Mood::Working; }
    if n.still > 45. { Mood::Sleepy } else { Mood::Resting }
}

fn now_of(live: &LiveStatus, listening: bool) -> Now {
    let ended = live.output_updated_at.filter(|_| !live.running && !live.output_text.trim().is_empty()).map(|at| at.elapsed().as_secs_f32());
    Now { listening, running: live.running, activity: live.activity, asking: !live.question.is_empty(), stopped: live.output_text.trim().eq_ignore_ascii_case("Cancelled by user."),
        succeeded: live.succeeded, ended, ..Default::default() }
}

/// Where the eyes go for something that is this far from it.
fn towards(dx: f32, dy: f32) -> (f32, f32) {
    let far = dx.hypot(dy).max(1.);
    let much = (far / 260.).min(1.);
    (dx / far * much, dy / far * much)
}

pub(super) fn living(s: &CompanionState, key: &'static str, size: f32) -> El {
    LETTERS.store(s.goal_edit.text.chars().count(), Ordering::Relaxed);
    // Pictures of the pages and tests have nothing that moves it.
    let picture = if s.deps.is_some() { PICTURE.clone() } else {
        drawn(&Face::new(feels(Now { still: 20., ..now_of(&s.live_status, s.voice_ui.listening) })))
    };
    el().key(key).size(size, size).pixels_fit(&picture, rune::SurfaceFit::Fit).role("button").label("Say hello")
        .on_press(|_: &mut CompanionState| POKED.store(true, Ordering::Relaxed))
}

/// The middle of the character on the screen, or `None` while the window cannot be seen.
#[cfg(windows)]
fn place() -> Option<(f32, f32)> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect, IsIconic, IsWindowVisible};
    unsafe {
        let hwnd = FindWindowW(PCWSTR::null(), w!("Doable")).ok().filter(|h| !h.0.is_null())?;
        let mut r = RECT::default();
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() { return None; }
        GetWindowRect(hwnd, &mut r).ok()?;
        let (wide, tall) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
        Some((r.left as f32 + wide * 0.6, r.top as f32 + tall * 0.24))
    }
}
#[cfg(not(windows))]
fn place() -> Option<(f32, f32)> { Some((0., 0.)) }

/// Moves it for as long as the app runs. It rests while Home is not in view.
pub(super) async fn live(deps: Arc<AppDeps>) {
    let mut face = Face::new(Mood::Resting);
    let (mut last, mut beat) = (Instant::now(), 0u32);
    let (mut now, mut middle, mut voice) = (Now::default(), None, 0f32);
    let mut mouse = (0, 0);
    let (mut moved, mut letters) = (Instant::now(), 0);
    let (mut typed, mut poked): (Option<Instant>, Option<Instant>) = (None, None);
    while !deps.quit_signal.load(Ordering::SeqCst) {
        if !PICTURE_SEEN.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(250)).await;
            (last, beat) = (Instant::now(), 0);
            continue;
        }
        if beat % 5 == 0 {
            middle = place();
            now = now_of(&deps.harness.status(), deps.voice.is_listening());
            voice = (deps.voice.ui_state().rms_level * 12.).min(1.);
        }
        beat = beat.wrapping_add(1);
        let Some(middle) = middle else { tokio::time::sleep(Duration::from_millis(250)).await; beat = 0; continue };
        let at = buadive_cursor::cursor_pos().unwrap_or(mouse);
        if at != mouse { (mouse, moved) = (at, Instant::now()); }
        let count = LETTERS.load(Ordering::Relaxed);
        if count != letters { (letters, typed) = (count, Some(Instant::now())); }
        if POKED.swap(false, Ordering::Relaxed) { poked = Some(Instant::now()); }
        let since = |t: Option<Instant>| t.map(|t| t.elapsed().as_secs_f32());
        (now.poked, now.typed, now.still) = (since(poked), since(typed), moved.elapsed().as_secs_f32());
        let look = if !now.running && now.typed.is_some_and(|s| s < 2.5) { (0., 0.9) } else {
            let (x, y) = if now.running { buadive_cursor::pointer_position().unwrap_or(mouse) } else { mouse };
            towards(x as f32 - middle.0, y as f32 - middle.1)
        };
        let mood = feels(now);
        face.update(last.elapsed().as_secs_f32(), mood, look, voice, buadive_voice::is_speaking());
        last = Instant::now();
        PICTURE.set(SIDE, SIDE, bytes(&face));
        // Breathing needs fewer pictures than moving.
        tokio::time::sleep(Duration::from_millis(if matches!(mood, Mood::Resting | Mood::Sleepy) { 66 } else { 33 })).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_feels_what_happens() {
        let calm = Now { still: 20., ..Now::default() };
        for (now, mood) in [
            (calm, Mood::Resting), (Now { still: 60., ..calm }, Mood::Sleepy), (Now { still: 1., ..calm }, Mood::Working), (Now { typed: Some(1.), ..calm }, Mood::Working),
            (Now { listening: true, still: 1., ..calm }, Mood::Listening), (Now { poked: Some(0.5), still: 60., ..calm }, Mood::Happy),
            (Now { running: true, activity: Activity::Thinking, ..calm }, Mood::Thinking), (Now { running: true, activity: Activity::Reading, ..calm }, Mood::Curious),
            (Now { running: true, activity: Activity::Acting, ended: Some(1.), ..calm }, Mood::Working),
            (Now { ended: Some(2.), succeeded: true, ..calm }, Mood::Happy), (Now { ended: Some(2.), ..calm }, Mood::Sorry), (Now { ended: Some(20.), ..calm }, Mood::Resting),
            (Now { ended: Some(2.), stopped: true, ..calm }, Mood::Surprised), (Now { ended: Some(9.), asking: true, ..calm }, Mood::Asking),
        ] { assert_eq!(feels(now), mood); }
    }

    #[test]
    fn it_looks_to_the_mouse_and_can_be_seen() {
        let (x, y) = towards(-900., 0.);
        assert!(x < -0.9 && y.abs() < 0.01);
        assert!(towards(30., 0.).0 < 0.2, "close by, the eyes stay nearly in the middle");
        let look = |to: (f32, f32)| { let mut face = Face::new(Mood::Working); for _ in 0..30 { face.update(0.033, Mood::Working, to, 0., false); } bytes(&face) };
        let (left, right) = (look((-1., 0.)), look((1., 0.)));
        assert_eq!(left.len(), (SIDE * SIDE * 4) as usize);
        assert!(left != right && left.chunks(4).filter(|p| p[3] > 200).count() > 5000);
    }
}
