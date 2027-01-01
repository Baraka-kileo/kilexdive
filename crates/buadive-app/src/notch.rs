use crate::i18n::tr;
use anyhow::{anyhow, Result};
use buadive_agent::{AgentHarness, Part, PartState, harness::{Activity, LiveStatus}};
use buadive_core::{AppConfig, SteeringHub, VoiceFeedbackMode};
use buadive_voice::VoiceEngine;
use fontdue::Font;
use buadive_cursor::typography::{inter, advance};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{
    Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform,
};
#[cfg(windows)]
#[path = "notch/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "notch/macos.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "notch/linux.rs"]
mod platform;
#[path = "notch/compact.rs"]
mod compact;
#[path = "notch/answers.rs"]
mod answers;

#[cfg(unix)]
pub use platform::attach;
#[cfg(target_os = "linux")]
pub use platform::control;
pub use platform::{rebind, registered, release_shortcut, wake};
use platform::{ensure_timer, escape_down, follow_display, hide, home, present, run_notch_window, slow_timer, Window};

/// A floating notch has this much more room around it, in units.
const FLOATING_GAP: f32 = 10.;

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
    activity: Activity,
    partial: &'a str,
    thinking: &'a str,
    tools: &'a str,
    output: &'a str,
    show_compact_output: bool,
    network_badge: Option<&'a str>,
    cli_startup: Option<&'a str>,
    speaking: bool,
    running: bool,
    listening: bool,
    /// Parts of the job that are done, and all of them.
    steps: (usize, usize),
    /// Those parts in words, only while the user wants to see them.
    list: &'a [Part],
    /// A question waits for its answer. It is in a bubble at the mouse.
    asking: bool,
    /// A job just ended, well or not. `output` says how.
    finished: bool,
    failed: bool,
    /// The answer is on the screen already, so the notch only points out that it is there.
    on_card: bool,
    stopped: bool,
    /// Where the pink pointer is, seen from the notch, from -1 to 1.
    look: (f32, f32),
    /// Where the loader is in its round, from 0 to 1, while something is watched until it is finished.
    loader: Option<f32>,
    /// What is watched, only while the user looks at the notch.
    watched: Option<&'a str>,
    /// What the user has typed into the notch, while they type there.
    typed: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NotchHit {
    None,
    Stop,
    HideOutput,
    /// Keeps the answer in the bar as a note.
    Keep,
    /// Keeps it, and leaves the note on the screen.
    Pin,
    Body,
    Mic,
}

/// Where the notch is kept.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Place {
    /// From 0, close to the edge, to 1, floating clear of the taskbar or menu bar.
    lift: f32,
    /// At the bottom of the screen instead of the top.
    bottom: bool,
}

struct NotchWindowState {
    shared: Arc<NotchShared>,
    font_bold: Option<&'static Font>,
    font_reg: Option<&'static Font>,
    expanded: bool,
    anim_progress: f32,
    /// What the mouse is over.
    hovered: NotchHit,
    tracking_mouse: bool,
    dismissed_output_at: Option<Instant>,
    mic_until: Option<Instant>,
    last_tick: Instant,
    velocity: f32,
    scale: f32,
    /// Current width and height in units, and how fast they change.
    size: [f32; 2],
    size_vel: [f32; 2],
    /// What it showed last, for clicks.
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
    /// Only the loader moves, which needs few pictures.
    slow: bool,
    /// A click on the resting notch shows for a moment what is watched.
    peek_until: Option<Instant>,
    stop_flash_until: Option<Instant>,
    /// The replies on the screen.
    answers: answers::Answers,
    /// The user opened the list with the parts of the job.
    list_open: bool,
    /// How far it floats from the edge, and how fast that changes.
    lift: f32,
    lift_vel: f32,
    /// The user types into the notch.
    typing: bool,
    draft: String,
    text_session: u64,
}

static NOTCH_STATE: OnceLock<Arc<parking_lot::Mutex<Option<NotchWindowState>>>> = OnceLock::new();

