use anyhow::{anyhow, Result};
use buadive_agent::{AgentHarness, harness::{Activity, LiveStatus}};
use buadive_core::{AppConfig, NotchMode, SteeringHub};
use buadive_voice::VoiceEngine;
use fontdue::Font;
use buadive_cursor::typography::{inter, advance, draw_text};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{
    Color, FillRule, FilterQuality, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint,
    Stroke, Transform,
};
#[cfg(windows)]
#[path = "notch/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "notch/macos.rs"]
mod platform;
#[path = "notch/compact.rs"]
mod compact;

#[cfg(target_os = "macos")]
pub use platform::attach;
pub use platform::{rebind, registered, release_shortcut, wake};
use platform::{ensure_timer, escape_down, follow_display, hide, home, present, run_notch_window, Window};

/// Sleek, compact MacBook-Pro–style Dynamic Notch dimensions (logical px, DPI-scaled cleanly).
const IDLE_W: i32 = 166;
const IDLE_H: i32 = 26;
const EXP_W: i32 = 492;
const EXP_BASE_H: i32 = 114;
const ROW1_Y0: f32 = 6.0;
const ROW1_H: f32 = 28.0;
const ROW_H: f32 = 24.0;
const EXPAND_PAD_TOP: f32 = 4.0;
const EXPAND_LINE_H: f32 = 15.5;
const EXPAND_PAD_BOT: f32 = 10.0;
const MAX_EXPAND_LINES: usize = 7;

/// Keep notch gently visible for 14s after BUADive finishes answering so the user can read Output!
const OUTPUT_HOLD_SECS: u64 = 14;
/// How long the end of a job is shown.
const ENDING: Duration = Duration::from_secs(5);
const STOPPED: Duration = Duration::from_millis(900);
/// The face at rest dozes off after this long, and then stands still so that it costs nothing.
const DOZE: Duration = Duration::from_secs(20);

static LENS_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Whether the tray icon is up. Without it, a window hidden to the tray could not be reopened.
static TRAY_READY: AtomicBool = AtomicBool::new(false);

pub fn tray_ready() -> bool {
    TRAY_READY.load(Ordering::Acquire)
}

pub struct NotchShared {
    pub harness: AgentHarness,
    pub voice: VoiceEngine,
    pub hub: SteeringHub,
    pub config: Arc<RwLock<AppConfig>>,
    pub open_companion: Arc<AtomicBool>,
    pub quit: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TrayCommand {
    Open,
    Quit,
}

impl TrayCommand {
    /// Menu item identifier. Windows reports 0 when the menu is dismissed.
    fn id(self) -> usize {
        match self {
            TrayCommand::Open => 1,
            TrayCommand::Quit => 2,
        }
    }

    fn from_id(id: usize) -> Option<Self> {
        [TrayCommand::Open, TrayCommand::Quit].into_iter().find(|c| c.id() == id)
    }

    /// Hands the request to the companion, which owns the app window and the exit path.
    fn signal(self, open_companion: &AtomicBool, quit: &AtomicBool) {
        match self {
            TrayCommand::Open => open_companion.store(true, Ordering::SeqCst),
            TrayCommand::Quit => quit.store(true, Ordering::SeqCst),
        }
    }
}

#[derive(Clone, Copy)]
struct NotchRows<'a> {
    flash: Option<(&'a str, f32)>,
    activity: Activity,
    clock: &'a str,
    seconds: f32,
    speech: &'a str,
    partial: &'a str,
    thinking: &'a str,
    tools: &'a str,
    tool_history: &'a [String],
    output: &'a str,
    show_compact_output: bool,
    network_badge: Option<&'a str>,
    cli_startup: Option<&'a str>,
    speaking: bool,
    running: bool,
    listening: bool,
    /// Parts of the job that are done, and all of them.
    steps: (usize, usize),
    /// Labels of the answers to the question in `output`. Empty when nothing is asked.
    question: &'a [String],
    /// A job just ended, well or not. `output` says how.
    finished: bool,
    failed: bool,
    /// The answer is on the screen already, so the notch only points out that it is there.
    on_card: bool,
    stopped: bool,
    /// Where the pink pointer is, seen from the notch, from -1 to 1.
    look: (f32, f32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NotchHit {
    None,
    Stop,
    HideOutput,
    ToggleMode,
    Mic,
    Button(usize),
}

#[derive(Clone, Copy, Default)]
struct RowGeometry {
    row_y: [(f32, f32); 4],
    detail_y: (f32, f32),
    total_h: f32,
}

struct NotchWindowState {
    shared: Arc<NotchShared>,
    font_bold: Option<&'static Font>,
    font_reg: Option<&'static Font>,
    expanded: bool,
    anim_progress: f32,
    extra_h: f32,
    extra_vel: f32,
    expanded_row: Option<usize>,
    hovered_row: Option<usize>,
    hovered_stop: bool,
    /// What the mouse is over in the compact notch.
    hovered: NotchHit,
    tracking_mouse: bool,
    dismissed_output_at: Option<Instant>,
    animation_origin: Instant,
    mic_until: Option<Instant>,
    last_tick: Instant,
    velocity: f32,
    scale: f32,
    /// Current width and height of the compact notch in units, and how fast they change.
    size: [f32; 2],
    size_vel: [f32; 2],
    /// What the compact notch showed last, for clicks. `None` while the detailed one is shown.
    layout: Option<compact::Layout>,
    motion: compact::Motion,
    /// Since when nothing happens.
    idle_since: Option<Instant>,
    /// The user is speaking during a job.
    interrupted: bool,
    /// When the last result that was said aloud was published.
    spoken: Option<Instant>,
    wave: [f32; 16],
    timer_running: bool,
    stop_flash_until: Option<Instant>,
    /// When the reply last written on the screen was published.
    caption: Option<Instant>,
    /// How much of an unfinished answer has been sent to the screen.
    drafted: usize,
}

static NOTCH_STATE: OnceLock<Arc<parking_lot::Mutex<Option<NotchWindowState>>>> = OnceLock::new();

fn state_slot() -> &'static Arc<parking_lot::Mutex<Option<NotchWindowState>>> {
    NOTCH_STATE.get_or_init(|| Arc::new(parking_lot::Mutex::new(None)))
}

fn bua_logo_pixmap() -> &'static Pixmap {
    static LOGO: OnceLock<Pixmap> = OnceLock::new();
    LOGO.get_or_init(|| {
        let raw = include_bytes!(concat!(env!("OUT_DIR"), "/logo.rgba"));
        let mut pix = Pixmap::new(256, 256).expect("256x256 logo pixmap");
        let dst = pix.data_mut();
        // Convert straight RGBA (from build.rs) -> premultiplied RGBA (required by tiny_skia!)
        for (s, d) in raw.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = s[3] as u16;
            d[0] = ((s[0] as u16 * a + 127) / 255) as u8;
            d[1] = ((s[1] as u16 * a + 127) / 255) as u8;
            d[2] = ((s[2] as u16 * a + 127) / 255) as u8;
            d[3] = s[3];
        }
        pix
    })
}

/// Spawns the native MacBook Pro–style Dynamic Notch overlay on a dedicated UI thread.
/// Uses zero idle CPU/GPU when collapsed and idle.
pub fn spawn_dynamic_notch(shared: Arc<NotchShared>) -> Result<()> {
    *state_slot().lock() = Some(NotchWindowState {
        shared: Arc::clone(&shared),
        font_bold: inter(true),
        font_reg: inter(false),
        expanded: false,
        anim_progress: 0.0,
        extra_h: 0.0,
        extra_vel: 0.0,
        expanded_row: None,
        hovered_row: None,
        hovered_stop: false,
        hovered: NotchHit::None,
        tracking_mouse: false,
        dismissed_output_at: None,
        animation_origin: Instant::now(),
        mic_until: None,
        last_tick: Instant::now(),
        velocity: 0.0,
        scale: 1.0,
        size: compact::REST,
        size_vel: [0.0; 2],
        layout: None,
        motion: compact::Motion::new(buadive_cursor::face::Mood::Resting),
        idle_since: None,
        interrupted: false,
        spoken: None,
        wave: [0.0; 16],
        timer_running: false,
        stop_flash_until: None,
        caption: None,
        drafted: 0,
    });

    std::thread::Builder::new()
        .name("buadive-dynamic-notch".into())
        .spawn(move || {
            if let Err(e) = run_notch_window(shared) {
                tracing::warn!("Dynamic Notch thread exited: {e:#}");
            }
        })?;
    Ok(())
}

fn toggle_mic(hwnd: Window) {
    if let Some(st) = state_slot().lock().as_mut() {
        let on = st.shared.voice.toggle_listening();
        st.mic_until = Some(Instant::now() + Duration::from_millis(1400));
        if on {
            // DIVE2 §1: Trigger concurrent UIA, readiness, and network preparation on mic activation!
            st.shared.hub.send(buadive_core::SteerEvent::prepare_session(""));
        } else {
            st.expanded_row = None;
        }
        st.last_tick = Instant::now();
        ensure_timer(hwnd, st, true);
    }
}

fn trigger_dive_lens_point(hwnd: Window) {
    let Some((x, y)) = buadive_cursor::cursor_pos() else { return };
    if let Some(st) = state_slot().lock().as_mut() {
        let rev = LENS_REV.fetch_add(1, Ordering::Relaxed);
        let sel = st.shared.harness.lens.append_gesture(
            buadive_cursor::LensGesture::Point { x, y },
            buadive_cursor::LensMode::ShowMe,
            rev,
        );
        let _ = sel.show_preview();
        st.shared
            .harness
            .set_status_text("Dive Lens pinned · ask or act (Esc to clear)");
        st.shared
            .hub
            .send(buadive_core::SteerEvent::prepare_session(""));
        if !st.shared.voice.is_listening() && st.shared.voice.ui_state().ready {
            st.shared.voice.start_listening();
        }
        st.last_tick = Instant::now();
        ensure_timer(hwnd, st, true);
    }
}

fn toggle_notch_mode(hwnd: Window) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    let next_mode = {
        let mut cfg = st.shared.config.write();
        cfg.notch_mode = cfg.notch_mode.toggled();
        let _ = cfg.save();
        cfg.notch_mode
    };
    if next_mode == NotchMode::Compact {
        st.expanded_row = None;
    }
    st.last_tick = Instant::now();
    ensure_timer(hwnd, st, true);
    drop(guard);
    render_and_present(hwnd);
}

/// Writes each reply on the screen as it arrives, and clears it when the next task starts. Questions
/// go in the notch, and "Opened YouTube" is not worth covering the screen for.
fn update_caption(st: &mut NotchWindowState) {
    let live = st.shared.harness.status();
    let on = st.shared.config.read().shows_answers_on_screen();
    let draft = live.draft_text.trim();
    if on && !draft.is_empty() {
        if buadive_agent::is_receipt(draft) {
            return;
        }
        if draft.len() != st.drafted {
            st.drafted = draft.len();
            buadive_cursor::stream_caption(draft);
        }
        return;
    }
    let text = live.output_text.trim();
    let latest = live.output_updated_at.filter(|_| {
        on && !text.is_empty() && !live.output_quiet && live.question.is_empty() && !buadive_agent::is_receipt(text)
    });
    if latest == st.caption && st.drafted == 0 {
        return;
    }
    // A draft that ends without a new reply was withdrawn, so it is cleared.
    let new = latest.filter(|_| latest != st.caption);
    (st.caption, st.drafted) = (latest, 0);
    match new {
        Some(_) => buadive_cursor::show_caption(text, buadive_cursor::reading_time(text)),
        None => buadive_cursor::clear_caption(),
    }
}

/// Returns whether the agent's latest output should be shown in the compact output drawer.
/// Stays visible once emitted until the user clicks Hide (or Stop); any newer output automatically
/// replaces an unhidden one or re-expands the notch height when previously hidden.
/// Never pops open for user-triggered cancel notices (`"Cancelled by user."`).
fn is_compact_output_visible(
    output_text: &str,
    output_updated_at: Option<Instant>,
    dismissed_output_at: Option<Instant>,
) -> bool {
    let trimmed = output_text.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("Cancelled by user.")
        || trimmed.eq_ignore_ascii_case("Stopped by user.")
    {
        return false;
    }
    output_updated_at.is_some_and(|at| dismissed_output_at != Some(at))
}

/// The stop button of the detailed notch.
fn stop_icon_bounds(anim_progress: f32) -> (f32, f32, f32, f32) {
    let w = IDLE_W as f32 + (EXP_W - IDLE_W) as f32 * anim_progress;
    // Compact 24x24 circular stop icon button on top-right (Row 1), with generous click target
    let cx = w - 22.0;
    let cy = ROW1_Y0 + ROW1_H * 0.5;
    (cx - 20.0, cy - 17.0, cx + 20.0, cy + 17.0)
}

fn compute_row_geometry(expanded_row: Option<usize>, extra_h: f32) -> RowGeometry {
    let mut g = RowGeometry::default();
    let mut y = ROW1_Y0;
    for r in 0..4 {
        let rh = if r == 0 { ROW1_H } else { ROW_H };
        g.row_y[r] = (y, y + rh);
        y += rh;
        if expanded_row == Some(r) && extra_h > 1.0 {
            g.detail_y = (y, y + extra_h);
            y += extra_h;
        }
    }
    g.total_h = (EXP_BASE_H as f32) + extra_h;
    g
}