fn state_slot() -> &'static Arc<parking_lot::Mutex<Option<NotchWindowState>>> {
    NOTCH_STATE.get_or_init(|| Arc::new(parking_lot::Mutex::new(None)))
}

/// Where answers appear: 0 beside the work, 1 only in the bar, 2 as messages.
static PLACE: AtomicU8 = AtomicU8::new(0);

/// Shows words of the app itself in the one place that was chosen for answers.
pub fn tell(words: &str) {
    if !tell_elsewhere(words) { buadive_cursor::show_answer(words, buadive_cursor::Near::Mouse); }
}

/// The same, unless answers appear beside the work.
pub fn tell_elsewhere(words: &str) -> bool {
    match PLACE.load(Ordering::Relaxed) {
        2 => buadive_cursor::bubbles::show(words),
        // During a job the bar says what is being done.
        1 => {
            if !state_slot().lock().as_ref().is_some_and(|st| st.shared.harness.tell(words)) { return false; }
            wake();
        }
        _ => return false,
    }
    true
}

/// Takes over the colour, text size and voice speed from the settings.
pub fn apply_look(cfg: &AppConfig) {
    PLACE.store(if cfg.reply_bubbles { 2 } else { u8::from(!cfg.shows_answers_on_screen()) }, Ordering::Relaxed);
    ELSEWHERE.store(reads_elsewhere(cfg), Ordering::Relaxed);
    buadive_cursor::style::set_look(&cfg.accent, cfg.large_answers);
    buadive_cursor::style::set_pointer_look(cfg.pointer_size, cfg.pointer_shape, cfg.click_effect);
    buadive_voice::set_speaking_rate(cfg.voice.speaking_rate);
    buadive_voice::set_natural_voice(crate::install::natural_voice_folder().map(|folder| buadive_voice::NaturalSetup {
        folder,
        voice: if reads_elsewhere(cfg) { String::new() } else { own_voice(cfg) },
        beside_runtime: cfg.voice.vad_model_path.clone().into(),
    }));
    buadive_voice::get_ready(cfg.voice.speak_answers && !reads_elsewhere(cfg));
    crate::i18n::set_current(cfg.ui_language);
    if !cfg.reply_bubbles {
        buadive_cursor::bubbles::clear();
    }
}

/// The chosen voice, as `buadive_voice` knows it. Piper is none of its voices.
fn own_voice(cfg: &AppConfig) -> String {
    if cfg.voice.natural_voice == PIPER { String::new() } else { cfg.voice.natural_voice.clone() }
}

/// The id of the small Piper voice in `voice.natural_voice`.
pub const PIPER: &str = "piper";

/// The answer of `reads_elsewhere` for the settings in use, because that looks at files.
static ELSEWHERE: AtomicBool = AtomicBool::new(false);

/// Whether the voice in `tts` reads the answers, so that only one voice ever speaks.
fn reads_elsewhere(cfg: &AppConfig) -> bool {
    #[cfg(any(target_os = "macos", all(windows, target_arch = "x86_64")))]
    return crate::tts::reads(cfg);
    #[cfg(not(any(target_os = "macos", all(windows, target_arch = "x86_64"))))]
    {
        let _ = cfg;
        false
    }
}

/// The voice engine keeps its echo guard ready only for the voice in `tts`.
pub fn feedback_mode(cfg: &AppConfig) -> VoiceFeedbackMode {
    if reads_elsewhere(cfg) { VoiceFeedbackMode::Conversational } else { VoiceFeedbackMode::Silent }
}

fn floats(cfg: &AppConfig) -> bool {
    cfg.floating_notch || cfg.bottom_notch
}

/// Hidden always, or whenever nobody speaks.
fn notch_hidden(st: &NotchWindowState) -> bool {
    let cfg = st.shared.config.read();
    cfg.hide_notch || (cfg.speech_only_notch && !st.typing && !(st.shared.voice.is_listening()
        && (cfg.hotkeys.hold_to_talk || st.shared.voice.ui_state().last_voice_frame
            .is_some_and(|t| t.elapsed() < Duration::from_millis(900)))))
}