fn hit_test_expanded(st: &NotchWindowState, client_x: i32, client_y: i32) -> NotchHit {
    if st.anim_progress < 0.75 {
        return NotchHit::None;
    }
    let lx = client_x as f32 / st.scale.max(0.5);
    let ly = client_y as f32 / st.scale.max(0.5);
    if let Some(layout) = &st.layout {
        return layout.hit(st.size, lx, ly);
    }
    // Always show / hit-test the Stop kill-switch button whenever a task is running OR mic is listening!
    if st.shared.harness.status().running || st.shared.voice.is_listening() {
        let (sx0, sy0, sx1, sy1) = stop_icon_bounds(st.anim_progress);
        if lx >= sx0 && lx <= sx1 && ly >= sy0 && ly <= sy1 {
            return NotchHit::Stop;
        }
    }
    let g = compute_row_geometry(st.expanded_row, st.extra_h);
    if lx >= 0.0 && lx <= EXP_W as f32 && ly >= 0.0 && ly <= g.total_h {
        return NotchHit::ToggleMode;
    }
    NotchHit::None
}

impl NotchWindowState {
    fn clear_hover(&mut self) {
        self.hovered_row = None;
        self.hovered_stop = false;
        self.hovered = NotchHit::None;
    }
}

fn update_hover(st: &mut NotchWindowState, client_x: i32, client_y: i32) {
    st.clear_hover();
    if !st.expanded {
        return;
    }
    st.hovered = hit_test_expanded(st, client_x, client_y);
    st.hovered_stop = st.hovered == NotchHit::Stop;
    st.hovered_row = (st.hovered == NotchHit::ToggleMode).then_some(0);
}

fn handle_notch_click(hwnd: Window, x: i32, y: i32) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    if st.expanded {
        match hit_test_expanded(st, x, y) {
            NotchHit::Stop => {
                let live = st.shared.harness.status();
                let _ = buadive_cursor::emergency_release_all_inputs();
                st.shared.hub.request_cancel();
                st.shared.voice.stop_listening();
                buadive_voice::stop_speaking();
                st.shared.harness.lens.clear();
                st.expanded_row = None;
                st.clear_hover();
                st.dismissed_output_at = live.output_updated_at;
                if live.running {
                    st.shared.harness.set_status_text("Stopping…");
                }
                st.stop_flash_until = Some(Instant::now() + STOPPED);
                st.last_tick = Instant::now();
                ensure_timer(hwnd, st, true);
                drop(guard);
                render_and_present(hwnd);
            }
            NotchHit::HideOutput => {
                let live = st.shared.harness.status();
                st.dismissed_output_at = live.output_updated_at;
                st.clear_hover();
                st.last_tick = Instant::now();
                ensure_timer(hwnd, st, true);
                drop(guard);
                render_and_present(hwnd);
            }
            NotchHit::Mic => {
                drop(guard);
                toggle_mic(hwnd);
            }
            NotchHit::Button(i) => {
                let live = st.shared.harness.status();
                let Some(label) = live.question.get(i).cloned() else { return };
                st.dismissed_output_at = live.output_updated_at;
                st.clear_hover();
                let words = label.split_whitespace().count();
                st.shared.hub.send(
                    buadive_core::SteerEvent::text_final(label, words).in_session(buadive_voice::next_session()),
                );
                st.last_tick = Instant::now();
                ensure_timer(hwnd, st, true);
            }
            NotchHit::ToggleMode => {
                let live = st.shared.harness.status();
                let listening = st.shared.voice.is_listening();
                let view = View::new(st);
                // A question waits for one of its buttons or for the user's voice.
                if view.asking {
                    return;
                }
                let has_out = view.drawer || view.fresh;
                // If only passively showing first-time CLI boot while idle, clicking starts mic
                if !live.running && !listening && !has_out {
                    drop(guard);
                    toggle_mic(hwnd);
                    return;
                }
                // Click toggles cleanly between Compact and Full Original Detailed Notch!
                {
                    let mut cfg = st.shared.config.write();
                    cfg.notch_mode = cfg.notch_mode.toggled();
                    let _ = cfg.save();
                }
                st.expanded_row = None;
                st.clear_hover();
                st.last_tick = Instant::now();
                ensure_timer(hwnd, st, true);
                drop(guard);
                render_and_present(hwnd);
            }
            NotchHit::None => {}
        }
    } else {
        drop(guard);
        toggle_mic(hwnd);
    }
}

fn expanded_detail_lines(
    row_idx: usize,
    rows: &NotchRows<'_>,
    font: Option<&Font>,
    scale: f32,
) -> Vec<String> {
    let max_w = (EXP_W as f32 - 36.0) * scale;
    let font_px = 11.5 * scale;
    let source = match row_idx {
        0 => rows.speech.to_string(),
        1 => rows.thinking.to_string(),
        2 => {
            if rows.tool_history.is_empty() {
                rows.tools.to_string()
            } else {
                rows.tool_history
                    .iter()
                    .rev()
                    .take(MAX_EXPAND_LINES)
                    .rev()
                    .map(|item| format!("· {}", item))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        _ => rows.output.to_string(),
    };
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return vec!["(empty)".to_string()];
    }
    wrap_text_lines(trimmed, font, font_px, max_w, MAX_EXPAND_LINES)
}

fn target_extra_height(
    expanded_row: Option<usize>,
    rows: &NotchRows<'_>,
    font: Option<&Font>,
    scale: f32,
) -> f32 {
    let Some(r) = expanded_row else {
        return 0.0;
    };
    let lines = expanded_detail_lines(r, rows, font, scale);
    let n = lines.len().clamp(1, MAX_EXPAND_LINES) as f32;
    EXPAND_PAD_TOP + n * EXPAND_LINE_H + EXPAND_PAD_BOT
}

/// Critically damped movement towards `target`.
fn spring(at: &mut f32, speed: &mut f32, target: f32, rate: f32, dt: f32) {
    let off = *at - target;
    let decay = (-rate * dt).exp();
    let v = *speed + rate * off;
    *at = target + (off + v * dt) * decay;
    *speed = (*speed - rate * v * dt) * decay;
}

/// Everything the notch shows, read once per frame.
struct View {
    voice: buadive_voice::VoiceUiState,
    live: LiveStatus,
    speech: String,
    flash: Option<(String, f32)>,
    cli_startup: Option<String>,
    /// A subscription command line tool is starting.
    booting: bool,
    seconds: f32,
    listening: bool,
    speaking: bool,
    compact: bool,
    asking: bool,
    /// The compact notch shows the reply below its first row.
    drawer: bool,
    /// The detailed notch stays open so that the reply can be read.
    fresh: bool,
    /// A job ended a moment ago, and that is still shown.
    ending: bool,
    on_card: bool,
    stopped: bool,
    look: (f32, f32),
}

impl View {
    fn new(st: &NotchWindowState) -> Self {
        let voice = st.shared.voice.ui_state();
        let live = st.shared.harness.status();
        let on_screen = st.shared.config.read().shows_answers_on_screen();
        let listening = st.shared.voice.is_listening();
        let provider = st.shared.config.read().provider.clone();
        let starting = st.shared.harness.providers.startup_status_for(&provider);
        let booting = starting.is_some() || live.activity == Activity::StartingCli;
        let cli_startup = starting.or_else(|| voice.reloading.then(|| "Loading speech model…".to_string()));
        let unread = is_compact_output_visible(&live.output_text, live.output_updated_at, st.dismissed_output_at);
        let asking = unread && !live.running && !live.question.is_empty();
        let pref_compact = st.shared.config.read().notch_mode == NotchMode::Compact;
        let fresh = !pref_compact && !on_screen && !live.output_text.trim().is_empty()
            && live.output_updated_at.is_some_and(|at| {
                st.dismissed_output_at != Some(at) && at.elapsed() < Duration::from_secs(OUTPUT_HOLD_SECS)
            });
        let ending = unread && !live.running && !asking && live.output_updated_at.is_some_and(|at| at.elapsed() < ENDING);
        // At rest there is only the small one.
        let compact = pref_compact || asking || ending || (!live.running && !listening && !fresh);
        let speaking = listening
            && (!voice.partial_transcript.trim().is_empty()
                || voice.rms_level > 0.014
                || st.wave.iter().any(|&v| v > 0.18));
        // Also when the user said "stop".
        let stopped = st.stop_flash_until.is_some_and(|until| Instant::now() < until)
            || (!live.running && live.output_text.trim().eq_ignore_ascii_case("Cancelled by user.")
                && live.output_updated_at.is_some_and(|at| at.elapsed() < STOPPED));
        let on_card = on_screen && !live.output_quiet && !buadive_agent::is_receipt(&live.output_text);
        let flash = live.action_flash.as_ref().and_then(|(start, last, label)| {
            let strength = flash_strength(start.elapsed().as_secs_f32(), last.elapsed().as_secs_f32());
            (strength > 0. && matches!(live.activity, Activity::Acting | Activity::Idle)
                && !st.tracking_mouse && st.expanded_row.is_none()
                && !st.shared.hub.is_cancelled()).then(|| (label.clone(), strength))
        });
        let look = buadive_cursor::pointer_position().map_or((0., 0.4), |(x, y)| {
            let (hx, hy) = home();
            let (dx, dy) = ((x - hx) as f32, (y - hy) as f32);
            let far = dx.hypot(dy).max(1.);
            (dx / far, dy / far)
        });
        Self {
            speech: resolve_speech_text(&voice, &live, st.stop_flash_until),
            seconds: st.animation_origin.elapsed().as_secs_f32() % 3600.,
            drawer: pref_compact && !on_screen && unread && !asking,
            voice, live, flash, cli_startup, booting, listening, speaking, compact, asking, fresh, ending, on_card, stopped, look,
        }
    }

    fn rows(&self) -> NotchRows<'_> {
        let live = &self.live;
        NotchRows {
            flash: self.flash.as_ref().map(|(label, strength)| (label.as_str(), *strength)),
            activity: live.activity,
            clock: &live.output_clock,
            seconds: self.seconds,
            speech: &self.speech,
            partial: self.voice.partial_transcript.trim(),
            thinking: &live.thinking_text,
            tools: &live.tool_text,
            tool_history: &live.tool_history,
            output: &live.output_text,
            show_compact_output: self.drawer,
            network_badge: live.offline_retry.as_deref().or(live.network_badge.as_deref()),
            cli_startup: self.cli_startup.as_deref(),
            speaking: self.speaking,
            running: live.running,
            listening: self.listening,
            steps: live.steps,
            question: if self.asking { &live.question } else { &[] },
            finished: self.ending && live.succeeded,
            failed: self.ending && !live.succeeded,
            on_card: self.on_card,
            stopped: self.stopped,
            look: self.look,
        }
    }
}

fn tick_notch_animation(hwnd: Window) {
    {
        let mut guard = state_slot().lock();
        let Some(st) = guard.as_mut() else { return };
        let dt = st.last_tick.elapsed().as_secs_f32().min(0.05);
        st.last_tick = Instant::now();
        update_caption(st);
        let view = View::new(st);
        let live = &view.live;
        if !live.running && live.output_updated_at != st.spoken {
            st.spoken = live.output_updated_at;
            let cancelled = !is_compact_output_visible(&live.output_text, live.output_updated_at, None);
            if !cancelled && st.shared.config.read().voice.speak_answers {
                buadive_voice::speak(&live.output_text);
            }
        }
        if !buadive_cursor::is_synthetic_escape_active() && escape_down() {
            buadive_voice::stop_speaking();
            if live.running {
                let _ = buadive_cursor::emergency_release_all_inputs();
                st.shared.harness.lens.clear();
                st.shared.hub.request_cancel();
                st.stop_flash_until = Some(Instant::now() + STOPPED);
            }
        }
        follow_display(st, live.running || view.listening);

        let mic_feedback = st.mic_until.is_some_and(|end| Instant::now() < end);
        let busy = mic_feedback || view.listening || live.running || view.booting || view.ending || view.stopped;
        st.expanded = busy || view.asking || view.drawer || view.fresh || st.expanded_row.is_some();
        let target = if st.expanded { 1.0 } else { 0.0 };
        spring(&mut st.anim_progress, &mut st.velocity, target, 24.0, dt);
        for (bar, level) in st.wave.iter_mut().zip(view.voice.waveform.iter()) {
            *bar += (*level - *bar) * (1.0 - (-22.0 * dt).exp());
        }

        let rows = view.rows();
        let interrupted = live.running && !rows.partial.is_empty();
        if interrupted && !st.interrupted {
            st.motion.startle();
        }
        st.interrupted = interrupted;
        st.idle_since = if st.expanded { None } else { st.idle_since.or_else(|| Some(Instant::now())) };
        let idle = st.idle_since.map_or(Duration::ZERO, |since| since.elapsed());
        let mut layout = compact::layout(&rows, st.font_reg, st.font_bold);
        if !st.expanded {
            use buadive_cursor::face::Mood;
            layout.mood = if idle < DOZE { Mood::Resting } else { Mood::Sleepy };
        }
        let voice = st.wave.iter().copied().fold(0.0, f32::max);
        st.motion.update(dt, &layout, st.anim_progress, !st.expanded, rows.look, voice);
        let resting = if view.compact {
            (st.extra_h, st.extra_vel) = (0.0, 0.0);
            let wanted = if st.expanded { layout.size } else { compact::REST };
            let mut there = true;
            for (i, goal) in wanted.into_iter().enumerate() {
                spring(&mut st.size[i], &mut st.size_vel[i], goal, 20.0, dt);
                if (st.size[i] - goal).abs() < 0.2 && st.size_vel[i].abs() < 1.0 {
                    (st.size[i], st.size_vel[i]) = (goal, 0.0);
                } else {
                    there = false;
                }
            }
            there
        } else {
            let goal = if st.expanded { target_extra_height(st.expanded_row, &rows, st.font_reg, st.scale) } else { 0.0 };
            spring(&mut st.extra_h, &mut st.extra_vel, goal, 24.0, dt);
            st.extra_h = st.extra_h.max(0.0);
            // The compact notch grows or shrinks from here.
            let t = st.anim_progress;
            st.size = [
                IDLE_W as f32 + (EXP_W - IDLE_W) as f32 * t,
                IDLE_H as f32 + (EXP_BASE_H - IDLE_H) as f32 * t + st.extra_h * t,
            ];
            st.size_vel = [0.0; 2];
            let there = (goal - st.extra_h).abs() < 0.2 && st.extra_vel.abs() < 0.5;
            if there {
                (st.extra_h, st.extra_vel) = (goal, 0.0);
            }
            there
        };
        if resting && (target - st.anim_progress).abs() < 0.001 && st.velocity.abs() < 0.04 {
            st.anim_progress = target;
            st.velocity = 0.0;
            // The face hops for a minute, then waits quietly for the answer.
            let hopping = view.asking && live.output_updated_at.is_some_and(|at| at.elapsed() < Duration::from_secs(60));
            // While a result is read aloud, Esc still has to be noticed.
            let quiet = if st.expanded {
                !(busy || view.fresh || hopping) && st.motion.is_still()
            } else {
                idle > DOZE + Duration::from_secs(3)
            };
            if quiet && !buadive_voice::is_speaking() {
                ensure_timer(hwnd, st, false);
            }
        }
    }
    render_and_present(hwnd);
}