/// Spawns the native MacBook Pro–style Dynamic Notch overlay on a dedicated UI thread.
/// Uses zero idle CPU/GPU when collapsed and idle.
pub fn spawn_dynamic_notch(shared: Arc<NotchShared>) -> Result<()> {
    let working = Arc::clone(&shared);
    buadive_voice::get_ready_when(move || !working.harness.status().running);
    apply_look(&shared.config.read());
    *state_slot().lock() = Some(NotchWindowState {
        shared: Arc::clone(&shared),
        font_bold: inter(true),
        font_reg: inter(false),
        expanded: false,
        anim_progress: 0.0,
        hovered: NotchHit::None,
        tracking_mouse: false,
        dismissed_output_at: None,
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
        slow: false,
        peek_until: None,
        stop_flash_until: None,
        answers: Default::default(),
        list_open: false,
        lift: if floats(&shared.config.read()) { 1. } else { 0. },
        lift_vel: 0.,
        typing: false,
        draft: String::new(),
        text_session: buadive_voice::next_session(),
    });

    buadive_cursor::on_bubble_change(wake);
    std::thread::Builder::new()
        .name("buadive-dynamic-notch".into())
        .spawn(move || {
            if let Err(e) = run_notch_window(shared) {
                tracing::warn!("Dynamic Notch thread exited: {e:#}");
            }
        })?;
    Ok(())
}

fn start_animation(hwnd: Window, st: &mut NotchWindowState) {
    if !st.timer_running {
        st.last_tick = Instant::now();
    }
    ensure_timer(hwnd, st, true);
}

/// The answer that is shown leaves, because the user asked for that. The next one has another time.
pub fn dismiss_output() {
    if let Some(st) = state_slot().lock().as_mut() {
        st.dismissed_output_at = st.shared.harness.status().output_updated_at;
        st.answers.close();
        st.clear_hover();
    }
}

/// Opens the place to type in, here in the notch.
#[cfg(windows)]
fn start_typing(hwnd: Window) {
    if let Some(st) = state_slot().lock().as_mut() {
        st.typing = true;
        buadive_cursor::writing_in_bar(true);
        start_animation(hwnd, st);
    }
    platform::activate_focus(hwnd);
}

/// Only Windows hands keys to the notch. Elsewhere the app window has the place to type in.
#[cfg(not(windows))]
fn start_typing(_: Window) {
    if let Some(st) = state_slot().lock().as_ref() {
        st.shared.open_companion.store(true, Ordering::SeqCst);
    }
}

/// What a key does to the words in the notch.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
enum Typed {
    Goes,
    /// The place to type in closes.
    Closes,
    /// These words are a request.
    Sends(String),
}

#[cfg_attr(not(windows), allow(dead_code))]
fn type_char(draft: &mut String, ch: char) -> Typed {
    match ch {
        '\r' | '\n' => {
            let text = std::mem::take(draft).trim().to_string();
            if text.is_empty() { Typed::Closes } else { Typed::Sends(text) }
        }
        '\x08' => {
            draft.pop();
            Typed::Goes
        }
        '\x1b' if draft.is_empty() => Typed::Closes,
        '\x1b' => {
            draft.clear();
            Typed::Goes
        }
        c if !c.is_control() => {
            draft.push(c);
            Typed::Goes
        }
        _ => Typed::Goes,
    }
}

#[cfg(windows)]
pub(super) fn handle_notch_char(hwnd: Window, ch: char) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut().filter(|st| st.typing) else { return };
    let typed = type_char(&mut st.draft, ch);
    start_animation(hwnd, st);
    if typed == Typed::Goes {
        drop(guard);
        render_and_present(hwnd);
        return;
    }
    st.typing = false;
    buadive_cursor::writing_in_bar(false);
    let hub = st.shared.hub.clone();
    let session = std::mem::replace(&mut st.text_session, buadive_voice::next_session());
    drop(guard);
    platform::deactivate_focus(hwnd);
    if let Typed::Sends(text) = typed {
        // During a job this steers it, or waits for its end, like the same words spoken.
        if let Some(later) = buadive_core::later::parse(&text) {
            hub.send_later(later);
        } else if let Some(commands) = buadive_core::app_command::parse(&text) {
            hub.send_app_commands(&commands);
        } else {
            let words = text.split_whitespace().count();
            hub.send(buadive_core::SteerEvent::text_final(text, words).in_session(session));
        }
    }
    render_and_present(hwnd);
}