fn resolve_speech_text(
    voice: &buadive_voice::VoiceUiState,
    live: &buadive_agent::LiveStatus,
    stop_flash_until: Option<Instant>,
) -> String {
    if stop_flash_until.is_some_and(|until| Instant::now() < until) {
        return "Stopped".to_string();
    }
    if !voice.partial_transcript.is_empty() {
        voice.partial_transcript.clone()
    } else if live.running && !live.goal.is_empty() {
        live.goal.clone()
    } else if !voice.last_heard.is_empty() {
        voice.last_heard.clone()
    } else if !live.goal.is_empty() {
        live.goal.clone()
    } else if voice.listening {
        "Listening…".to_string()
    } else {
        String::new()
    }
}

fn flash_strength(since_start: f32, since_last: f32) -> f32 {
    let t = (since_start / 0.18).min((1.95 - since_last) / 0.33).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn render_and_present(hwnd: Window) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    // Presenting would show the window again. The animation tick still runs while hidden,
    // because it is also what watches for Esc during a task.
    if st.shared.config.read().hide_notch {
        st.tracking_mouse = false;
        st.clear_hover();
        drop(guard);
        hide(hwnd);
        return;
    }
    let view = View::new(st);
    let rows = view.rows();
    let frame = if view.compact {
        let layout = compact::layout(&rows, st.font_reg, st.font_bold);
        let frame = compact::paint(
            &layout, st.size, st.anim_progress, st.scale, &st.motion, st.hovered, st.font_reg, st.font_bold,
        );
        st.layout = Some(layout);
        frame
    } else {
        st.layout = None;
        paint_notch(
            st.anim_progress,
            st.extra_h,
            st.scale,
            &st.wave,
            &rows,
            st.expanded_row,
            st.hovered_row,
            st.hovered_stop,
            view.stopped,
            st.font_reg,
            st.font_bold,
        )
    };
    if let Some(frame) = frame {
        present(hwnd, &frame, st.scale);
    }
}

fn draw_mic(frame: &mut Pixmap, x: f32, y: f32, scale: f32, alpha: u8, on: bool) {
    let mut paint = Paint::default();
    let shade = if on { 222 } else { 155 };
    paint.set_color(Color::from_rgba8(shade, shade, shade, alpha));
    let tr = Transform::from_scale(scale, scale);
    if let Some(body) = rounded_rect(x - 2.3, y - 7., 4.6, 8.5, 2.3) {
        frame.fill_path(&body, &paint, FillRule::Winding, tr, None);
    }
    let mut path = PathBuilder::new();
    path.move_to(x - 4.7, y - 1.);
    path.cubic_to(x - 4.7, y + 6., x + 4.7, y + 6., x + 4.7, y - 1.);
    path.move_to(x, y + 4.3);
    path.line_to(x, y + 7.);
    if !on {
        path.move_to(x - 6., y - 6.);
        path.line_to(x + 6., y + 6.);
    }
    if let Some(p) = path.finish() {
        let stroke = Stroke { width: 1.45, line_cap: LineCap::Round, ..Stroke::default() };
        frame.stroke_path(&p, &paint, &stroke, tr, None);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_notch(
    t: f32,
    extra_h: f32,
    scale: f32,
    wave: &[f32; 16],
    rows: &NotchRows<'_>,
    expanded_row: Option<usize>,
    hovered_row: Option<usize>,
    hovered_stop: bool,
    stop_flashing: bool,
    regular: Option<&Font>,
    bold: Option<&Font>,
) -> Option<Pixmap> {
    let lw = IDLE_W as f32 + (EXP_W - IDLE_W) as f32 * t;
    let lh = IDLE_H as f32 + (EXP_BASE_H - IDLE_H) as f32 * t + extra_h * t;
    let w = (lw * scale).round().max(1.0);
    let h = (lh * scale).round().max(1.0);
    let mut frame = Pixmap::new(w as u32, h as u32)?;

    // Pure borderless obsidian MacBook notch — ZERO white outline!
    let body = notch_path(w, h, (13.0 + t * 9.0) * scale)?;
    let mut paint = Paint::default();
    paint.set_color(Color::BLACK);
    paint.anti_alias = true;
    frame.fill_path(&body, &paint, FillRule::Winding, Transform::identity(), None);

    let transform = Transform::from_scale(scale, scale);

    // Crisp BUA PNG logo on the left (present in both idle pill and Row 1 of expanded notch!)
    let logo_size = (15.0 + t * 3.0) * scale;
    let logo_x = (14.0 + t * 1.0) * scale;
    let logo_y = ((IDLE_H as f32 * 0.5) * (1.0 - t) + (ROW1_Y0 + ROW1_H * 0.5) * t) * scale
        - logo_size * 0.5;
    let logo_scale = logo_size / 256.0;
    frame.draw_pixmap(
        0,
        0,
        bua_logo_pixmap().as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..Default::default()
        },
        Transform::from_row(logo_scale, 0.0, 0.0, logo_scale, logo_x, logo_y),
        None,
    );

    // Monochrome level meter.
    let bars = 16usize;
    let wave_x0 = (IDLE_W as f32 * 0.5 - 12.0) * (1.0 - t) + 40.0 * t;
    let wave_cy = (IDLE_H as f32 * 0.5) * (1.0 - t) + (ROW1_Y0 + ROW1_H * 0.5) * t;
    for i in 0..bars {
        let u = i as f32 / (bars - 1) as f32;
        let a = wave[i];
        let ease = (u * std::f32::consts::PI).sin();
        let active_amp = if rows.listening { a } else { a * 0.25 };
        let height = 2.2 + t * (2.2 + active_amp * 13.5) * ease;
        let bx = wave_x0 + i as f32 * (2.8 + t * 0.35);
        let by = wave_cy - height * 0.5;
        let level = (101. + t * (67. + 72. * active_amp.min(1.))) as u8;
        paint.set_color(wave_color(level, t, 245));
        let bar = rounded_rect(bx, by, 1.5, height, 0.75)?;
        frame.fill_path(&bar, &paint, FillRule::Winding, transform, None);
    }

    if t <= 0.72 {
        return Some(frame);
    }

    let alpha_f = ((t - 0.72) / 0.28).clamp(0.0, 1.0);
    let alpha = (alpha_f * 255.0) as u8;
    let g = compute_row_geometry(expanded_row, extra_h);

    // Subtle hover/expanded row pill background (NO hard borders or divider lines!)
    for r in 0..4 {
        let is_exp = expanded_row == Some(r);
        let is_hov = hovered_row == Some(r);
        if is_exp || is_hov {
            let (y0, y1) = g.row_y[r];
            let rx0 = if r == 0 { 92.0 } else { 10.0 };
            let rx1 = if r == 0 { lw - 42.0 } else { lw - 10.0 };
            let bg_a = ((if is_exp { 36.0 } else { 22.0 }) * alpha_f) as u8;
            paint.set_color(Color::from_rgba8(255, 255, 255, bg_a));
            if let Some(bg) = rounded_rect(rx0, y0 + 1.0, (rx1 - rx0).max(20.0), (y1 - y0 - 2.0).max(12.0), 7.0) {
                frame.fill_path(&bg, &paint, FillRule::Winding, transform, None);
            }
        }
    }

    // Always show monochrome Stop kill-switch button whenever active (running, listening, or speaking)!
    let stop_active = rows.running || rows.listening || rows.speaking;
    if stop_active {
        let stop_cx = lw - 22.0;
        let stop_cy = ROW1_Y0 + ROW1_H * 0.5;
        let stop_r = 10.5;
        if let Some(circle) = PathBuilder::from_circle(stop_cx, stop_cy, stop_r) {
            let circle_color = if stop_flashing {
                Color::from_rgba8(240, 240, 244, alpha)
            } else if hovered_stop {
                Color::from_rgba8(62, 62, 68, alpha)
            } else {
                Color::from_rgba8(32, 32, 36, alpha)
            };
            paint.set_color(circle_color);
            frame.fill_path(&circle, &paint, FillRule::Winding, transform, None);
        }
        let sq_color = if stop_flashing {
            Color::from_rgba8(16, 16, 18, alpha)
        } else {
            Color::from_rgba8(250, 250, 252, alpha)
        };
        paint.set_color(sq_color);
        if let Some(sq) = rounded_rect(stop_cx - 3.6, stop_cy - 3.6, 7.2, 7.2, 1.8) {
            frame.fill_path(&sq, &paint, FillRule::Winding, transform, None);
        }
    }

    // A steady monochrome label and motion signature remain visible even before the first token.
    // Surface first-time CLI cold-start status and degraded/offline internet distinctly!
    let (phase_owned, active_row) = if let Some(net) = rows.network_badge.filter(|s| s.starts_with("Offline - retrying")) {
        (net.to_string(), 1usize)
    } else if rows.running {
        match rows.activity {
            Activity::StartingCli => (
                rows.cli_startup.unwrap_or("Starting CLI…").to_string(),
                1usize,
            ),
            Activity::Thinking => ("Thinking".to_string(), 1),
            Activity::Verifying => ("Verifying".to_string(), 1),
            Activity::Reading => ("Reading".to_string(), 2),
            Activity::Acting => ("Acting".to_string(), 2),
            Activity::Watching => ("Watching".to_string(), 2),
            Activity::Idle => ("Working".to_string(), 1),
        }
    } else if rows.speaking {
        ("Speaking".to_string(), 0)
    } else if let Some(cli) = rows.cli_startup {
        (cli.to_string(), 1usize)
    } else if let Some(net_badge) = rows.network_badge {
        (net_badge.to_string(), 1usize)
    } else if rows.listening {
        ("Listening".to_string(), 0)
    } else {
        (String::new(), 0)
    };
    let phase = phase_owned.as_str();
    let face = bold.or(regular);
    let badge_w = 34. + buadive_cursor::typography::measure_text(phase, 11. * scale, face) / scale;
    let badge_x = if stop_active { lw - 43. - badge_w } else { lw - 14. - badge_w };
    if !phase.is_empty() {
        paint.set_color(Color::from_rgba8(239, 239, 241, alpha));
        let badge = rounded_rect(badge_x, 9.5, badge_w, 21., 7.)?;
        frame.fill_path(&badge, &paint, FillRule::Winding, transform, None);
        // One restrained progress glyph, with a different cadence for action and thought.
        let turns = if rows.activity == Activity::Acting { 1.5 } else { 1. };
        let angle = rows.seconds * turns * std::f32::consts::TAU;
        for i in 0..10 {
            let a = angle + i as f32 * std::f32::consts::TAU / 10.;
            let x = badge_x + 12.5 + 4.2 * a.cos();
            let y = 20. + 4.2 * a.sin();
            let tick = PathBuilder::from_circle(x, y, 0.96)?;
            paint.set_color(Color::from_rgba8(19, 19, 21, ((50 + 22 * i) as f32 * alpha_f) as u8));
            frame.fill_path(&tick, &paint, FillRule::Winding, transform, None);
        }
        if let Some(f) = face {
            draw_text(&mut frame, f, phase, 11. * scale, ((badge_x + 23.) * scale) as i32,
                (24. * scale) as i32, scale_rgb((18, 18, 20), alpha_f));
        }
    }

    // Row 1: User spoken transcript / active goal (tail-truncated so newest spoken words stay in view)
    if let Some(f) = regular {
        draw_mic(&mut frame, 103., g.row_y[0].0 + 14., scale, alpha, rows.listening);
        let text_x = 116.0;
        let right = if phase.is_empty() { lw - 46. } else { badge_x - 10. };
        let max_w = (right - text_x - 14.).max(30.) * scale;
        let size = 13.0 * scale;
        let shown = if !rows.listening && !rows.running {
            "Muted".to_string()
        } else if rows.speech.is_empty() {
            "Listening…".to_string()
        } else {
            truncate_tail(rows.speech, f, size, max_w)
        };
        let col = if rows.listening && !rows.partial.is_empty() {
            scale_rgb((195,195,201), alpha_f)
        } else if rows.speech.is_empty() {
            scale_rgb((138, 138, 146), alpha_f)
        } else {
            scale_rgb((246, 246, 249), alpha_f)
        };
        let baseline = (g.row_y[0].0 + 18.5) * scale;
        draw_text(&mut frame, f, &shown, size, (text_x * scale) as i32, baseline as i32, col);
    }

    let row_specs = [
        (1, "Plan", rows.thinking, (215, 215, 220)),
        (2, "Tools", rows.tools, (184, 184, 192)),
        (3, "Reply", rows.output, (238, 238, 244)),
    ];
    for (r_idx, label, content, text_rgb) in row_specs {
        let (y0, y1) = g.row_y[r_idx];
        let cy = (y0 + y1) * 0.5;
        let active = r_idx == active_row;
        if active {
            let rail = rounded_rect(9., cy - 5., 2., 10., 1.)?;
            paint.set_color(Color::from_rgba8(222, 222, 226, alpha));
            frame.fill_path(&rail, &paint, FillRule::Winding, transform, None);
        }

        // Subtle micro tag ("Think", "Tools", "Reply")
        if let Some(fb) = bold.or(regular) {
            let tag_size = 10.2 * scale;
            draw_text(
                &mut frame,
                fb,
                label,
                tag_size,
                (17.0 * scale) as i32,
                ((cy + 3.6) * scale) as i32,
                scale_rgb(if active { (239, 239, 241) } else { (148, 148, 154) }, alpha_f),
            );
        }

        // Single-line compact content (head-truncated cleanly so replies & thoughts read left-to-right!)
        if let Some(f) = regular {
            let content_x = 59.0;
            let has_time = r_idx == 3 && !content.is_empty() && !rows.clock.is_empty();
            let inset = if has_time { 78. } else { 18. };
            if has_time {
                draw_text(&mut frame, f, rows.clock, 10.8 * scale, ((lw - 62.) * scale) as i32,
                    ((cy + 3.8) * scale) as i32, scale_rgb((155, 165, 173), alpha_f));
            }
            let max_w = (lw - inset - content_x).max(60.0) * scale;
            let size = if r_idx == 3 { 12.2 * scale } else { 11.6 * scale };
            let flat = content.trim().replace('\n', "  ");
            let display = if flat.is_empty() {
                if active { format!("{phase}…") } else { "—".into() }
            } else {
                truncate_head(&flat, f, size, max_w)
            };
            let col = if active {
                scale_rgb((233, 237, 245), alpha_f)
            } else if flat.is_empty() {
                scale_rgb((90, 90, 98), alpha_f)
            } else {
                scale_rgb(text_rgb, alpha_f)
            };
            draw_text(
                &mut frame,
                f,
                &display,
                size,
                (content_x * scale) as i32,
                ((cy + 4.0) * scale) as i32,
                col,
            );
        }
    }

    // Individually expanded row drawer (rendered softly inline right beneath the clicked row!)
    if let Some(er) = expanded_row {
        if extra_h > 6.0 {
            let (dy0, dy1) = g.detail_y;
            let drawer_h = (dy1 - dy0 - 4.0).max(8.0);
            paint.set_color(Color::from_rgba8(255, 255, 255, (14.0 * alpha_f) as u8));
            if let Some(box_p) = rounded_rect(12.0, dy0 + 1.0, lw - 24.0, drawer_h, 8.0) {
                frame.fill_path(&box_p, &paint, FillRule::Winding, transform, None);
            }
            if let Some(f) = regular {
                let lines = expanded_detail_lines(er, rows, Some(f), scale);
                let px = 11.5 * scale;
                let col = match er {
                    1 => scale_rgb((186, 186, 196), alpha_f),
                    2 => scale_rgb((196, 224, 220), alpha_f),
                    _ => scale_rgb((240, 240, 246), alpha_f),
                };
                for (i, line) in lines.iter().enumerate() {
                    let ly = dy0 + EXPAND_PAD_TOP + 12.0 + (i as f32) * EXPAND_LINE_H;
                    if ly + 3.0 > dy1 {
                        break;
                    }
                    draw_text(
                        &mut frame,
                        f,
                        line,
                        px,
                        (18.0 * scale) as i32,
                        (ly * scale) as i32,
                        col,
                    );
                }
            }
        }
    }

    // Keep the transcript, Stop and the timestamped reply available throughout the transition.
    let strength = rows.flash.map_or(0., |(_, a)| a) * alpha_f;
    if let Some((text, _)) = rows.flash {
        if let Some(f) = bold.or(regular) {
            let top = g.row_y[1].0;
            let bottom = if rows.output.is_empty() { g.row_y[3].1 } else { g.row_y[2].1 };
            let cover = rounded_rect(6., top, lw - 12., bottom - top, 10.)?;
            paint.set_color(Color::from_rgba8(0, 0, 0, (strength * 255.) as u8));
            frame.fill_path(&cover, &paint, FillRule::Winding, transform, None);
            let size = 19. * scale;
            let title = truncate_head(text, f, size, (lw - 50.) * scale);
            let width: f32 = title.chars().map(|c| advance(f.metrics(c, size).advance_width, size)).sum();
            let mut layer = Pixmap::new(w as u32, (36. * scale).ceil() as u32)?;
            draw_text(&mut layer, f, &title, size, ((w - width) * 0.5) as i32,
                (24. * scale) as i32, (246, 246, 248));
            let y = ((top + bottom) * 0.5 - 18. + (1. - strength) * 4.) * scale;
            let blur = (1. - strength) * 4. * scale;
            // A small, separable blur on the title only, never on the live controls.
            if blur >= 0.6 {
                for horizontal in [true, false] {
                    let src = layer.clone();
                    layer.fill(Color::TRANSPARENT);
                    for (k, weight) in [0.06, 0.24, 0.40, 0.24, 0.06].into_iter().enumerate() {
                        let delta = ((k as f32 - 2.) * blur * 0.65).round() as i32;
                        let (dx, dy) = if horizontal { (delta, 0) } else { (0, delta) };
                        layer.draw_pixmap(dx, dy, src.as_ref(), &PixmapPaint {
                            opacity: weight, blend_mode: tiny_skia::BlendMode::Plus, ..Default::default()
                        }, Transform::identity(), None);
                    }
                }
            }
            frame.draw_pixmap(0, y.round() as i32, layer.as_ref(), &PixmapPaint {
                opacity: strength, ..Default::default()
            }, Transform::identity(), None);
        }
    }
    Some(frame)
}

#[test]
fn action_flash_holds_through_a_burst_and_fades_out() {
    assert_eq!(flash_strength(0., 0.), 0.);
    assert_eq!(flash_strength(0.5, 0.5), 1.);
    assert_eq!(flash_strength(4., 0.01), 1.);
    assert_eq!(flash_strength(4., 2.), 0.);
}

#[test]
fn a_reply_stays_until_it_is_hidden_and_a_new_one_shows_again() {
    let t1 = Instant::now();
    assert!(is_compact_output_visible("Calculator shows 100.", Some(t1), None));
    assert!(!is_compact_output_visible("Calculator shows 100.", Some(t1), Some(t1)));
    let t2 = t1 + Duration::from_millis(50);
    assert!(is_compact_output_visible("The newest video is a live recording.", Some(t2), Some(t1)));
    assert!(!is_compact_output_visible("Cancelled by user.", Some(t2), None));
}

#[test]
fn the_notch_settles_at_its_new_size() {
    let (mut at, mut speed) = (66., 0.);
    for _ in 0..60 {
        spring(&mut at, &mut speed, 300., 20., 0.016);
        assert!((66. ..=300.5).contains(&at));
    }
    assert!((at - 300f32).abs() < 0.2 && speed.abs() < 1.);
}

/// Grey while resting, pink as the notch opens.
fn wave_color(level: u8, open: f32, alpha: u8) -> Color {
    let mix = |to: f32| (f32::from(level) + (to - f32::from(level)) * open.clamp(0., 1.)) as u8;
    Color::from_rgba8(mix(236.), mix(72.), mix(153.), alpha)
}

fn scale_rgb(rgb: (u8, u8, u8), a: f32) -> (u8, u8, u8) {
    (
        (rgb.0 as f32 * a) as u8,
        (rgb.1 as f32 * a) as u8,
        (rgb.2 as f32 * a) as u8,
    )
}

fn truncate_tail(text: &str, f: &Font, size: f32, max_w: f32) -> String {
    let mut width = 0.0;
    let mut start = 0usize;
    for (idx, ch) in text.char_indices().rev() {
        width += advance(f.metrics(ch, size).advance_width, size);
        if width > max_w {
            start = idx + ch.len_utf8();
            if let Some(boundary) = text[start..].find(char::is_whitespace) {
                if boundary < 16 {
                    start += boundary + 1;
                }
            }
            break;
        }
    }
    if start == 0 {
        text.to_string()
    } else {
        format!("…{}", text[start..].trim_start())
    }
}

fn truncate_head(text: &str, f: &Font, size: f32, max_w: f32) -> String {
    buadive_cursor::typography::fit(text, size, Some(f), max_w)
}

fn wrap_text_lines(
    text: &str,
    font: Option<&Font>,
    size: f32,
    max_w: f32,
    max_lines: usize,
) -> Vec<String> {
    let measure = |s: &str| buadive_cursor::typography::measure_text(s, size, font);
    let mut out: Vec<String> = Vec::new();
    for para in text.lines() {
        let words: Vec<&str> = para.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let mut line = String::new();
        for word in words {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{} {}", line, word)
            };
            if measure(&candidate) <= max_w || line.is_empty() {
                line = candidate;
            } else {
                out.push(line);
                if out.len() >= max_lines {
                    if let Some(last) = out.last_mut() {
                        if !last.ends_with('…') {
                            last.push('…');
                        }
                    }
                    return out;
                }
                line = word.to_string();
            }
        }
        if !line.is_empty() {
            out.push(line);
            if out.len() >= max_lines {
                return out;
            }
        }
    }
    out
}