/// Another window was chosen. What was typed is still there the next time.
#[cfg(windows)]
pub(super) fn handle_notch_kill_focus(hwnd: Window) {
    if let Some(st) = state_slot().lock().as_mut().filter(|st| st.typing) {
        st.typing = false;
        buadive_cursor::writing_in_bar(false);
        start_animation(hwnd, st);
    }
}

#[test]
fn typed_words_are_sent_kept_or_thrown_away() {
    let mut draft = String::new();
    for c in "Open Maqs".chars() {
        assert_eq!(type_char(&mut draft, c), Typed::Goes);
    }
    type_char(&mut draft, '\x08');
    type_char(&mut draft, '\x08');
    "ps".chars().for_each(|c| { type_char(&mut draft, c); });
    assert_eq!(type_char(&mut draft, '\r'), Typed::Sends("Open Maps".into()));
    assert_eq!(draft, "");
    assert_eq!(type_char(&mut draft, '\r'), Typed::Closes, "nothing to send");
    draft.push('a');
    assert_eq!(type_char(&mut draft, '\x1b'), Typed::Goes, "the first Esc only clears");
    assert_eq!(type_char(&mut draft, '\x1b'), Typed::Closes);
}

fn toggle_mic(hwnd: Window) {
    if let Some(st) = state_slot().lock().as_mut() {
        let on = st.shared.voice.toggle_listening();
        st.mic_until = Some(Instant::now() + Duration::from_millis(1400));
        if on {
            // DIVE2 §1: Trigger concurrent UIA, readiness, and network preparation on mic activation!
            st.shared.hub.send(buadive_core::SteerEvent::prepare_session(""));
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
            .set_status_text(crate::i18n::say("Got it. Ask me about this spot."));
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

/// Says an answer from its first words on, while the rest is still being written. A confirmation of
/// something the user can see is not said.
fn say_answer(live: &LiveStatus, spoken: &mut Option<Instant>, on: bool) {
    if !live.draft_text.is_empty() {
        if on && !buadive_agent::is_receipt(&live.draft_text) {
            buadive_voice::speak_draft(&live.draft_text);
        }
    } else if !live.running && live.output_updated_at != *spoken {
        *spoken = live.output_updated_at;
        if on && is_worth_saying(live) {
            buadive_voice::speak_reply(&live.output_text);
        } else {
            buadive_voice::end_draft();
        }
    } else {
        buadive_voice::end_draft();
    }
}

pub fn is_worth_saying(live: &LiveStatus) -> bool {
    is_compact_output_visible(&live.output_text, live.output_updated_at, None)
        && !buadive_agent::is_receipt(&live.output_text)
        && (!live.output_quiet || !live.question.is_empty())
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

fn hit_test_expanded(st: &NotchWindowState, client_x: i32, client_y: i32) -> NotchHit {
    if st.anim_progress < 0.75 {
        return NotchHit::None;
    }
    let lx = client_x as f32 / st.scale.max(0.5);
    let ly = client_y as f32 / st.scale.max(0.5);
    st.layout.as_ref().map_or(NotchHit::None, |layout| layout.hit(st.size, lx, ly))
}

impl NotchWindowState {
    fn clear_hover(&mut self) {
        self.hovered = NotchHit::None;
    }
}

fn update_hover(st: &mut NotchWindowState, client_x: i32, client_y: i32) {
    st.clear_hover();
    if !st.expanded {
        return;
    }
    st.hovered = hit_test_expanded(st, client_x, client_y);
}

fn handle_notch_click(hwnd: Window, x: i32, y: i32) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    if st.expanded {
        match hit_test_expanded(st, x, y) {
            NotchHit::Stop if View::new(st).watched.is_some() => {
                buadive_agent::stop_watching();
                st.peek_until = None;
                st.clear_hover();
                st.last_tick = Instant::now();
                ensure_timer(hwnd, st, true);
            }
            NotchHit::Stop => {
                let live = st.shared.harness.status();
                let _ = buadive_cursor::emergency_release_all_inputs();
                st.shared.hub.request_cancel();
                st.shared.voice.stop_listening();
                buadive_voice::stop_speaking();
                st.shared.voice.speech_guard().cancel_on_barge_in();
                st.mic_until = None;
                st.shared.harness.lens.clear();
                st.clear_hover();
                st.dismissed_output_at = live.output_updated_at;
                if live.running {
                    st.shared.harness.set_status_text(crate::i18n::say("Stopping…"));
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
            hit @ (NotchHit::Keep | NotchHit::Pin) => {
                let live = st.shared.harness.status();
                st.clear_hover();
                st.last_tick = Instant::now();
                match buadive_cursor::slips::keep_from_bar(live.output_text.trim(), hit == NotchHit::Pin) {
                    Ok(()) => st.dismissed_output_at = live.output_updated_at,
                    Err(why) => tracing::warn!("{why}"),
                }
                ensure_timer(hwnd, st, true);
                drop(guard);
                render_and_present(hwnd);
            }
            NotchHit::Mic => {
                drop(guard);
                toggle_mic(hwnd);
            }
            NotchHit::Body => {
                // While something is shown, a click on the words must not start or change anything.
                let live = st.shared.harness.status();
                let running = live.running;
                if running && (live.parts.len() > 1 || !live.paused_tasks.is_empty()) {
                    st.list_open = !st.list_open;
                    st.last_tick = Instant::now();
                    ensure_timer(hwnd, st, true);
                    return;
                }
                let view = View::new(st);
                // The words it listens with are also the place to type them.
                if view.listening || running || st.typing {
                    drop(guard);
                    start_typing(hwnd);
                    return;
                }
                let nothing = !running && !view.asking && !view.drawer && !view.ending && !view.listening && view.watched.is_none();
                if nothing {
                    drop(guard);
                    toggle_mic(hwnd);
                }
            }
            NotchHit::None => {}
        }
    } else if !buadive_core::heard::watching().is_empty() {
        st.peek_until = Some(Instant::now() + Duration::from_secs(4));
        st.last_tick = Instant::now();
        ensure_timer(hwnd, st, true);
    } else {
        drop(guard);
        toggle_mic(hwnd);
    }
}

/// Critically damped movement towards `target`.
fn spring(at: &mut f32, speed: &mut f32, target: f32, rate: f32, dt: f32) {
    let off = *at - target;
    let decay = (-rate * dt).exp();
    let v = *speed + rate * off;
    *at = target + (off + v * dt) * decay;
    *speed = (*speed - rate * v * dt) * decay;
}

/// Like `spring`, but it goes a little too far and comes back, as something soft would.
fn soft_spring(at: &mut f32, speed: &mut f32, target: f32, dt: f32) {
    const RATE: f32 = 21.;
    const FIRM: f32 = 0.8;
    let turn = RATE * (1. - FIRM * FIRM).sqrt();
    let off = *at - target;
    let side = (*speed + FIRM * RATE * off) / turn;
    let fade = (-FIRM * RATE * dt).exp();
    let (sin, cos) = (turn * dt).sin_cos();
    *at = target + fade * (off * cos + side * sin);
    *speed = -FIRM * RATE * (*at - target) + fade * turn * (side * cos - off * sin);
}

/// Everything the notch shows, read once per frame.
struct View {
    voice: buadive_voice::VoiceUiState,
    live: LiveStatus,
    cli_startup: Option<&'static str>,
    /// A subscription command line tool is starting.
    booting: bool,
    listening: bool,
    speaking: bool,
    asking: bool,
    /// The reply is below the first row.
    drawer: bool,
    /// A job ended a moment ago, and that is still shown.
    ending: bool,
    on_card: bool,
    stopped: bool,
    /// The parts of the job and the tasks that wait for its end, while the list is open.
    list: Vec<Part>,
    look: (f32, f32),
    watching: bool,
    watched: Option<String>,
    typed: Option<String>,
}

/// The parts of the job, then what waits until it is done, the next one first.
fn list(live: &LiveStatus) -> Vec<Part> {
    let waiting = live.paused_tasks.iter().map(|task| Part {
        text: task.goal.clone(),
        state: PartState::Open,
        fact: crate::i18n::say("Waits for this job").to_string(),
    });
    live.parts.iter().cloned().chain(waiting).collect()
}

#[test]
fn the_list_ends_with_the_tasks_that_wait() {
    let live = LiveStatus {
        parts: vec![Part { text: "Find a bus".into(), state: PartState::Done, fact: String::new() }],
        paused_tasks: vec![buadive_agent::PausedTaskStatus::new("Write to Sam")],
        ..Default::default()
    };
    let list = list(&live);
    assert_eq!(list.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["Find a bus", "Write to Sam"]);
    assert!(!list[1].fact.is_empty());
}

impl View {
    fn new(st: &NotchWindowState) -> Self {
        let voice = st.shared.voice.ui_state();
        let live = st.shared.harness.status();
        let (on_screen, detailed) = {
            let cfg = st.shared.config.read();
            (cfg.shows_answers_on_screen() || cfg.reply_bubbles, cfg.notch_mode == buadive_core::NotchMode::Detailed)
        };
        let listening = st.shared.voice.is_listening();
        let provider = st.shared.config.read().provider.clone();
        let starting = st.shared.harness.providers.startup_status_for(&provider);
        let booting = starting.is_some() || live.activity == Activity::StartingCli;
        let cli_startup = booting.then_some("Getting ready").or(voice.reloading.then_some("Getting ready to listen"));
        let unread = is_compact_output_visible(&live.output_text, live.output_updated_at, st.dismissed_output_at);
        let asking = unread && !live.running && !live.question.is_empty();
        let ending = unread && !live.running && !asking && live.output_updated_at.is_some_and(|at| at.elapsed() < ENDING);
        let speaking = listening
            && (!voice.partial_transcript.trim().is_empty()
                || voice.rms_level > 0.014
                || st.wave.iter().any(|&v| v > 0.18));
        // An answer stays its whole time while somebody talks, also while the key is held.
        buadive_cursor::user_speaks(speaking || (listening && st.shared.config.read().hotkeys.hold_to_talk));
        // Also when the user said "stop".
        let stopped = st.stop_flash_until.is_some_and(|until| Instant::now() < until)
            || (!live.running && live.output_text.trim().eq_ignore_ascii_case("Cancelled by user.")
                && live.output_updated_at.is_some_and(|at| at.elapsed() < STOPPED));
        let on_card = on_screen && answers::belongs_on_screen(&live);
        let look = buadive_cursor::pointer_position().map_or((0., 0.4), |(x, y)| {
            let (hx, hy) = home();
            let (dx, dy) = ((x - hx) as f32, (y - hy) as f32);
            let far = dx.hypot(dy).max(1.);
            (dx / far, dy / far)
        });
        let names = buadive_core::heard::watching();
        let drawer = !on_screen && unread && !asking;
        let looking = st.tracking_mouse || st.peek_until.is_some_and(|until| Instant::now() < until);
        let free = !live.running && !speaking && !asking && !drawer && !ending && !stopped;
        let watched = (looking && free && !names.is_empty()).then(|| match names.as_slice() {
            [one] => one.clone(),
            many => format!("{} things", many.len()),
        });
        Self {
            watching: !names.is_empty(),
            watched,
            drawer,
            // In the detailed style it is open, and a click closes it.
            list: if st.list_open != detailed && live.running { list(&live) } else { Vec::new() },
            typed: st.typing.then(|| st.draft.clone()),
            voice, live, cli_startup, booting, listening, speaking, asking, ending, on_card, stopped, look,
        }
    }

    fn rows(&self) -> NotchRows<'_> {
        let live = &self.live;
        NotchRows {
            activity: live.activity,
            partial: self.voice.partial_transcript.trim(),
            thinking: &live.thinking_text,
            tools: &live.tool_text,
            // The bubble with "Undo" says what was done.
            output: if live.undo && !self.drawer { "Done" } else { &live.output_text },
            show_compact_output: self.drawer,
            network_badge: live.offline_retry.as_deref().or(live.network_badge.as_deref()),
            cli_startup: self.cli_startup,
            speaking: self.speaking,
            running: live.running,
            listening: self.listening,
            steps: live.steps,
            list: &self.list,
            asking: self.asking,
            finished: self.ending && live.succeeded,
            failed: self.ending && !live.succeeded,
            on_card: self.on_card && !live.undo,
            stopped: self.stopped,
            look: self.look,
            loader: self.watching.then(|| {
                static START: OnceLock<Instant> = OnceLock::new();
                (START.get_or_init(Instant::now).elapsed().as_secs_f32() / 1.8).fract()
            }),
            watched: self.watched.as_deref(),
            typed: self.typed.as_deref(),
        }
    }
}

fn tick_notch_animation(hwnd: Window) {
    {
        let mut guard = state_slot().lock();
        let Some(st) = guard.as_mut() else { return };
        let dt = st.last_tick.elapsed().as_secs_f32().min(0.05);
        st.last_tick = Instant::now();
        answers::update(st);
        let view = View::new(st);
        let live = &view.live;
        if !live.running {
            st.list_open = false;
        }
        let speaks = {
            let cfg = st.shared.config.read();
            cfg.voice.speak_answers && !ELSEWHERE.load(Ordering::Relaxed)
        };
        say_answer(live, &mut st.spoken, speaks);
        if !buadive_cursor::is_synthetic_escape_active() && escape_down() {
            buadive_voice::stop_speaking();
            st.shared.voice.speech_guard().cancel_on_barge_in();
            if live.running {
                let _ = buadive_cursor::emergency_release_all_inputs();
                st.shared.harness.lens.clear();
                st.shared.hub.request_cancel();
                st.stop_flash_until = Some(Instant::now() + STOPPED);
            }
        }
        follow_display(st, live.running || view.listening);

        let mic_feedback = st.mic_until.is_some_and(|end| Instant::now() < end);
        let busy = mic_feedback || st.typing || view.listening || live.running || view.booting || view.ending || view.stopped;
        st.expanded = busy || view.asking || view.drawer || view.watched.is_some();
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
        let wanted = if st.expanded { layout.size } else { compact::REST };
        let up = if floats(&st.shared.config.read()) { 1. } else { 0. };
        spring(&mut st.lift, &mut st.lift_vel, up, 20., dt);
        let mut resting = (st.lift - up).abs() < 0.002;
        if resting {
            (st.lift, st.lift_vel) = (up, 0.);
        }
        for (i, goal) in wanted.into_iter().enumerate() {
            soft_spring(&mut st.size[i], &mut st.size_vel[i], goal, dt);
            if (st.size[i] - goal).abs() < 0.2 && st.size_vel[i].abs() < 1.0 {
                (st.size[i], st.size_vel[i]) = (goal, 0.0);
            } else {
                resting = false;
            }
        }
        if st.slow && !resting {
            ensure_timer(hwnd, st, true);
        }
        if resting && (target - st.anim_progress).abs() < 0.001 && st.velocity.abs() < 0.04 {
            st.anim_progress = target;
            st.velocity = 0.0;
            // The face hops for a minute, then waits quietly for the answer.
            let hopping = view.asking && live.output_updated_at.is_some_and(|at| at.elapsed() < Duration::from_secs(60));
            // While a result is read aloud, Esc still has to be noticed.
            let quiet = if st.expanded {
                !(busy || hopping) && st.motion.is_still()
            } else {
                idle > DOZE + Duration::from_secs(3)
            };
            let aloud = buadive_voice::is_speaking() || st.shared.voice.speech_guard().is_speaking();
            if quiet && !aloud && !st.answers.is_aloud() {
                if view.watching && !notch_hidden(st) { slow_timer(hwnd, st) } else { ensure_timer(hwnd, st, false) }
            }
        }
    }
    render_and_present(hwnd);
}

fn render_and_present(hwnd: Window) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    // Presenting would show the window again. The animation tick still runs while hidden,
    // because it is also what watches for Esc during a task.
    if notch_hidden(st) {
        st.tracking_mouse = false;
        st.clear_hover();
        drop(guard);
        hide(hwnd);
        return;
    }
    let view = View::new(st);
    let rows = view.rows();
    let layout = compact::layout(&rows, st.font_reg, st.font_bold);
    let frame = compact::paint(
        &layout, st.size, st.anim_progress, st.scale, &st.motion, st.hovered, st.font_reg, st.font_bold,
    );
    st.layout = Some(layout);
    if let Some(frame) = frame {
        let place = Place { lift: st.lift, bottom: st.shared.config.read().bottom_notch };
        present(hwnd, &frame, st.scale, place);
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

#[test]
fn answers_and_questions_are_said_but_not_confirmations() {
    let live = |text: &str, quiet| LiveStatus {
        output_text: text.into(), output_updated_at: Some(Instant::now()), output_quiet: quiet, ..Default::default()
    };
    for (text, quiet, said) in [
        ("The shop closes at nine.", false, true),
        ("Shall I send it to Ana?", false, true),
        ("Opened YouTube", false, false),
        ("The tab is there", true, false),
        ("Cancelled by user.", false, false),
        ("", false, false),
    ] {
        assert_eq!(is_worth_saying(&live(text, quiet)), said, "{text}");
    }
    let asks = LiveStatus { question: vec!["Yes".into()], ..live("Shall I send it?", true) };
    assert!(is_worth_saying(&asks));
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
        soft_spring(&mut at, &mut speed, 300., 0.016);
        assert!((66. ..=305.).contains(&at));
    }
    assert!((at - 300f32).abs() < 0.2 && speed.abs() < 1.);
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

/// The island: round at every corner, and `edge` smaller on all sides.
fn island_path(w: f32, h: f32, r: f32, edge: f32) -> Option<tiny_skia::Path> {
    let r = (r.min(w * 0.5).min(h * 0.5) - edge).max(0.);
    // This far along the side, a curve is a part of a circle.
    let k = r * 0.4477;
    let (l, t, w, h) = (edge, edge, w - edge, h - edge);
    let mut pb = PathBuilder::new();
    pb.move_to(l + r, t);
    pb.line_to(w - r, t);
    pb.cubic_to(w - k, t, w, t + k, w, t + r);
    pb.line_to(w, h - r);
    pb.cubic_to(w, h - k, w - k, h, w - r, h);
    pb.line_to(l + r, h);
    pb.cubic_to(l + k, h, l, h - k, l, h - r);
    pb.line_to(l, t + r);
    pb.cubic_to(l, t + k, l + k, t, l + r, t);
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
    let stem = path.trim_end_matches(".png");
    for (name, open, sample) in compact::samples() {
        let picture = compact::picture(open, &sample, 1.5).ok_or_else(|| anyhow!("Could not paint {name}"))?;
        picture.save_png(format!("{stem}-{name}.png"))?;
        if name == "working" {
            picture.save_png(path)?;
        }
    }
    Ok(())
}

/// The words of the tray icon.
fn tray_words(cfg: &AppConfig) -> [&'static str; 3] {
    ["Doable · Click to toggle the mic · Right-click to open or quit", "Open Doable", "Quit Doable"]
        .map(|words| tr(cfg.ui_language, words))
}