fn notch_path(w: f32, h: f32, bottom_r: f32) -> Option<tiny_skia::Path> {
    let r = bottom_r.min(w * 0.45).min(h * 0.85);
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, 0.0);
    pb.line_to(w, 0.0);
    pb.line_to(w, h - r);
    pb.quad_to(w, h, w - r, h);
    pb.line_to(r, h);
    pb.quad_to(0.0, h, 0.0, h - r);
    pb.close();
    pb.finish()
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

#[test]
fn tray_menu_opens_or_quits_and_ignores_dismissal() {
    let run = |id| {
        let (open, quit) = (AtomicBool::new(false), AtomicBool::new(false));
        if let Some(command) = TrayCommand::from_id(id) {
            command.signal(&open, &quit);
        }
        (open.into_inner(), quit.into_inner())
    };
    assert_eq!(run(TrayCommand::Open.id()), (true, false));
    assert_eq!(run(TrayCommand::Quit.id()), (false, true));
    assert_eq!(run(0), (false, false), "0 means the menu was dismissed");
}

pub fn preview(path: &str) -> Result<()> {
    let regular = inter(false);
    let bold = inter(true);
    let levels = [
        0.1, 0.2, 0.45, 0.32, 0.9, 0.62, 0.25, 0.15, 0.72, 0.9, 0.52, 0.2, 0.16, 0.36, 0.21, 0.1,
    ];
    let history = vec![
        "Opening Paint".to_string(),
        "Drawing the roof and windows".to_string(),
    ];
    let rows = NotchRows {
        flash: None,
        activity: Activity::Idle,
        clock: "14:08:37",
        seconds: 0.35,
        speech: "Draw a house with a red roof",
        thinking: "Checking the roof and windows against the canvas.",
        tools: "Drawing the roof and windows",
        tool_history: &history,
        output: "Drew the house in Paint with a red roof and two windows.",
        show_compact_output: false,
        partial: "",
        network_badge: None,
        cli_startup: None,
        speaking: false,
        running: false,
        listening: true,
        steps: (0, 0),
        question: &[],
        finished: false,
        failed: false,
        on_card: false,
        stopped: false,
        look: (0., 0.),
    };
    // Render detailed 4-row preview
    paint_notch(
        1.0,
        0.0,
        1.5,
        &levels,
        &rows,
        None,
        None,
        false,
        false,
        regular,
        bold,
    )
    .ok_or_else(|| anyhow!("Could not paint notch"))?
    .save_png(path)?;

    for (activity, name) in [(Activity::Thinking, "thinking"), (Activity::Acting, "acting"),
        (Activity::Verifying, "verifying"), (Activity::Watching, "watching")] {
        let sample = NotchRows {
            flash: (activity == Activity::Acting).then_some(("Drawing the house", 1.)),
            activity, running: true, output: "", clock: "", thinking: "",
            tools: if activity == Activity::Watching { "Watching for changes…" } else { "Drawing the house…" },
            ..rows
        };
        paint_notch(1., 0., 1.5, &levels, &sample, None, None, false, false,
            regular, bold).ok_or_else(|| anyhow!("Could not paint activity"))?
            .save_png(format!("{}-{name}.png", path.trim_end_matches(".png")))?;
    }

    let stem = path.trim_end_matches(".png");
    for (name, open, sample) in compact::samples() {
        compact::picture(open, &sample, 1.5)
            .ok_or_else(|| anyhow!("Could not paint {name}"))?
            .save_png(format!("{stem}-compact-{name}.png"))?;
    }

    // Also render expanded Row 4 (Output) preview alongside for visual verification!
    let extra = target_extra_height(Some(3), &rows, regular, 1.5);
    let exp_path = if let Some(stem) = path.strip_suffix(".png") {
        format!("{}-expanded.png", stem)
    } else {
        format!("{}-expanded.png", path)
    };
    paint_notch(
        1.0,
        extra,
        1.5,
        &levels,
        &rows,
        Some(3),
        Some(3),
        false,
        false,
        regular,
        bold,
    )
    .ok_or_else(|| anyhow!("Could not paint expanded notch"))?
    .save_png(&exp_path)?;
    Ok(())
}
