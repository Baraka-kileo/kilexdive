mod accounts;
mod greet;
mod memory;
mod pages;
mod pet;
mod replies;
mod parts;
mod providers;
mod settings;
#[cfg(target_os = "macos")]
pub(crate) use settings::permissions::reset_after_update;
mod chat;
mod timeline;
use crate::i18n::{self, tr};
use buadive_agent::{
    run_sandbox_deterministic_tests, run_test_case, AgentHarness, LiveStatus, TestCaseResult,
    TestMode,
};
use buadive_core::trace::CompletedRun;
use buadive_core::{
    AppConfig, NotchMode, ProviderKind, ReasoningEffort, RunTrace, SpeechModel,
    SteerEvent, SteeringHub, TraceEventKind, UiLanguage, Uuid,
};
use buadive_providers::{
    discovery::fallback_models, probe_all_providers, test_byok_connection, ModelInfo, ProviderStatus,
};
use buadive_voice::{
    list_input_devices, IncrementalWordSteerer, SteerDecision, VoiceEngine, VoiceUiState,
};
#[cfg(target_os = "linux")]
mod jev;
use parking_lot::RwLock;
use rune::{
    col, el, icon, row, text, App, AppHandle, AppSpec, CloseResponse, Color, ColorScheme, Cx, El, Icon, Key,
    KeyEvent, ScrollSpec, TextEdit, TextStyle, Titlebar, Tx,
};
use rune_kit::{
    Button, ButtonSkin, ButtonVariant, ControlSize, IconButton, Kit, Slider, Switch, TextInput,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

// Crisp 16x16 minimal Lucide-style vector icons
static ICON_NEW: Icon = Icon {
    name: "dive-add",
    view: 16.,
    body: r#"<path d="M8 3v10M3 8h10" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/>"#,
};
static ICON_NEXT: Icon = Icon {
    name: "dive-next",
    view: 16.,
    body: r#"<path d="m6.5 4 4 4-4 4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_CHEVRON_DOWN: Icon = Icon {
    name: "dive-chevron-down",
    view: 16.,
    body: r#"<path d="m4 6 4 4 4-4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_THOUGHT: Icon = Icon {
    name: "dive-thought",
    view: 16.,
    body: r#"<path d="M8 3.4a2 2 0 0 0-2 1.9 2 2 0 0 0-1.5 3.1 2 2 0 0 0 1.3 3.2 2 2 0 0 0 2.2 1.4V3.4Z" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round" fill="none"/><path d="M8 3.4a2 2 0 0 1 2 1.9 2 2 0 0 1 1.5 3.1 2 2 0 0 1-1.3 3.2 2 2 0 0 1-2.2 1.4V3.4Z" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round" fill="none"/><path d="M5.6 6.2h1.3M9.1 6.2h1.3M5.2 9.1h1.6M9.2 9.1h1.6M8 13v.9" stroke="currentColor" stroke-width="1.0" stroke-linecap="round"/>"#,
};
static ICON_CHECK_CIRCLE: Icon = Icon {
    name: "dive-check-circle",
    view: 16.,
    body: r#"<circle cx="8" cy="8" r="6.2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="m5.2 8.2 1.9 1.9 3.7-4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_TOOL: Icon = Icon {
    name: "dive-tool",
    view: 16.,
    body: r#"<path d="M10.4 2.6a3 3 0 0 0-3.3 4L2.7 11a1.25 1.25 0 1 0 1.8 1.8l4.4-4.4a3 3 0 0 0 4-3.3L11 7.1 9.4 7 9.3 5.4l1.1-2.8Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" stroke-linecap="round" fill="none"/>"#, 
};
static ICON_COPY: Icon = Icon {
    name: "buadive-copy",
    view: 16.0,
    body: r#"<rect x="5.5" y="5.5" width="7.5" height="7.5" rx="1.5" stroke="currentColor" stroke-width="1.25" fill="none"/><path d="M3.5 10.5H3A1.2 1.2 0 0 1 1.8 9.3V3A1.2 1.2 0 0 1 3 1.8H9.3A1.2 1.2 0 0 1 10.5 3V3.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none"/>"#,
};
static ICON_STOP: Icon = Icon {
    name: "buadive-stop",
    view: 16.0,
    body: r#"<rect x="4" y="4" width="8" height="8" rx="1.6" fill="currentColor"/>"#,
};
static ICON_WIN_MIN: Icon = Icon {
    name: "buadive-win-min",
    view: 16.0,
    body: r#"<path d="M3.5 8.5H12.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
};
static ICON_WIN_MAX: Icon = Icon {
    name: "buadive-win-max",
    view: 16.0,
    body: r#"<rect x="4" y="4" width="8" height="8" rx="1.2" stroke="currentColor" stroke-width="1.2" fill="none"/>"#,
};
static ICON_WIN_CLOSE: Icon = Icon {
    name: "buadive-win-close",
    view: 16.0,
    body: r#"<path d="M4.2 4.2L11.8 11.8M11.8 4.2L4.2 11.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#,
};

static DARK: AtomicBool = AtomicBool::new(true);
fn is_dark() -> bool { DARK.load(Ordering::Relaxed) }
fn shade(dark: u32, light: u32) -> Color { Color::srgb(if is_dark() { dark } else { light }) }
fn bg_void() -> Color { shade(0x212121, 0xFFFFFF) }
fn bg_sidebar() -> Color { shade(0x181818, 0xF9F9F9) }
fn bg_surface() -> Color { shade(0x2C2C2C, 0xF4F4F4) }
fn bg_elevated() -> Color { shade(0x3A3A3A, 0xE8E8E8) }
fn bg_hover() -> Color { shade(0x454545, 0xDEDEDE) }
/// The box to write in, and what opens over the page.
fn bg_field() -> Color { shade(0x303030, 0xFFFFFF) }
fn bg_menu() -> Color { shade(0x353535, 0xFFFFFF) }
/// The chosen one of a few small buttons.
fn bg_chosen() -> Color { shade(0x555555, 0xFFFFFF) }
fn bg_code() -> Color { shade(0x1A1A1A, 0xECECEC) }
fn border_subtle() -> Color { shade(0x383838, 0xE6E6E6) }
fn border_strong() -> Color { shade(0x505050, 0xCDCDCD) }
fn text_primary() -> Color { shade(0xF5F5F5, 0x0D0D0D) }
fn text_muted() -> Color { shade(0xB9B9B9, 0x555555) }
fn text_dim() -> Color { shade(0x949494, 0x707070) }
fn good() -> Color { shade(0x62CF95, 0x14794A) }
fn bad() -> Color { shade(0xFF8B80, 0xBA2D22) }
/// The chosen colour, light enough on dark and dark enough on white.
fn accent() -> Color {
    let a = buadive_cursor::style::accent();
    let (r, g, b) = if is_dark() { a.light } else { a.main };
    Color::srgb_u8(r, g, b)
}
fn success_color() -> Color { good() }
fn warning_color() -> Color { bad() }
fn timing_color() -> Color { text_dim() }
fn on_accent() -> Color { shade(0x1F0812, 0xFFFFFF) }
/// Small words in the chosen colour.
fn link() -> Color {
    let (r, g, b) = buadive_cursor::style::accent().deep;
    if is_dark() { accent().mix(Color::srgb(0xFFFFFF), 0.25) } else { Color::srgb_u8(r, g, b) }
}

/// What the model can do that is nearest to what is wanted. Of two that are as near, the one that thinks more.
fn nearest_effort(can: &[ReasoningEffort], wanted: ReasoningEffort) -> ReasoningEffort {
    const ORDER: [ReasoningEffort; 5] = [ReasoningEffort::None, ReasoningEffort::Low, ReasoningEffort::Medium, ReasoningEffort::High, ReasoningEffort::XHigh];
    let rank = |e: &ReasoningEffort| ORDER.iter().position(|x| x == e).unwrap_or(0) as i32;
    can.iter().copied().min_by_key(|e| ((rank(e) - rank(&wanted)).abs(), -rank(e))).unwrap_or(wanted)
}

pub use chat::keep_step_pictures;

static PICTURE_BUSY: AtomicBool = AtomicBool::new(false);
/// The page with the running task is open, so a picture of it would be seen.
static PICTURE_SEEN: AtomicBool = AtomicBool::new(false);
/// The window should open on the page with all notes.
pub static OPEN_NOTES: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Home,
    Activity,
    Notes,
    Shortcuts,
    Learn,
    Settings,
    /// Every run with all its events.
    Timeline,
    /// The checks of this computer.
    Tests,
}

pub struct AppDeps {
    pub harness: AgentHarness,
    pub voice: VoiceEngine,
    pub hub: SteeringHub,
    pub config: Arc<RwLock<AppConfig>>,
    pub runtime: tokio::runtime::Handle,
    pub open_companion_signal: Arc<AtomicBool>,
    pub quit_signal: Arc<AtomicBool>,
    pub instance: Arc<crate::instance::Instance>,
    pub new_session_signal: Arc<AtomicBool>,
    /// Set when a settings change should move the session to a new provider conversation.
    pub reconfigured_signal: Arc<AtomicBool>,
    pub start_in_background: bool,
}

// The capture thread may still be draining audio after a mute request.
fn capture_state(mut state: VoiceUiState, enabled: bool) -> VoiceUiState {
    state.listening &= enabled;
    if !state.listening {
        state.partial_transcript.clear();
        state.rms_level = 0.;
        state.waveform.fill(0.);
    }
    state
}

impl AppDeps {
    fn companion_voice(&self) -> VoiceUiState {
        capture_state(self.voice.ui_state(), self.voice.is_listening())
    }
}

/// One clipboard owner that lives as long as the app.
///
/// X11 clipboard contents are served by the owning process. Creating a fresh
/// `arboard::Clipboard` per copy meant its owner window was destroyed right after
/// arboard's 100 ms handover wait, so Klipper — which reads the clipboard
/// synchronously on plasmashell's main thread — could miss it and stall the whole
/// shell in `QXcbClipboard::waitForClipboardEvent()` (KDE bug 446581). A single
/// long-lived owner answers clipboard-manager requests immediately and keeps the
/// copied text available after the click.
fn write_clipboard(text: &str) -> Result<(), arboard::Error> {
    static CLIPBOARD: parking_lot::Mutex<Option<arboard::Clipboard>> = parking_lot::Mutex::new(None);
    let mut guard = CLIPBOARD.lock();
    if guard.is_none() {
        *guard = Some(arboard::Clipboard::new()?);
    }
    let clipboard = guard.as_mut().expect("clipboard was just initialized");
    #[cfg(target_os = "linux")]
    let result = {
        use arboard::SetExtLinux;
        // Keep large run data out of Klipper's history (KDE's password-manager hint).
        clipboard.set().exclude_from_history().text(text.to_owned())
    };
    #[cfg(not(target_os = "linux"))]
    let result = clipboard.set_text(text.to_owned());
    result
}

#[cfg(all(windows, target_arch = "x86_64"))]
enum SpeechPack {
    Missing,
    Installing(u8),
    Ready,
    Failed(String),
}

/// How many fallback Gemini keys have a field. The credential store limits how much one entry holds.
const GEMINI_FALLBACKS: usize = 9;

/// Windows keeps at most 1280 characters in one credential.
const GEMINI_KEYS_MAX_CHARS: usize = 1200;

/// Finds Gemini keys in pasted text: one per line, in a list, or as `NAME=key`.
fn gemini_keys_in(text: &str) -> Vec<&str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)))
        .filter(|word| word.len() >= 30 && word.contains(|c: char| c.is_ascii_digit()))
        .collect()
}

/// The field for one saved Gemini key. Keys beyond the last field stay together in it.
fn gemini_key_field(api: &buadive_core::config::ByokConfig, index: usize) -> TextEdit {
    let keys = api.gemini_keys();
    let text = if index == GEMINI_FALLBACKS {
        keys.get(index..).unwrap_or_default().join(",")
    } else {
        keys.get(index).copied().unwrap_or_default().to_string()
    };
    TextEdit::new(&text)
}

pub struct CompanionState {
    deps: Option<Arc<AppDeps>>,
    app_handle: Option<AppHandle<CompanionState>>,

    tab: ActiveTab,
    goal_edit: TextEdit,
    model_edit: TextEdit,
    hotkey_edit: TextEdit,
    mic_recorder: rune_kit::ShortcutRecorderState,
    openai_key_edit: TextEdit,
    openai_url_edit: TextEdit,
    anthropic_key_edit: TextEdit,
    anthropic_url_edit: TextEdit,
    gemini_key_edit: TextEdit,
    gemini_fallback_edits: [TextEdit; GEMINI_FALLBACKS],
    freebuff_key_edit: TextEdit,
    gemini_url_edit: TextEdit,
    quick_google_edit: TextEdit,
    quick_jev_edit: TextEdit,
    quick_testing: bool,
    /// How fast the quick brain answered, or why it did not.
    quick_result: Option<(bool, String)>,
    #[cfg(target_os = "linux")]
    jev_key: jev::KeyForm,

    recording_hotkey: bool,
    hotkey_error: Option<String>,
    byok_test_id: Option<Uuid>,
    byok_test_status: Option<(bool, String)>,
    trace_engine: providers::trace_engine::TraceEngineState,
    network_checking: bool,
    network_summary: Option<String>,
    preview_startup: Option<ProviderKind>,
    active_lens_label: Option<String>,
    /// Speech model picked in Settings. It becomes active once its file is installed.
    speech_model: SpeechModel,
    speech_installed: bool,

    text_steerer: IncrementalWordSteerer,
    text_session: u64,
    selected_run_id: Option<String>,
    pending_clear_recent: Vec<CompletedRun>,
    details: bool,
    open_trace: Option<String>,
    chat_thumb_h: rune::Live<f32>,
    chat_thumb_y: rune::Live<[f32; 2]>,
    chat_far: bool,
    settings_page: usize,
    #[cfg(target_os = "macos")]
    permissions: settings::permissions::Permissions,
    update_status: String,
    checking: bool,
    connecting: Option<ProviderKind>,
    signout_confirm: Option<ProviderKind>,
    logging_out: bool,
    account_name: TextEdit,
    adding_account: Option<ProviderKind>,
    remove_confirm: bool,
    discovery_version: u64,
    connection_note: Option<String>,
    installing: Option<u8>,
    /// Percent of the natural voice that is here.
    natural_installing: Option<u8>,
    /// All of it is here.
    natural_ready: bool,
    setup_error: Option<String>,
    /// Downloads on disk with their sizes, for their delete buttons.
    downloads: Vec<(crate::install::storage::Downloaded, u64)>,
    /// The download waiting for a second press before it is deleted.
    confirm_delete: Option<crate::install::storage::Downloaded>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    speech_pack: SpeechPack,
    onejev_installing: Option<u8>,
    onejev_error: Option<String>,
    reflex_installing: Option<u8>,
    reflex_error: Option<String>,
    ultra_fast_installing: Option<u8>,
    ultra_fast_error: Option<String>,
    vision_update_dismissed: bool,
    preview_vision_update: bool,
    setup_page: Option<usize>,
    intro_seconds: f32,
    toast: Option<String>,

    // Cached snapshots updated from background events / sync tick
    cfg_snapshot: AppConfig,
    live_status: LiveStatus,
    voice_ui: VoiceUiState,
    input_devices: Vec<String>,
    runs: Vec<RunTrace>,
    providers: Vec<ProviderStatus>,
    discovering_providers: bool,
    custom_test_edit: TextEdit,
    test_results: Vec<TestCaseResult>,
    test_running: bool,
    /// What the pages remember.
    p: pages::Pages,
    mem: memory::Page,
}

impl CompanionState {
    fn from_deps(deps: Arc<AppDeps>, handle: Option<AppHandle<CompanionState>>) -> Self {
        let cfg = deps.config.read().clone();
        let stride = cfg.voice.steer_word_stride;
        let runs = deps.harness.traces.runs();
        Self {
            tab: ActiveTab::Home,
            goal_edit: TextEdit::new(""),
            model_edit: TextEdit::new(&cfg.model),
            hotkey_edit: TextEdit::new(&cfg.hotkeys.toggle_notch),
            mic_recorder: rune_kit::ShortcutRecorderState::new(cfg.hotkeys.toggle_notch.parse().ok()),
            openai_key_edit: TextEdit::new(&cfg.api().openai_api_key),
            openai_url_edit: TextEdit::new(&cfg.api().openai_base_url),
            anthropic_key_edit: TextEdit::new(&cfg.api().anthropic_api_key),
            anthropic_url_edit: TextEdit::new(&cfg.api().anthropic_base_url),
            gemini_key_edit: gemini_key_field(cfg.api(), 0),
            gemini_fallback_edits: std::array::from_fn(|i| gemini_key_field(cfg.api(), i + 1)),
            freebuff_key_edit: TextEdit::new(&cfg.api().freebuff_api_key),
            gemini_url_edit: TextEdit::new(&cfg.api().gemini_base_url),
            quick_google_edit: TextEdit::new(&cfg.quick_google_key),
            quick_jev_edit: TextEdit::new(&cfg.quick_jev_key),
            quick_testing: false,
            quick_result: None,
            #[cfg(target_os = "linux")]
            jev_key: jev::KeyForm::new(),
            recording_hotkey: false,
            hotkey_error: None,
            byok_test_id: None,
            byok_test_status: None,
            trace_engine: Default::default(),
            network_checking: false,
            network_summary: None,
            preview_startup: None,
            active_lens_label: None,
            speech_model: SpeechModel::from_path(&cfg.voice.stt_model_path),
            speech_installed: SpeechModel::from_path(&cfg.voice.stt_model_path).installed_path().is_some(),
            text_session: buadive_voice::next_session(),
            text_steerer: IncrementalWordSteerer::new(stride),
            details: false,
            open_trace: None,
            chat_thumb_h: rune::Live::new(0.0),
            chat_thumb_y: rune::Live::new([0.0, 0.0]),
            chat_far: false,
            settings_page: 0,
            #[cfg(target_os = "macos")]
            permissions: settings::permissions::Permissions::check(),
            update_status: if cfg.automatic_updates {
                "Automatic updates enabled".into()
            } else {
                "Automatic updates disabled".into()
            },
            checking: false,
            connecting: None,
            signout_confirm: None,
            logging_out: false,
            account_name: TextEdit::new(""),
            adding_account: None,
            remove_confirm: false,
            discovery_version: 0,
            connection_note: None,
            installing: None,
            natural_installing: None,
            natural_ready: crate::install::natural_voice_folder().is_some(),
            setup_error: None,
            downloads: crate::install::storage::downloaded(),
            confirm_delete: None,
            #[cfg(all(windows, target_arch = "x86_64"))]
            speech_pack: if crate::install::piper::directory().is_ok_and(|p| crate::install::piper::ready(&p)) {
                SpeechPack::Ready
            } else { SpeechPack::Missing },
            onejev_installing: None,
            onejev_error: None,
            reflex_installing: None,
            reflex_error: None,
            ultra_fast_installing: None,
            ultra_fast_error: None,
            vision_update_dismissed: false,
            preview_vision_update: false,
            setup_page: (!welcome_marker().is_file()).then_some(0),
            intro_seconds: 0.,
            selected_run_id: None,
            pending_clear_recent: Vec::new(),
            toast: None,
            live_status: deps.harness.status(),
            voice_ui: deps.companion_voice(),
            input_devices: list_input_devices(),
            runs,
            providers: Vec::new(),
            discovering_providers: true,
            custom_test_edit: TextEdit::new("Open Calculator and compute 57 * 8"),
            test_results: Vec::new(),
            test_running: false,
            p: pages::Pages::new({ buadive_core::chats::begin(); buadive_core::activity::list() }, buadive_core::shortcuts::list()),
            mem: memory::Page::default(),
            cfg_snapshot: cfg,
            deps: Some(deps),
            app_handle: handle,
        }
    }

    /// Demo / preview state used for headless `--snap` visual verification.
    pub fn preview_demo() -> Self {
        let cfg = AppConfig::default();
        let mut demo_run = RunTrace::new(
            "open youtube and go to mrbeast",
            "antigravity",
            "gemini-helium",
            "low",
        );
        demo_run.events.push(
            buadive_core::TraceEvent::new(
                0,
                TraceEventKind::DomSnapshot,
                "Initial UIA DOM (42 nodes)",
                "WIN: \"Calculator\" (ApplicationFrameHost.exe)\ne8 text \"Display is 456\" @(1706,533)\ne19 btn \"Clear\" @(1784,727) [inv]",
            )
            .with_duration(64),
        );
        demo_run.events.push(buadive_core::TraceEvent::new(
            1,
            TraceEventKind::WordSteer,
            "Live 3-Word Steer (6 words)",
            "Full: \"open youtube and go to mrbeast\" | New: \"go to mrbeast\"",
        ));
        demo_run.events.push(
            buadive_core::TraceEvent::new(
                1,
                TraceEventKind::ModelThought,
                "Plan Thought",
                "Open MrBeast channel videos directly via fast-path URL.",
            )
            .with_duration(1820),
        );
        demo_run.events.push(
            buadive_core::TraceEvent::new(1, TraceEventKind::ToolCall, "Tool: open_url", "")
                .with_tool(
                    "open_url",
                    serde_json::json!({ "url": "https://www.youtube.com/@MrBeast/videos" }),
                ),
        );
        demo_run.events.push(
            buadive_core::TraceEvent::new(
                1,
                TraceEventKind::ToolResult,
                "Opening youtube.com/@MrBeast (485ms)",
                "Opened URL https://www.youtube.com/@MrBeast/videos",
            )
            .with_duration(485),
        );
        demo_run.events.push(
            buadive_core::TraceEvent::new(
                2,
                TraceEventKind::DomChangeSteer,
                "Live UIA DOM Change",
                "~ window changed: \"Main: MrBeast - YouTube\" (Dia.exe)\n+ e25 text \"MrBeast, verified\"\n+ e26 text \"@MrBeast\"",
            )
            .with_duration(88),
        );
        demo_run.events.push(
            buadive_core::TraceEvent::new(
                2,
                TraceEventKind::RunCompleted,
                "Done",
                "Opened YouTube and navigated to MrBeast's channel videos.",
            )
            .with_duration(6420),
        );
        demo_run.total_ms = Some(6420);
        demo_run.success = Some(true);
        let rid = demo_run.run_id.clone();

        Self {
            deps: None,
            app_handle: None,
            tab: ActiveTab::Home,
            goal_edit: TextEdit::new(""),
            model_edit: TextEdit::new(&cfg.model),
            hotkey_edit: TextEdit::new(&cfg.hotkeys.toggle_notch),
            mic_recorder: rune_kit::ShortcutRecorderState::new(cfg.hotkeys.toggle_notch.parse().ok()),
            openai_key_edit: TextEdit::new(""),
            openai_url_edit: TextEdit::new(""),
            anthropic_key_edit: TextEdit::new(""),
            anthropic_url_edit: TextEdit::new(""),
            gemini_key_edit: TextEdit::new(""),
            gemini_fallback_edits: std::array::from_fn(|_| TextEdit::new("")),
            freebuff_key_edit: TextEdit::new(""),
            gemini_url_edit: TextEdit::new(""),
            quick_google_edit: TextEdit::new(""),
            quick_jev_edit: TextEdit::new(""),
            quick_testing: false,
            quick_result: None,
            #[cfg(target_os = "linux")]
            jev_key: jev::KeyForm::new(),
            recording_hotkey: false,
            hotkey_error: None,
            byok_test_id: None,
            byok_test_status: None,
            trace_engine: Default::default(),
            network_checking: false,
            network_summary: Some("Online · 24 ms".into()),
            preview_startup: None,
            active_lens_label: None,
            speech_model: SpeechModel::Cohere2Nano,
            speech_installed: true,
            text_session: buadive_voice::next_session(),
            text_steerer: IncrementalWordSteerer::new(3),
            details: false,
            open_trace: None,
            chat_thumb_h: rune::Live::new(0.0),
            chat_thumb_y: rune::Live::new([0.0, 0.0]),
            chat_far: false,
            settings_page: 0,
            #[cfg(target_os = "macos")]
            permissions: settings::permissions::Permissions::preview(true),
            update_status: if cfg.automatic_updates {
                "Automatic updates enabled".into()
            } else {
                "Automatic updates disabled".into()
            },
            checking: false,
            connecting: None,
            signout_confirm: None,
            logging_out: false,
            account_name: TextEdit::new(""),
            adding_account: None,
            remove_confirm: false,
            discovery_version: 0,
            connection_note: None,
            installing: None,
            natural_installing: None,
            natural_ready: true,
            setup_error: None,
            downloads: Vec::new(),
            confirm_delete: None,
            #[cfg(all(windows, target_arch = "x86_64"))]
            speech_pack: SpeechPack::Missing,
            onejev_installing: None,
            onejev_error: None,
            reflex_installing: None,
            reflex_error: None,
            ultra_fast_installing: None,
            ultra_fast_error: None,
            vision_update_dismissed: false,
            preview_vision_update: false,
            setup_page: None,
            intro_seconds: 3.,
            selected_run_id: Some(rid.clone()),
            pending_clear_recent: Vec::new(),
            toast: None,
            live_status: LiveStatus {
                running: false,
                step: 2,
                goal: "open youtube and go to mrbeast".into(),
                status_text: "Ready · Cohere Transcribe 2 Nano · Alt+Shift+Space".into(),
                last_run_id: None,
                thinking_text: "Open MrBeast channel videos directly via fast-path URL.".into(),
                tool_text: "Opening youtube.com".into(),
                tool_history: vec!["Opening youtube.com".into()],
                output_text: "Opened YouTube and navigated to MrBeast's channel videos.".into(),
                output_updated_at: None,
                ..LiveStatus::default()
            },
            voice_ui: VoiceUiState {
                ready: true,
                listening: false,
                mic_name: "Microphone (Brio 105)".into(),
                backend_label: "Cohere Transcribe 2 Nano (0.6.0)".into(),
                last_heard: "open youtube and go to mrbeast".into(),
                rms_level: 0.012,
                ..Default::default()
            },
            input_devices: vec![
                "Microphone (Brio 105)".into(),
                "Microphone Array (Intel Smart Sound Technology)".into(),
            ],
            runs: vec![demo_run],
            providers: vec![
                ProviderStatus {
                    kind: ProviderKind::Antigravity,
                    id: "antigravity".into(),
                    label: "Antigravity (agy acp)".into(),
                    short_label: "Antigravity".into(),
                    command: "agy".into(),
                    installed: true,
                    outdated: None,
                    signed_in: Some(true),
                    account_email: None,
                    executable_path: Some(r"C:\Users\alish\AppData\Local\agy\bin\agy.EXE".into()),
                    protocol: "acp-stdio (warm)".into(),
                    login_command: "agy login".into(),
                    supports_effort: true,
                    effort_levels: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
                    supports_vision: true,
                    models: vec![
                        ModelInfo {
                            id: "gemini-helium".into(),
                            name: "Gemini Helium".into(),
                            description: "Ultra-fast default".into(),
                            supported_efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
                        },
                        ModelInfo {
                            id: "gemini-4-neon".into(),
                            name: "Gemini Neon".into(),
                            description: "Balanced reasoning".into(),
                            supported_efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
                        },
                        ModelInfo {
                            id: "gemini-4-carbon".into(),
                            name: "Gemini Carbon".into(),
                            description: "Deep reasoning".into(),
                            supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
                        },
                    ],
                    source: "live-acp".into(),
                },
                ProviderStatus {
                    kind: ProviderKind::Codex,
                    id: "codex".into(),
                    label: "OpenAI Codex".into(),
                    short_label: "Codex".into(),
                    command: "codex".into(),
                    installed: true,
                    outdated: None,
                    signed_in: Some(true),
                    account_email: None,
                    executable_path: Some(r"C:\Users\alish\AppData\Roaming\npm\codex.cmd".into()),
                    protocol: "codex exec".into(),
                    login_command: "codex login".into(),
                    supports_effort: true,
                    effort_levels: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
                    supports_vision: true,
                    models: vec![ModelInfo {
                        id: "gpt-6.3-astra".into(),
                        name: "GPT-6.3-Astra".into(),
                        description: "OpenAI Codex flagship".into(),
                        supported_efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
                    }],
                    source: "live-rpc".into(),
                },
                ProviderStatus {
                    kind: ProviderKind::Claude,
                    id: "claude".into(),
                    label: "Claude Code".into(),
                    short_label: "Claude".into(),
                    command: "claude".into(),
                    installed: true,
                    outdated: None,
                    signed_in: Some(true),
                    account_email: None,
                    executable_path: Some(r"C:\Users\alish\AppData\Roaming\npm\claude.cmd".into()),
                    protocol: "stream-json".into(),
                    login_command: "claude auth login".into(),
                    supports_effort: true,
                    effort_levels: vec!["low".into(), "medium".into(), "high".into()],
                    supports_vision: true,
                    models: vec![ModelInfo {
                        id: "sonnet".into(),
                        name: "Claude Sonnet".into(),
                        description: "Fast Claude model".into(),
                        supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
                    }],
                    source: "catalog".into(),
                },
            ],
            discovering_providers: false,
            custom_test_edit: TextEdit::new("Open Calculator and compute 57 * 8"),
            test_results: Vec::new(),
            test_running: false,
            p: pages::Pages::new(Vec::new(), Vec::new()),
            mem: memory::Page::default(),
            cfg_snapshot: cfg,
        }
    }

    // Startup guards can enter and leave without a trace event. Never reuse a
    // previous provider's label while the user switches models.
    fn cli_starting(&self) -> bool {
        let provider = &self.cfg_snapshot.provider;
        if let Some(deps) = &self.deps {
            deps.harness.providers.startup_status_for(provider).is_some()
        } else {
            self.preview_startup.as_ref() == Some(provider)
        }
    }

    fn lang(&self) -> UiLanguage {
        self.cfg_snapshot.ui_language
    }

    fn set_ui_language(&mut self, lang: UiLanguage) {
        if self.cfg_snapshot.ui_language == lang {
            return;
        }
        self.cfg_snapshot.ui_language = lang;
        self.commit_config(true);
        crate::notch::wake();
    }

    fn sync_from_live(&mut self) {
        let Some(ref deps) = self.deps else { return };
        let lang = self.lang();
        self.live_status = deps.harness.status();
        self.voice_ui = deps.companion_voice();
        self.active_lens_label = deps.harness.lens.current().map(|sel| {
            let win = if sel.window_title.is_empty() {
                tr(lang, "selected region").to_string()
            } else {
                truncate(&sel.window_title, 28)
            };
            format!("Spot you picked ({:?}) · {}", sel.mode, win)
        });
        self.sync_runs(deps.harness.traces.runs());
    }

    fn sync_runs(&mut self, runs: Vec<RunTrace>) {
        let previous = self.runs.last();
        let latest = runs.last();
        let new_run = previous.map(|r| &r.run_id) != latest.map(|r| &r.run_id);
        // A follow-up reuses the run ID. Batched updates can skip the idle state between commands.
        let follow_up = previous.zip(latest).is_some_and(|(old, new)| new.command_count > old.command_count);
        if new_run || follow_up || self.selected_run_id.is_none() {
            self.selected_run_id = latest.map(|r| r.run_id.clone());
        }
        self.runs = runs;
        self.refresh_pages();
    }

    /// Dark, light, or the same as Windows.
    fn show_theme(&self) {
        if let Some(app) = &self.app_handle {
            app.set_color_scheme(match self.cfg_snapshot.theme.as_str() {
                "light" => ColorScheme::Light,
                "windows" => ColorScheme::System,
                _ => ColorScheme::Dark,
            });
        }
    }

    /// Takes a message away after a while. The next one starts anew.
    fn fade_toast(&self) {
        static SHOWN: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);
        let (Some(toast), Some(deps), Some(app)) = (&self.toast, &self.deps, &self.app_handle) else { return };
        let mut shown = SHOWN.lock();
        if shown.as_ref() == Some(toast) { return; }
        *shown = Some(toast.clone());
        let (toast, app) = (toast.clone(), app.clone());
        deps.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(3500 + 45 * toast.chars().count().min(160) as u64)).await;
            app.update(move |s, _| {
                if s.toast.as_ref() == Some(&toast) { s.toast = None; }
                let mut shown = SHOWN.lock();
                if shown.as_ref() == Some(&toast) { *shown = None; }
            });
        });
    }

    fn copy_text(&mut self, payload: &str, label: &str) {
        let lang = self.lang();
        match write_clipboard(payload) {
            Ok(_) => self.toast = Some(i18n::copied_to_clipboard(lang, label)),
            Err(e) => self.toast = Some(i18n::clipboard_error(lang, e)),
        }
    }

    fn handle_goal_changed(&mut self) {
        if self.goal_edit.text.trim().is_empty() {
            self.text_steerer.reset();
            self.text_session = buadive_voice::next_session();
            return;
        }
        if !self.cfg_snapshot.live_word_steer { return; }
        if let SteerDecision::EmitPartial { full, delta, word_count, .. } =
            self.text_steerer.on_partial(&self.goal_edit.text, true)
        {
            self.type_here();
            if let Some(deps) = &self.deps {
                deps.hub.send(SteerEvent::text_partial(full, delta, word_count).in_session(self.text_session));
            }
        }
    }

    fn submit_goal(&mut self) {
        let raw = self.goal_edit.text.trim();
        if raw.is_empty() { return; }
        if let Some(commands) = buadive_core::app_command::parse(raw).filter(|_| !self.text_steerer.has_started()) {
            if let Some(deps) = &self.deps {
                deps.hub.send_app_commands(&commands);
            }
            self.goal_edit = TextEdit::new("");
            return;
        }
        if let Some(request) = buadive_core::later::parse(raw).filter(|_| !self.text_steerer.has_started()) {
            if let Some(deps) = &self.deps {
                deps.hub.send_later(request);
            }
            self.goal_edit = TextEdit::new("");
            return;
        }
        // An old chat stays in view until its new message is there. See `refresh_pages`.
        let goes_on = self.tab == ActiveTab::Activity && self.p.task_open.is_some() && !self.live_status.running && self.deps.is_some();
        if let SteerDecision::Finalize { full, word_count, .. } = self.text_steerer.on_final(raw) {
            self.type_here();
            if let Some(deps) = &self.deps {
                deps.hub.send(SteerEvent::text_final(full, word_count).in_session(self.text_session));
            }
        }
        if !goes_on { self.tab = ActiveTab::Home; }
        self.text_session = buadive_voice::next_session();
        self.goal_edit = TextEdit::new("");
    }

    fn finish_setup(&mut self) {
        let path = welcome_marker();
        if let Err(err) = std::fs::create_dir_all(path.parent().unwrap()).and_then(|_| std::fs::write(path, "1")) {
            self.toast = Some(i18n::could_not_remember_setup(self.lang(), err));
        }
        self.setup_page = None;
        self.tab = ActiveTab::Home;
    }

    fn connect_provider(&mut self, kind: ProviderKind, installed: bool, logout: bool) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.connecting.is_some() || deps.harness.status().running { return; }
        let lang = self.lang();
        if logout && self.signout_confirm.as_ref() != Some(&kind) {
            self.signout_confirm = Some(kind.clone());
            self.connection_note = Some(if self.cfg_snapshot.account(&kind).is_none() {
                i18n::sign_out_shared_account(lang, kind.short_name())
            } else {
                i18n::sign_out_this_account(lang, kind.short_name())
            });
            return;
        }
        self.signout_confirm = None;
        self.logging_out = logout;
        self.discovery_version += 1;
        self.discovering_providers = false;
        self.connection_note = if kind == ProviderKind::OpenCode && !logout {
            Some(tr(lang, "Choose a provider in the OpenCode terminal. For local models, skip sign-in, configure OpenCode and refresh models here.").into())
        } else if kind == ProviderKind::Pi {
            Some(tr(lang, "Use /login or /logout in Pi, then close the terminal.").into())
        } else { None };
        let id = self.cfg_snapshot.account_id(&kind);
        let engine = deps.harness.providers.for_account(id);
        self.connecting = Some(kind.clone());
        let onboarding = self.setup_page.is_some();
        let last = self.providers.clone();
        deps.runtime.spawn(async move {
            engine.disconnect(&kind).await;
            let result = crate::dependencies::setup(&kind, installed, id, logout).await;
            engine.disconnect(&kind).await;
            let list = probe_all_providers(false, &last).await;
            handle.update(move |s, _| {
                s.connecting = None;
                s.logging_out = false;
                s.set_providers(list);
                if result.is_ok() && installed { s.reconfigure_session(); }
                if onboarding && result.is_ok() && s.setup_page.is_some() {
                    if s.providers.iter().any(|p| p.kind == kind && p.installed) {
                        s.choose_account(kind, id);
                    }
                }
                s.connection_note = match result {
                    Ok(_) if installed && !logout => {
                        s.prewarm_selected_provider();
                        s.trigger_provider_discovery(true);
                        None
                    }
                    other => Some(other.unwrap_or_else(|e| format!("{e:#}"))),
                };
            });
        });
    }

    fn check_updates(&mut self, force: bool) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.checking { return; }
        if !force && !self.cfg_snapshot.automatic_updates {
            self.update_status = "Automatic updates disabled".into();
            return;
        }
        self.checking = true;
        deps.runtime.spawn(async move {
            let result = crate::updates::check().await;
            handle.update(move |s, _| {
                s.checking = false;
                s.update_status = result.unwrap_or_else(|e| i18n::check_updates_failed(s.lang(), e));
            });
        });
    }

    fn restart_for_update(&mut self) {
        if let (Some(deps), Some(app)) = (&self.deps, &self.app_handle) {
            if deps.harness.status().running || deps.voice.is_listening() || self.test_running || self.connecting.is_some() || self.installing.is_some() {
                tracing::info!("restart_for_update skipped: busy");
                return;
            }
            tracing::info!("restart_for_update: requesting orderly quit to apply staged update");
            self.update_status = "Installing update and restarting…".into();
            crate::updates::restart();
            app.quit();
        }
    }

    /// Switch the recognition language. A model that is not on disk yet only offers its download.
    fn choose_speech_model(&mut self, model: SpeechModel) {
        if self.installing.is_some() || model == self.speech_model { return; }
        self.speech_model = model;
        self.setup_error = None;
        let path = model.installed_path();
        self.speech_installed = path.is_some();
        if let Some(path) = path {
            self.cfg_snapshot.voice.stt_model_path = path;
            self.activate_speech_model(false);
        }
    }

    fn activate_speech_model(&mut self, installed_now: bool) {
        let lang = self.lang();
        let label = self.speech_model.label();
        self.cfg_snapshot.voice.enabled = true;
        self.speech_installed = true;
        self.commit_config(true);
        if let Some(d) = &self.deps {
            d.voice.reload(self.cfg_snapshot.voice.clone());
            self.voice_ui.last_error = None;
            self.voice_ui.backend_label = i18n::loading_speech_model(lang, label);
        }
        self.toast = Some(i18n::speech_model_status(lang, label, installed_now));
    }

    /// Opens Settings, at one group or where it was. With all on one page only that group shows,
    /// until another is chosen.
    fn open_settings(&mut self, at: Option<usize>) {
        self.tab = ActiveTab::Settings;
        self.p.sure = None;
        self.p.picker = None;
        self.p.settings_find = TextEdit::new("");
        if let Some(at) = at { self.settings_page = at; }
        self.p.only = at;
        if self.deps.is_some() { self.refresh_memory(); }
        self.refresh_downloads();
    }

    fn refresh_downloads(&mut self) {
        if self.deps.is_some() {
            self.downloads = crate::install::storage::downloaded();
            self.p.cuttings = crate::install::storage::cuttings();
            self.p.step_shots = buadive_core::done::pictures();
        }
    }

    /// Deletes a download to free disk space, after letting go of its files.
    fn delete_download(&mut self, item: crate::install::storage::Downloaded) {
        use crate::install::storage::Downloaded;
        self.confirm_delete = None;
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        match item {
            // The voice engine holds the model in use open: unload it first.
            Downloaded::Speech(model) if model == self.speech_model => {
                let mut off = self.cfg_snapshot.voice.clone();
                off.enabled = false;
                deps.voice.reload(off);
            }
            // The answers go back to the voice that came with the computer.
            #[cfg(any(target_os = "macos", all(windows, target_arch = "x86_64")))]
            Downloaded::ReplyVoice => {
                if self.cfg_snapshot.voice.natural_voice == crate::notch::PIPER { self.cfg_snapshot.voice.natural_voice.clear(); }
                deps.voice.speech_guard().cancel_on_barge_in();
                self.commit_config(true);
            }
            _ => {}
        }
        let runtime = deps.runtime.clone();
        runtime.spawn(async move {
            if matches!(item, Downloaded::DiveVision | Downloaded::OneJev | Downloaded::Reflex) {
                buadive_providers::shared_onejev().shutdown().await;
                deps.harness.local_reflex.shutdown().await;
            }
            let result = delete_when_released(item).await;
            handle.update(move |s, _| s.finish_delete(item, result));
        });
    }

    fn finish_delete(&mut self, item: crate::install::storage::Downloaded, result: anyhow::Result<()>) {
        use crate::install::storage::Downloaded;
        let lang = self.lang();
        self.toast = Some(match result {
            Ok(()) => tr(lang, "Deleted from this computer").into(),
            Err(e) => i18n::could_not_delete(lang, &format!("{e:#}")),
        });
        match item {
            Downloaded::Speech(model) if model == self.speech_model => {
                // Use a copy kept elsewhere, such as the Hugging Face cache, or offer the download again.
                let copy = model.installed_path();
                self.speech_installed = copy.is_some();
                if let Some(path) = copy {
                    self.cfg_snapshot.voice.stt_model_path = path;
                }
                if let Some(deps) = &self.deps {
                    deps.voice.reload(self.cfg_snapshot.voice.clone());
                }
            }
            #[cfg(all(windows, target_arch = "x86_64"))]
            Downloaded::ReplyVoice => self.speech_pack = SpeechPack::Missing,
            Downloaded::DiveVision | Downloaded::OneJev | Downloaded::Reflex => {
                if buadive_providers::discover_local_reflex().model_path.is_none() {
                    self.cfg_snapshot.local_reflex_enabled = false;
                }
                if !buadive_providers::discover_onejev().is_installed() {
                    self.cfg_snapshot.onejev_enabled = false;
                }
                self.commit_config(true);
            }
            _ => {}
        }
        self.refresh_downloads();
    }

    fn install_natural_voice(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.natural_installing.is_some() { return; }
        self.natural_installing = Some(0);
        deps.runtime.spawn(async move {
            let result = crate::install::download_natural_voice(|percent| {
                handle.update(move |s, _| { s.natural_installing = Some(percent); });
            }).await;
            handle.update(move |s, _| {
                s.natural_installing = None;
                match result {
                    Ok(()) => {
                        s.natural_ready = true;
                        s.pick_voice("F1");
                    }
                    Err(e) => s.toast = Some(format!("The voice did not download. Try again: {e:#}")),
                }
            });
        });
    }

    /// Uses this voice from now on and lets the user hear it. "" is the one that came with Windows.
    fn pick_voice(&mut self, voice: &str) {
        self.cfg_snapshot.voice.natural_voice = voice.into();
        self.commit_config(true);
        // The small voice is spoken by `tts`, which has no sample.
        if voice != crate::notch::PIPER { buadive_voice::play_sample(voice); }
    }

    fn install_voice(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.installing.is_some() { return; }
        let model = self.speech_model;
        let dll_path = std::path::Path::new(&self.cfg_snapshot.voice.transcribe_dll_path);
        let vad_path = std::path::Path::new(&self.cfg_snapshot.voice.vad_model_path);
        let dll_supports_cohere2 = self.cfg_snapshot.voice.transcribe_dll_path.contains("voice-0.6")
            || self.voice_ui.backend_label.contains("0.6.");
        let runtime_ready = dll_path.is_file()
            && vad_path.is_file()
            && (model != SpeechModel::Cohere2Nano || dll_supports_cohere2);
        self.installing = Some(0);
        self.setup_error = None;
        deps.runtime.spawn(async move {
            let result = if runtime_ready {
                let p = crate::install::download_model(model, |percent| {
                    handle.update(move |s, _| { s.installing = Some(percent); });
                }).await;
                p.map(|model_path| (None, Some(model_path)))
            } else {
                async {
                    crate::dependencies::speech_runtime().await?;
                    let dir = crate::install::folder()?;
                    crate::install::download(&dir, model, |percent| {
                        handle.update(move |s, _| { s.installing = Some(percent); });
                    }).await?;
                    Ok::<_, anyhow::Error>((Some(dir), None))
                }.await
            };
            handle.update(move |s, _| {
                s.installing = None;
                s.refresh_downloads();
                match result {
                    Ok((Some(dir), _)) => {
                        crate::install::configure(&mut s.cfg_snapshot.voice, &dir, model);
                        s.activate_speech_model(true);
                    }
                    Ok((None, Some(model_path))) => {
                        s.cfg_snapshot.voice.stt_model_path = model_path.to_string_lossy().into_owned();
                        s.activate_speech_model(true);
                    }
                    Ok((None, None)) => {}
                    Err(e) => s.setup_error = Some(format!("{e:#}")),
                }
            });
        });
    }

    /// Careful, balanced or fast. A model that cannot think that much gets the nearest it has.
    fn choose_speed(&mut self, card: usize) {
        self.cfg_snapshot.set_speed(card);
        self.fit_effort();
        self.commit_config(true);
        self.reconfigure_session();
        self.prewarm_selected_provider();
        // Nothing would seem to happen with a model that cannot think as much as Careful asks for.
        if self.speed_card() != Some(card) { self.toast = Some(i18n::say("This model cannot think longer. It works as Balanced.").into()); }
    }

    /// The speed card that fits what is set, also for a model that cannot think as much as the card says.
    fn speed_card(&self) -> Option<usize> {
        let now = &self.cfg_snapshot;
        now.speed().or_else(|| {
            let can = settings::efforts_of(self);
            [1, 0, 2].into_iter().find(|&card| {
                let mut with = now.clone();
                with.set_speed(card);
                with.reasoning_effort = nearest_effort(&can, with.reasoning_effort);
                (with.reasoning_effort, with.realtime_mode, with.speculative_thought_nav) == (now.reasoning_effort, now.realtime_mode, now.speculative_thought_nav)
                    && (card != 2 || now.streaming_execution)
            })
        })
    }

    fn fit_effort(&mut self) {
        let can = settings::efforts_of(self);
        self.cfg_snapshot.reasoning_effort = nearest_effort(&can, self.cfg_snapshot.reasoning_effort);
    }

    /// Uses this model from now on, and its AI too if that is another one.
    fn choose_model(&mut self, kind: &ProviderKind, id: &str) {
        if *kind != self.cfg_snapshot.provider {
            let account = self.cfg_snapshot.account_id(kind);
            self.choose_account(kind.clone(), account);
            // A sign-in that is going on keeps the AI as it was.
            if *kind != self.cfg_snapshot.provider { return; }
        }
        if self.cfg_snapshot.model != id { self.reset_byok_test(); }
        self.cfg_snapshot.model = id.to_owned();
        self.model_edit = TextEdit::new(id);
        self.fit_effort();
        self.commit_config(true);
        self.prewarm_selected_provider();
    }

    fn install_reflex(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.reflex_installing.is_some() || self.ultra_fast_installing.is_some() { return; }
        self.reflex_installing = Some(0);
        self.reflex_error = None;
        let warm_reflex = deps.harness.local_reflex.clone();
        deps.runtime.spawn(async move {
            let result = crate::install::download_reflex(|percent| {
                handle.update(move |s, _| {
                    s.reflex_installing = Some(percent);
                });
            })
            .await;
            if result.is_ok() {
                let _ = warm_reflex.warm_up().await;
            }
            handle.update(move |s, _| {
                s.reflex_installing = None;
                s.refresh_downloads();
                match result {
                    Ok(_) => {
                        s.cfg_snapshot.local_reflex_enabled = true;
                        s.commit_config(true);
                        s.toast = Some(tr(s.lang(), "Dive Reflex 0.6B installed and warm").into());
                    }
                    Err(e) => {
                        s.reflex_error = Some(format!("{e:#}"));
                    }
                }
            });
        });
    }

    fn test_quick_brain(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.quick_testing { return; }
        self.commit_config(true);
        let cfg = self.cfg_snapshot.clone();
        let quick = deps.harness.providers.quick.clone();
        self.quick_testing = true;
        self.quick_result = None;
        deps.runtime.spawn(async move {
            let result = match quick.test(&cfg).await {
                Ok(ms) => (true, format!("Works. It answered in {:.1} seconds.", ms as f32 / 1000.0)),
                Err(e) => (false, format!("{e:#}")),
            };
            handle.update(move |s, _| {
                s.quick_testing = false;
                s.quick_result = Some(result);
            });
        });
    }

    fn install_ultra_fast_packs(&mut self, enable_local_models: bool) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.ultra_fast_installing.is_some() || self.reflex_installing.is_some() || self.onejev_installing.is_some() {
            return;
        }
        self.ultra_fast_installing = Some(0);
        self.ultra_fast_error = None;
        let warm_reflex = deps.harness.local_reflex.clone();
        deps.runtime.spawn(async move {
            let result = async {
                crate::dependencies::ensure_llama_server().await?;
                crate::install::download_ultra_fast_packs(|percent| {
                    handle.update(move |s, _| {
                        s.ultra_fast_installing = Some(percent);
                    });
                })
                .await
            }
            .await;
            if result.is_ok() {
                let _ = warm_reflex.warm_up().await;
            }
            handle.update(move |s, _| {
                s.ultra_fast_installing = None;
                s.refresh_downloads();
                match result {
                    Ok(_) => {
                        if enable_local_models {
                            s.cfg_snapshot.local_reflex_enabled = true;
                            s.cfg_snapshot.onejev_enabled = true;
                            s.commit_config(true);
                        }
                        s.toast = Some(tr(s.lang(), "Dive-Vision 0.8B v2.5 installed and ready").into());
                    }
                    Err(e) => {
                        s.ultra_fast_error = Some(format!("{e:#}"));
                    }
                }
            });
        });
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    fn install_speech_pack(&mut self) {
        use crate::install::piper;
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if matches!(self.speech_pack, SpeechPack::Installing(_)) { return; }
        self.speech_pack = SpeechPack::Installing(0);
        deps.runtime.spawn(async move {
            let result = async {
                piper::install(piper::directory()?, |percent| {
                    handle.update(move |s, _| s.speech_pack = SpeechPack::Installing(percent));
                }).await
            }.await;
            handle.update(move |s, _| {
                s.refresh_downloads();
                match result {
                    Ok(()) => {
                        s.speech_pack = SpeechPack::Ready;
                        s.pick_voice(crate::notch::PIPER);
                    }
                    Err(e) => s.speech_pack = SpeechPack::Failed(format!("{e:#}")),
                }
            });
        });
    }

    fn install_onejev(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.onejev_installing.is_some() || self.ultra_fast_installing.is_some() { return; }
        self.onejev_installing = Some(0);
        self.onejev_error = None;
        deps.runtime.spawn(async move {
            let result = crate::install::download_onejev(|percent| {
                handle.update(move |s, _| {
                    s.onejev_installing = Some(percent);
                });
            })
            .await;
            handle.update(move |s, _| {
                s.onejev_installing = None;
                s.refresh_downloads();
                match result {
                    Ok(_) => {
                        s.cfg_snapshot.onejev_enabled = true;
                        s.commit_config(true);
                        s.toast = Some(tr(s.lang(), "OneJev-0.8B installed and active (Vision + Text)").into());
                    }
                    Err(e) => {
                        s.onejev_error = Some(format!("{e:#}"));
                    }
                }
            });
        });
    }

    /// Adds every Gemini key found in `text` after the saved ones. The status only says how many.
    fn add_gemini_keys(&mut self, text: &str) {
        self.commit_config(false);
        let lang = self.lang();
        let mut keys: Vec<String> = self.cfg_snapshot.api().gemini_keys().into_iter().map(Into::into).collect();
        let (mut added, mut skipped) = (0, 0);
        for key in gemini_keys_in(text) {
            if keys.iter().any(|k| k == key) {
                continue;
            }
            if keys.iter().map(|k| k.len() + 1).sum::<usize>() + key.len() > GEMINI_KEYS_MAX_CHARS {
                skipped += 1;
                continue;
            }
            keys.push(key.to_string());
            added += 1;
        }
        if added > 0 {
            self.gemini_key_edit = TextEdit::new(&keys.join(","));
            self.gemini_fallback_edits = std::array::from_fn(|_| TextEdit::new(""));
            self.commit_config(true);
            self.reset_byok_test();
        }
        self.byok_test_status = Some(if skipped > 0 {
            (false, format!("{} {added}. {} {skipped}.", tr(lang, "Keys added:"), tr(lang, "No room for:")))
        } else if added > 0 {
            (true, format!("{} {added}.", tr(lang, "Keys added:")))
        } else {
            (false, tr(lang, "No new Gemini keys in the clipboard.").into())
        });
    }

    fn paste_gemini_keys(&mut self) {
        let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
        self.add_gemini_keys(&text);
    }

    fn reset_byok_test(&mut self) {
        self.byok_test_id = None;
        if let Some((_, message)) = self.byok_test_status.take()
            && self.toast.as_ref() == Some(&message)
        {
            self.toast = None;
        }
    }

    fn begin_byok_test(&mut self) -> Uuid {
        let id = Uuid::new_v4();
        self.byok_test_id = Some(id);
        self.byok_test_status = None;
        id
    }

    fn test_current_byok(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.byok_test_id.is_some() { return; }
        self.commit_config(true);
        let id = self.begin_byok_test();
        let kind = self.cfg_snapshot.provider.clone();
        let byok = self.cfg_snapshot.api().clone();
        let model = self.cfg_snapshot.model.clone();
        deps.runtime.spawn(async move {
            let res = test_byok_connection(&kind, &byok, &model).await;
            handle.update(move |s, _| s.finish_byok_test(id, res));
        });
    }

    fn finish_byok_test(&mut self, id: Uuid, result: anyhow::Result<String>) {
        // An edit can invalidate this request and let the user start another one.
        if self.byok_test_id != Some(id) { return; }
        self.byok_test_id = None;
        let (ok, message) = match result {
            Ok(msg) => (true, msg),
            Err(e) => (false, format!("{e:#}")),
        };
        self.byok_test_status = Some((ok, message.clone()));
        self.toast = Some(message);
    }

    fn start_recording_hotkey(&mut self) {
        self.recording_hotkey = !self.recording_hotkey;
        self.hotkey_error = None;
        if self.recording_hotkey {
            self.toast = Some(tr(self.lang(), "Press your new shortcut combination (Esc to cancel)").into());
        }
    }

    fn apply_typed_hotkey(&mut self) {
        let typed = self.hotkey_edit.text.trim()
            .replace('⌘', "Cmd+").replace('⌥', "Alt+")
            .replace('⇧', "Shift+").replace('⌃', "Ctrl+");
        let chord = typed.split('+').map(str::trim).filter(|part| !part.is_empty())
            .map(|part| match part.to_ascii_lowercase().as_str() {
                "command" | "cmd" => "Cmd",
                "option" | "opt" | "alt" => "Alt",
                "control" | "ctrl" => "Ctrl",
                "shift" => "Shift",
                _ => part,
            }).collect::<Vec<_>>().join("+");
        self.apply_recorded_hotkey(chord);
    }

    fn apply_recorded_hotkey(&mut self, chord: String) {
        self.recording_hotkey = false;
        self.hotkey_error = None;
        if self.deps.is_some() {
            if let Err(e) = crate::notch::rebind(&self.cfg_snapshot.hotkeys.toggle_notch, &chord) {
                let msg = e.to_string();
                self.hotkey_error = Some(msg.clone());
                self.toast = Some(msg);
                return;
            }
        }
        self.cfg_snapshot.hotkeys.toggle_notch = chord.clone();
        self.hotkey_edit = TextEdit::new(&chord);
        self.mic_recorder = rune_kit::ShortcutRecorderState::new(chord.parse().ok());
        self.commit_config(true);
        if self.toast.as_deref().is_some_and(|message| {
            message.starts_with("Save error:") || message.starts_with("保存失败：")
        }) {
            return;
        }
        self.toast = Some(i18n::shortcut_updated(self.lang(), &chord));
    }

    fn select_effort(&mut self, effort: ReasoningEffort) {
        self.cfg_snapshot.reasoning_effort = effort;
        self.commit_config(true);
        self.prewarm_selected_provider();
    }

    fn selected_outdated(&self) -> bool {
        self.providers.iter().any(|p| p.kind == self.cfg_snapshot.provider && p.outdated.is_some())
    }

    /// Does nothing while the selected CLI is known to be too old to start.
    fn prewarm_selected_provider(&self) {
        let Some(ref deps) = self.deps else { return };
        if self.selected_outdated() { return; }
        let providers = deps
            .harness
            .providers
            .for_account(self.cfg_snapshot.account_id(&self.cfg_snapshot.provider))
            .with_cli_isolation(self.cfg_snapshot.cli_isolation_enabled());
        let kind = self.cfg_snapshot.provider.clone();
        let model = self.cfg_snapshot.model.clone();
        let effort = self.cfg_snapshot.reasoning_effort;
        let prompt = buadive_agent::harness::standby_system_prompt(&self.cfg_snapshot);
        deps.runtime.spawn(async move {
            let _ = providers
                .warm_up_session(kind, &model, effort, &prompt)
                .await;
        });
    }

    fn toggle_voice(&mut self) {
        if !self.voice_ui.ready {
            self.open_settings(Some(settings::VOICE));
            return;
        }
        if let Some(ref deps) = self.deps {
            let listening = deps.voice.toggle_listening();
            if cfg!(target_os = "linux") && listening && !deps.harness.status().running {
                deps.hub.send(SteerEvent::prepare_session(""));
            }
            crate::notch::wake();
            self.voice_ui = deps.companion_voice();
        }
    }

    fn select_microphone(&mut self, device: Option<String>) {
        self.cfg_snapshot.voice.input_device = device.clone();
        if let Some(ref deps) = self.deps {
            deps.voice.set_input_device(device.clone());
            crate::notch::wake();
            self.voice_ui = deps.companion_voice();
        }
        self.commit_config(true);
        self.toast = Some(i18n::microphone_selected(self.lang(), device.as_deref()));
    }

    fn refresh_microphones(&mut self) {
        self.input_devices = list_input_devices();
        self.toast = Some(i18n::found_microphones(self.lang(), self.input_devices.len()));
    }

    fn stop_active(&mut self) {
        if let Some(ref deps) = self.deps {
            let lang = self.lang();
            let _ = buadive_cursor::emergency_release_all_inputs();
            deps.harness.lens.clear();
            deps.hub.request_cancel();
            deps.voice.speech_guard().cancel_on_barge_in();
            deps.voice.stop_listening();
            self.voice_ui = deps.companion_voice();
            crate::notch::wake();
            self.toast = Some(tr(
                lang,
                if self.cfg_snapshot.voice.wake_on_hey_dive {
                    "Stopped · Back in wake standby"
                } else {
                    "Stopped · Microphone muted"
                },
            ).into());
        }
    }

    fn remove_recent(&mut self, entries: &[CompletedRun]) {
        self.pending_clear_recent.clear();
        self.toast = None;
        if let Some(deps) = &self.deps {
            if let Err(err) = deps.harness.traces.remove_completed(entries) {
                self.toast = Some(i18n::could_not_delete(self.lang(), &err.to_string()));
                return;
            }
            self.runs = deps.harness.traces.runs();
        } else {
            self.runs.retain(|r| !entries.iter().any(|entry| entry.matches(r)));
        }
        if self.selected_run_id.as_ref().is_some_and(|id| !self.runs.iter().any(|r| r.run_id == *id)) {
            self.selected_run_id = self.runs.last().map(|r| r.run_id.clone());
            self.open_trace = None;
            self.details = false;
        }
    }

    fn clear_memory(&mut self) {
        let lang = self.lang();
        let store = buadive_core::MemoryStore::new_default();
        match store.clear_all() {
            Ok(_) => {
                if let Some(ref deps) = self.deps {
                    let result = deps.harness.traces.clear();
                    // The saved session was cleared separately from recent activity.
                    deps.new_session_signal.store(true, Ordering::SeqCst);
                    if let Err(e) = result {
                        self.toast = Some(i18n::could_not_clear_recent_activity(lang, e));
                        return;
                    }
                }
                if let Err(e) = buadive_core::mine::forget_jobs() { tracing::warn!("{e}"); }
                self.runs.clear();
                self.p.earlier.clear();
                buadive_core::chats::new_chat();
                self.selected_run_id = None;
                self.pending_clear_recent.clear();
                self.toast = Some(
                    tr(
                        lang,
                        "Cleared saved memory, scratchpad, session log, recent activity, and recent tabs",
                    )
                    .into(),
                );
            }
            Err(e) => {
                self.toast = Some(i18n::could_not_clear_memory(lang, format_args!("{e:#}")));
            }
        }
    }

    fn clear_lens(&mut self) {
        if let Some(ref deps) = self.deps {
            deps.harness.lens.clear();
        }
        self.active_lens_label = None;
        self.toast = Some(tr(self.lang(), "Cleared Dive Lens selection").into());
    }

    fn check_network_now(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else {
            return;
        };
        if self.network_checking {
            return;
        }
        self.network_checking = true;
        let cfg = self.cfg_snapshot.clone();
        let rt = deps.runtime.clone();
        rt.spawn(async move {
            let snap = deps.harness.refresh_network_status(&cfg, true).await;
            crate::notch::wake();
            handle.update(move |s, _| {
                let lang = s.lang();
                let summary = match &snap.status {
                    buadive_core::NetworkStatus::Healthy { rtt_ms } => i18n::network_online(lang, *rtt_ms),
                    buadive_core::NetworkStatus::Degraded { rtt_ms, loss_pct, .. } => {
                        i18n::network_degraded(lang, *rtt_ms, *loss_pct)
                    }
                    buadive_core::NetworkStatus::Offline { .. } => {
                        tr(lang, "Offline · no internet reachability").into()
                    }
                    buadive_core::NetworkStatus::Unknown => tr(lang, "Not checked").into(),
                };
                let toast = snap.user_prompt().unwrap_or_else(|| i18n::network_healthy_toast(lang, &summary));
                s.network_checking = false;
                s.network_summary = Some(summary);
                s.toast = Some(toast);
                s.sync_from_live();
            });
        });
    }

    /// Hides the window to the tray when that setting is on. Returns `false` when the window
    /// should close as usual, including when there is no tray icon to bring it back.
    fn hide_to_tray(&self, tray_ready: bool) -> bool {
        // Both ways to close the window come here, and a hidden window may not rebuild its view.
        self.trace_engine.cancel();
        PICTURE_SEEN.store(false, Ordering::Relaxed);
        let Some(app) = &self.app_handle else { return false };
        if !self.cfg_snapshot.close_to_tray || !tray_ready {
            return false;
        }
        app.hide();
        true
    }

    fn commit_config(&mut self, save_to_disk: bool) {
        self.cfg_snapshot.model = self.model_edit.text.trim().to_string();
        self.cfg_snapshot.normalize_model_variant();
        self.model_edit = TextEdit::new(&self.cfg_snapshot.model);
        self.cfg_snapshot.save_model();
        self.cfg_snapshot.quick_google_key = self.quick_google_edit.text.trim().to_string();
        self.cfg_snapshot.quick_jev_key = self.quick_jev_edit.text.trim().to_string();
        let api = self.cfg_snapshot.accounts.iter_mut()
            .find(|a| a.kind.is_byok() && a.kind == self.cfg_snapshot.provider && a.selected)
            .map_or(&mut self.cfg_snapshot.byok, |a| &mut a.api);
        api.openai_api_key = self.openai_key_edit.text.trim().to_string();
        api.openai_base_url = self.openai_url_edit.text.trim().to_string();
        api.anthropic_api_key = self.anthropic_key_edit.text.trim().to_string();
        api.anthropic_base_url = self.anthropic_url_edit.text.trim().to_string();
        api.gemini_api_key = std::iter::once(&self.gemini_key_edit)
            .chain(&self.gemini_fallback_edits)
            .map(|edit| edit.text.trim())
            .filter(|key| !key.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        // Several keys in one field spread over the free ones.
        let fields = std::iter::once(&mut self.gemini_key_edit).chain(&mut self.gemini_fallback_edits);
        for (i, edit) in fields.enumerate() {
            let saved = gemini_key_field(api, i);
            if edit.text != saved.text {
                *edit = saved;
            }
        }
        api.freebuff_api_key = self.freebuff_key_edit.text.trim().to_string();
        api.gemini_base_url = self.gemini_url_edit.text.trim().to_string();

        // One setting decides which voice reads the answers, and the echo guard follows it.
        let feedback = crate::notch::feedback_mode(&self.cfg_snapshot);
        self.cfg_snapshot.voice.feedback_mode = feedback;
        if let Some(ref deps) = self.deps {
            deps.voice.speech_guard().set_mode(feedback);
            let account = self.cfg_snapshot.account_id(&self.cfg_snapshot.provider);
            deps.harness
                .providers
                .for_account(account)
                .invalidate_readiness(&self.cfg_snapshot.provider);
            *deps.config.write() = self.cfg_snapshot.clone();
            crate::notch::apply_look(&self.cfg_snapshot);
            crate::notch::wake();
        }
        // Headless previews exercise real switches without a live profile.
        if save_to_disk && self.deps.is_some() {
            match self.cfg_snapshot.save() {
                Ok(_) => {}
                Err(e) => self.toast = Some(i18n::save_error(self.lang(), e)),
            }
        }
    }

    fn trigger_provider_discovery(&mut self, live: bool) {
        let Some(deps) = self.deps.clone() else { return };
        let Some(handle) = self.app_handle.clone() else { return };
        self.discovery_version += 1;
        let version = self.discovery_version;
        self.discovering_providers = true;
        if live {
            self.toast = Some(tr(self.lang(), "Looking for installed providers…").into());
        }
        let last = self.providers.clone();
        deps.runtime.spawn(async move {
            let list = probe_all_providers(live, &last).await;
            handle.update(move |s, _| {
                if version != s.discovery_version { return; }
                s.set_providers(list);
                s.connection_note = None;
                s.discovering_providers = false;
                if live {
                    s.toast = Some(tr(s.lang(), "Discovered live subscription models").into());
                }
            });
        });
    }

    /// Every full refresh ends here, so prewarming resumes once the selected CLI is confirmed
    /// supported. Returns whether it did.
    fn set_providers(&mut self, list: Vec<ProviderStatus>) -> bool {
        let held = self.selected_outdated();
        self.providers = list;
        let resumed = held && !self.selected_outdated();
        if resumed { self.prewarm_selected_provider(); }
        resumed
    }

    fn apply_recheck(&mut self, fresh: ProviderStatus) -> bool {
        let mut list = self.providers.clone();
        let Some(old) = list.iter_mut().find(|p| p.kind == fresh.kind) else { return false };
        if old.installed == fresh.installed && old.outdated == fresh.outdated { return false; }
        *old = fresh;
        self.connection_note = None;
        self.set_providers(list)
    }

    /// Picks up a CLI the user updated in their own terminal. Also covers one that went missing
    /// while outdated, since an updater can remove the old copy before adding the new one.
    fn recheck_outdated(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.connecting.is_some() || self.discovering_providers || self.live_status.running { return; }
        let version = self.discovery_version;
        for (kind, known) in self.providers.iter().filter_map(|p| Some((p.kind.clone(), p.outdated.clone()?))) {
            let handle = handle.clone();
            deps.runtime.spawn(async move {
                let fresh = buadive_providers::discover_provider(kind, false, Some(known)).await;
                handle.update(move |s, _| {
                    if version != s.discovery_version || s.connecting.is_some() { return; }
                    s.apply_recheck(fresh);
                });
            });
        }
    }

    fn run_deterministic_sandbox(&mut self) {
        let Some(deps) = self.deps.clone() else { return };
        let Some(handle) = self.app_handle.clone() else { return };
        if self.test_running {
            return;
        }
        self.test_running = true;
        let cfg = deps.config.read().clone();
        let rt = deps.runtime.clone();
        rt.spawn(async move {
            let res = run_sandbox_deterministic_tests(&deps.harness, &cfg).await;
            handle.update(move |s, _| {
                s.test_results.extend(res);
                s.test_running = false;
            });
        });
    }

    fn run_single_test(&mut self, name: &'static str, goal: String, mode: TestMode) {
        let Some(deps) = self.deps.clone() else { return };
        let Some(handle) = self.app_handle.clone() else { return };
        if self.test_running {
            return;
        }
        self.test_running = true;
        let cfg = deps.config.read().clone();
        let rt = deps.runtime.clone();
        rt.spawn(async move {
            let res = run_test_case(&deps.harness, &cfg, name, goal, mode).await;
            handle.update(move |s, _| {
                s.test_results.push(res);
                s.test_running = false;
                s.sync_from_live();
            });
        });
    }
}

// Use the bundled Inter variable face plus one system CJK fallback font (when installed)
// so Simplified Chinese glyphs render natively on macOS, Windows, and Linux with zero binary
// bloat and without changing Latin/English typography (which resolves directly from Inter).
fn load_system_cjk_font() -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    let candidates: &[&str] = &[
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/STHeiti Light.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    ];
    #[cfg(windows)]
    let candidates: &[&str] = &[
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyhbd.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ];
    #[cfg(not(any(target_os = "macos", windows)))]
    let candidates: &[&str] = &[
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansSC-Regular.otf",
        "/usr/share/fonts/truetype/noto/NotoSansSC-Regular.otf",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

fn load_system_bengali_font() -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    let candidates: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Bangla Sangam MN.ttc",
        "/System/Library/Fonts/Supplemental/Kohinoor Bangla.ttc",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    ];
    #[cfg(windows)]
    let candidates: &[&str] = &[
        r"C:\Windows\Fonts\nirmala.ttc",
        r"C:\Windows\Fonts\Nirmala.ttf",
        r"C:\Windows\Fonts\NirmalaB.ttf",
        r"C:\Windows\Fonts\nirmalab.ttf",
    ];
    #[cfg(not(any(target_os = "macos", windows)))]
    let candidates: &[&str] = &[
        "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansBengali-Medium.ttf",
        "/usr/share/fonts/truetype/lohit-bengali/Lohit-Bengali.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

fn companion_fonts() -> &'static [&'static [u8]] {
    static LOADED: std::sync::OnceLock<&'static [&'static [u8]]> = std::sync::OnceLock::new();
    LOADED.get_or_init(|| {
        let mut list: Vec<&'static [u8]> = vec![rune_theme_opencode::FONTS[0]];
        if let Some(bytes) = load_system_cjk_font() {
            list.push(Box::leak(bytes.into_boxed_slice()));
        }
        if let Some(bytes) = load_system_bengali_font() {
            list.push(Box::leak(bytes.into_boxed_slice()));
        }
        Box::leak(list.into_boxed_slice())
    })
}

const FAMILIES: (&str, &str) = ("Inter", "Inter");

fn inter_style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).tracking(size * buadive_cursor::typography::TRACKING)
}

fn style_for_text(label: &str, size: f32, weight: f32) -> TextStyle {
    // These letters are not in Inter, and the tighter spacing of Latin text does not suit them.
    if label.chars().any(|c| ('\u{0900}'..'\u{0E00}').contains(&c) || c >= '\u{2E80}') {
        TextStyle::new(size, weight)
    } else {
        inter_style(size, weight)
    }
}

fn ui_style(lang: UiLanguage, size: f32, weight: f32) -> TextStyle {
    match i18n::typography(lang) {
        crate::locales::Typography::Latin => inter_style(size, weight),
        crate::locales::Typography::Script => TextStyle::new(size, weight),
    }
}

fn companion_kit(lang: UiLanguage) -> Kit {
    let mut k = rune_theme_opencode::kit(is_dark()).clone();
    let ty = &mut k.ty;
    for style in [&mut ty.ui, &mut ty.ui_medium, &mut ty.ui_compact, &mut ty.small,
        &mut ty.small_medium, &mut ty.body, &mut ty.body_medium, &mut ty.text_small,
        &mut ty.text_small_medium, &mut ty.text_xsmall, &mut ty.text_xsmall_medium, &mut ty.mono] {
        *style = ui_style(lang, style.size, style.weight).lh(style.line_height);
    }
    k.c.page = bg_void();
    k.c.bg_base = bg_surface();
    k.c.bg_deep = bg_code();
    k.c.layer_01 = bg_surface();
    k.c.layer_02 = bg_elevated();
    k.c.layer_03 = bg_hover();
    k.c.layer_04 = bg_chosen();
    k.c.bg_button_neutral = bg_elevated();
    k.c.bg_contrast = text_primary();
    k.c.text_contrast = bg_void();
    k.c.icon_contrast = bg_void();
    k.c.border_muted = border_subtle();
    k.c.border_base = border_subtle();
    k.c.border_strong = border_strong();
    k.c.border_focus = accent();
    k.c.text_base = text_primary();
    k.c.text_muted = text_muted();
    k.c.text_faint = text_dim();
    // A switch that is off must be seen on a light card too.
    k.c.layer_04 = shade(0x5C5C5C, 0xBDBDBD);
    k.c.bg_accent = accent();
    k.c.text_accent = text_primary();
    k.c.icon_base = text_primary();
    k.c.icon_muted = text_muted();
    k.c.icon_accent = accent();
    k
}

fn welcome_marker() -> std::path::PathBuf {
    AppConfig::config_path().with_file_name("welcome-v1")
}

pub fn view(s: &CompanionState, cx: &mut Cx<CompanionState>) -> El {
    s.cancel_hidden_trace_engine();
    PICTURE_SEEN.store(s.tab == ActiveTab::Home && s.setup_page.is_none(), Ordering::Relaxed);
    i18n::set_current(s.lang());
    DARK.store(match s.cfg_snapshot.theme.as_str() { "light" => false, "windows" => cx.system_dark(), _ => true }, Ordering::Relaxed);
    s.fade_toast();
    let k = companion_kit(s.lang());
    let inner = match s.setup_page {
        Some(page) => pages::setup(s, page, &k),
        None => row().w_full().h_full().child(chat::menu(s)).child(col().grow(1.).shrink().min_w(0.).h_full().child(build_custom_titlebar(s)).child(match s.tab {
            ActiveTab::Home => chat::home(s, &k),
            ActiveTab::Activity => chat::past(s, &k),
            ActiveTab::Timeline => pages::runs_page(s, &k),
            ActiveTab::Notes => pages::saved(s, pages::notes_page(s, &k)),
            ActiveTab::Shortcuts => pages::saved(s, pages::shortcuts_page(s, &k)),
            ActiveTab::Learn => pages::saved(s, pages::learn(s)),
            ActiveTab::Settings => settings::page(s, &k),
            ActiveTab::Tests => settings::tests::build_tests_pane(s, &k),
        })),
    };
    let toast = s.toast.as_ref().map(|words| row().w_full().justify_center().px(40.)
        .child(row().key("toast-banner").role("status").label(words.clone()).px(18.).py(11.).radius(13.).fill(text_primary()).child(parts::say(words.clone(), 13.5, 540., bg_void()).wrap().shrink().min_w(0.)))
        .pin(Some(0.), None, Some(0.), Some(22.)));
    col().w_full().h_full().fill(bg_void())
        .children(s.setup_page.is_some().then(|| build_custom_titlebar(s)))
        .child(inner.grow(1.0).shrink().min_h(0.0))
        .children(toast)
        .children(chat::pickers(s, &k))
        .children(memory::dialog(s, &k))
        .children(chat::large_picture(s))
}

fn build_custom_titlebar(s: &CompanionState) -> El {
    let win_btn = |key: &'static str, ic: &'static Icon, hover_bg: Color, label: &'static str| {
        row()
            .key(key)
            .w(42.0)
            .h(34.0)
            .center()
            .fill(Color::TRANSPARENT)
            .hover(hover_bg)
            .role("button")
            .label(label)
            .child(icon(ic, 12.5).color(text_muted()))
    };

    let status_pill = if s.recording_hotkey {
        row()
            .px(8.0)
            .py(2.0)
            .radius(5.0)
            .fill(text_primary().alpha(0.14))
            .border(1.0, text_primary().alpha(0.55))
            .child(
                text("Press your new keys. Esc to cancel.")
                    .font(inter_style(10.5, 500.0).lh(13.0))
                    .color(text_primary()),
            )
    } else if s.cli_starting() {
        row()
            .px(8.0)
            .py(2.0)
            .radius(5.0)
            .fill(bg_elevated())
            .border(1.0, border_strong())
            .child(
                text(i18n::starting_provider_cli(s.lang(), s.cfg_snapshot.provider.short_name()))
                    .font(inter_style(10.5, 550.0).lh(13.0))
                    .color(text_primary()),
            )
    } else {
        el()
    };

    let kill_switch = if s.live_status.running || s.voice_ui.listening {
        row()
            .key("titlebar-kill-switch")
            .h(22.0)
            .px(10.0)
            .mr(8.0)
            .gap(5.0)
            .items_center()
            .radius(6.0)
            .fill(text_primary())
            .hover(text_muted())
            .role("button")
            .label("Stop execution and mic")
            .on_press(|s: &mut CompanionState| s.stop_active())
            .child(icon(&ICON_STOP, 10.5).color(bg_void()))
            .child(
                text("Stop")
                    .font(inter_style(11.0, 650.0).lh(13.0))
                    .color(bg_void()),
            )
    } else {
        el()
    };

    row()
        .key("custom-titlebar")
        .w_full()
        .h(34.0)
        .fill(bg_void())
        .items_center()
        .child(
            row()
                .grow(1.0)
                .h_full()
                .px(12.0)
                .gap(8.0)
                .items_center()
                .window_drag()
                .child(status_pill)
                .child(el().grow(1.0)),
        )
        .child(kill_switch)
        .child(
            win_btn("win-min", &ICON_WIN_MIN, bg_hover(), "Minimize")
                .on_press(|_: &mut CompanionState, tx: &mut Tx| tx.minimize()),
        )
        .child(
            win_btn("win-max", &ICON_WIN_MAX, bg_hover(), "Maximize")
                .on_press(|_: &mut CompanionState, tx: &mut Tx| tx.toggle_maximized()),
        )
        .child(
            win_btn("win-close", &ICON_WIN_CLOSE, Color::srgb(0xB91C1C), "Close")
                .on_press(|s: &mut CompanionState, tx: &mut Tx| {
                    // `close_window` skips the close-request hook, so check here as well.
                    if !s.hide_to_tray(crate::notch::tray_ready()) {
                        tx.close_window();
                    }
                }),
        )
}

/// Retries while whatever had the files open lets go: Windows refuses to delete an open file.
async fn delete_when_released(item: crate::install::storage::Downloaded) -> anyhow::Result<()> {
    let mut attempt = 0;
    loop {
        let result = tokio::task::spawn_blocking(move || crate::install::storage::delete(item)).await?;
        attempt += 1;
        if result.is_ok() || attempt == 20 {
            return result;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn voice_setup(s: &CompanionState) -> El {
    let mut panel = col().w_full().gap(9.).items_start();
    if let Some(p) = s.installing {
        return panel.child(parts::quiet(format!("Downloading, {p}%")))
            .child(row().w(280.).h(5.).radius(2.5).fill(bg_hover())
                .child(el().w(2.8 * p as f32).h(5.).radius(2.5).fill(accent())));
    }
    if s.voice_ui.ready && s.speech_installed {
        panel = panel.child(parts::quiet("Ready on this computer."));
        // Give existing Dive 2 users on Moonshine a direct 1-click upgrade button to Cohere Transcribe 2 Nano!
        if s.speech_model == SpeechModel::Moonshine && SpeechModel::Cohere2Nano.installed_path().is_none() {
            let dll_ok = s.cfg_snapshot.voice.transcribe_dll_path.contains("voice-0.6")
                || s.voice_ui.backend_label.contains("0.6.");
            let runtime_ready = std::path::Path::new(&s.cfg_snapshot.voice.transcribe_dll_path).is_file()
                && std::path::Path::new(&s.cfg_snapshot.voice.vad_model_path).is_file()
                && dll_ok;
            let mb = crate::install::download_mb(SpeechModel::Cohere2Nano, runtime_ready);
            panel = panel
                .child(
                    parts::button(parts::Kind::Plain, None, &format!("Get the better one, {mb} MB"), "upgrade-cohere2", |s| {
                        s.choose_speech_model(SpeechModel::Cohere2Nano);
                        s.install_voice();
                    }),
                )
                .child(parts::quiet("Twice as fast, fewer mistakes, 14 languages."));
        }
        return panel;
    }
    if s.voice_ui.last_error.is_none() && (s.voice_ui.backend_label.starts_with("Initializing")
        || s.voice_ui.backend_label.starts_with("Loading")) {
        return panel.child(parts::quiet("One moment…"));
    }
    if let Some(error) = &s.setup_error {
        panel = panel.child(text(error.clone()).w(440.).wrap().color(text_muted()));
    }
    let runtime_ready = std::path::Path::new(&s.cfg_snapshot.voice.transcribe_dll_path).is_file()
        && std::path::Path::new(&s.cfg_snapshot.voice.vad_model_path).is_file();
    let label = if s.setup_error.is_some() {
        "Try again".to_owned()
    } else {
        format!("Download, {} MB", crate::install::download_mb(s.speech_model, runtime_ready))
    };
    panel.child(parts::button(parts::Kind::Main, None, &label, "install-voice", |s| s.install_voice()))
        .child(parts::quiet("Once only. After that it hears you without internet."))
}

fn self_mic_matches(configured: &Option<String>, candidate: Option<&str>) -> bool {
    match (configured.as_deref().map(str::trim).filter(|s| !s.is_empty()), candidate) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn section_card(title: &str, content: El) -> El {
    col().w_full().gap(13.).px(20.).py(18.).radius(15.)
        .fill(bg_surface()).border(1., border_subtle())
        .child(text(title.to_owned()).font(style_for_text(title, 16., 600.).lh(22.)).color(text_primary()))
        .child(content)
}

fn field_label(label: &str) -> El {
    text(label.to_owned()).font(style_for_text(label, 13., 450.).lh(18.)).color(text_muted()).wrap()
}

fn pill_badge(label: &str, color: Color) -> El {
    row().px(8.).py(4.).radius(6.).fill(color.alpha(0.1))
        .child(text(label.to_owned()).font(style_for_text(label, 12., 520.).lh(15.)).color(color))
}

fn code_block(content: &str, color: Color) -> El {
    el().w_full().px(14.).py(11.).radius(8.).fill(bg_code())
        .child(text(content.to_owned()).font(style_for_text(content, 13., 420.).lh(19.)).color(color).wrap())
}

fn run_color(success: Option<bool>) -> Color {
    match success {
        Some(true) => good(),
        Some(false) => bad(),
        None => accent(),
    }
}

const LOOK_SAMPLE: &str = "# Your answers look like this\n- **Short** points, one per line\n- The **important words** stand out\n- It goes away by itself, or press Esc";

fn toggle_row(title: &str, note: &str, on: bool, key: &'static str, act: impl Fn(&mut CompanionState) + 'static, k: &Kit) -> El {
    parts::switch(title, note, on, key, act, k)
}

/// Quantization suppresses background noise and unnecessary visual updates.
#[cfg(target_os = "linux")]
fn level(voice: &VoiceUiState) -> f32 {
    let peak = voice.waveform.iter().rev().take(4).copied().fold(0., f32::max);
    ((peak - 0.12).max(0.) * 12.).round().min(10.) / 10.
}

const TRAY: &str = if cfg!(target_os = "macos") { "menu bar" } else { "tray" };

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

/// Display name for a model id, as shown in the model picker (e.g. `GPT-6-Luna`).
fn sidebar_model_name(s: &CompanionState, model_id: &str) -> String {
    if model_id == s.cfg_snapshot.model && !s.cfg_snapshot.provider.is_byok() {
        let listed = s.providers.iter()
            .filter(|p| p.kind == s.cfg_snapshot.provider)
            .flat_map(|p| p.models.iter())
            .find(|m| m.id == model_id)
            .map(|m| m.name.clone())
            .or_else(|| fallback_models(&s.cfg_snapshot.provider).into_iter()
                .find(|m| m.id == model_id).map(|m| m.name));
        if let Some(name) = listed { return name; }
    }
    let listed = s.providers.iter()
        .flat_map(|p| p.models.iter())
        .find(|m| m.id == model_id)
        .map(|m| m.name.clone())
        .or_else(|| ProviderKind::all().iter()
            .flat_map(fallback_models)
            .find(|m| m.id == model_id)
            .map(|m| m.name));
    listed.unwrap_or_else(|| {
        if model_id == s.cfg_snapshot.model {
            s.cfg_snapshot.model_display_name()
        } else {
            model_id.to_string()
        }
    })
}


/// Captures a live key chord when interactive shortcut recording is active.
fn handle_key_capture(s: &mut CompanionState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if !s.recording_hotkey {
        if ev.key == Key::Escape && s.p.large.take().is_some() { return true; }
        if ev.key == Key::Escape && s.mem.bring > 0 { s.mem.bring = 0; return true; }
        if ev.key == Key::Escape && chat::picker_shows(s) { s.p.picker = None; return true; }
        if s.setup_page.is_some() || ev.mods.alt || ev.mods.shift { return false; }
        return match ev.key {
            Key::Command('n') => { s.new_task(); true }
            Key::Command('k') => { s.search_tasks(); true }
            _ => false,
        };
    }
    #[cfg(target_os = "linux")]
    if s.tab == ActiveTab::Settings && settings::shows(s, settings::AI) && s.jev_key.edit.focused {
        // A shortcut recording left open in Controls must not capture key entry or paste.
        s.recording_hotkey = false;
        return false;
    }
    let lang = s.lang();
    if ev.key == Key::Escape {
        s.recording_hotkey = false;
        s.hotkey_error = None;
        s.toast = Some(tr(lang, "Shortcut recording cancelled").into());
        return true;
    }
    if matches!(ev.key, Key::Modifier { .. }) {
        return true;
    }

    let key_part = match &ev.key {
        Key::Text(t) if t == " " => Some("Space".to_string()),
        Key::Text(t) if t.len() == 1 && t.as_bytes()[0].is_ascii_alphanumeric() => {
            Some(t.to_ascii_uppercase())
        }
        Key::Command(' ') => Some("Space".to_string()),
        Key::Command(c) if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase().to_string()),
        Key::Function(n) if (1..=24).contains(n) && *n != 12 => Some(format!("F{}", n)),
        _ => None,
    };

    let Some(key_name) = key_part else {
        s.hotkey_error = Some(tr(lang, if cfg!(target_os = "macos") {
            s.recording_hotkey = false;
            "Couldn’t capture this key. Type the shortcut below, for example Cmd+Shift+K."
        } else {
            "Use Ctrl, Alt, or Shift + Space, letter, digit, or F1–F11"
        }).into());
        return true;
    };

    let mut parts = Vec::new();
    #[cfg(target_os = "macos")]
    if ev.mods.cmd {
        parts.push("Cmd".to_string());
    }
    if ev.mods.ctrl || (ev.mods.cmd && cfg!(not(target_os = "macos"))) {
        parts.push("Ctrl".to_string());
    }
    if ev.mods.alt {
        parts.push("Alt".to_string());
    }
    if ev.mods.shift {
        parts.push("Shift".to_string());
    }
    if parts.is_empty() {
        s.hotkey_error = Some(tr(lang, if cfg!(target_os = "macos") {
            "Hold Cmd, Ctrl, Option or Shift with the key"
        } else {
            "Hold Ctrl, Alt or Shift with the key"
        }).into());
        return true;
    }
    parts.push(key_name);
    let chord = parts.join("+");
    s.apply_recorded_hotkey(chord);
    true
}

/// Handles closes that come from the system, such as Alt+F4, Cmd+W or the taskbar's Close window.
fn handle_close_request(s: &mut CompanionState, _tx: &mut Tx) -> CloseResponse {
    if s.hide_to_tray(crate::notch::tray_ready()) {
        CloseResponse::Defer
    } else {
        CloseResponse::Close
    }
}

/// Applies the executable's embedded BUA PNG icon (`buadive.ico` resource #1) to our Win32 window
/// so the Windows taskbar and Alt-Tab switcher show the crisp logo instead of a generic exe icon.
#[cfg(windows)]
fn apply_window_icon_from_exe() {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR,
        WM_SETICON,
    };
    unsafe {
        let hwnd = FindWindowW(PCWSTR::null(), w!("Doable")).unwrap_or_default();
        if hwnd.0.is_null() {
            return;
        }
        let Ok(hmod) = GetModuleHandleW(None) else { return };
        let res_id = PCWSTR(1usize as *const u16);
        if let Ok(sm) = LoadImageW(hmod, res_id, IMAGE_ICON, 16, 16, LR_DEFAULTCOLOR) {
            if !sm.is_invalid() {
                let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(sm.0 as isize));
            }
        }
        if let Ok(lg) = LoadImageW(hmod, res_id, IMAGE_ICON, 64, 64, LR_DEFAULTCOLOR) {
            if !lg.is_invalid() {
                let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(lg.0 as isize));
            }
        }
    }
}

/// Launches the pure-Rust GPU-rendered Rune Companion App window.
pub fn run_rune_companion(deps: Arc<AppDeps>) {
    // Rune's default fast exit ends the process via TerminateProcess/_exit without returning
    // from `App::run()`, which would skip `updates::finish()`, hotkey cleanup, and instance release.
    rune::orderly_exit();
    let spec = AppSpec::<CompanionState> {
        fonts: companion_fonts(),
        families: FAMILIES,
        ..AppSpec::new(
            parts::NAME,
            (1140.0, 720.0),
            CompanionState::preview_demo,
            view,
        )
    };

    let titlebar = Titlebar::new(34.0).controls(false);

    let app = App::new(spec)
        .color_scheme(ColorScheme::Dark)
        .titlebar(titlebar)
        .on_key_capture(handle_key_capture)
        .on_close_request(handle_close_request);
    // Keep the workspace opaque. Only the sidebar reveals the system surface.
    #[cfg(windows)]
    let app = app.transparent(true).window_backdrop(rune::WindowBackdrop::Acrylic);
    #[cfg(target_os = "linux")]
    let app = app.transparent(true).window_backdrop(rune::WindowBackdrop::Blur);
    #[cfg(target_os = "macos")]
    let app = app.transparent(true);
    let handle = app.handle();
    {
        // Refresh the companion as startup guards enter and leave, even while idle.
        let startup_handle = handle.clone();
        deps.harness.providers.set_startup_notify(move || {
            crate::notch::wake();
            startup_handle.update(|_, _| {});
        });
    }
    let ready_handle = handle.clone();
    let init_handle = handle.clone();
    let init_deps = Arc::clone(&deps);
    let ready_deps = Arc::clone(&deps);

    app.init(move || CompanionState::from_deps(Arc::clone(&init_deps), Some(init_handle.clone())))
        .on_ready(move |_| {
            ready_handle.update(|s, _| s.show_theme());
            #[cfg(windows)]
            apply_window_icon_from_exe();
            if ready_deps.start_in_background && crate::notch::tray_ready() {
                ready_handle.hide();
            }
            #[cfg(unix)]
            crate::notch::attach(ready_handle.clone());
            if !welcome_marker().is_file() {
                let intro = ready_handle.clone();
                ready_deps.runtime.spawn(async move {
                    let start = std::time::Instant::now();
                    loop {
                        let seconds = start.elapsed().as_secs_f32();
                        intro.update(move |s, _| s.intro_seconds = seconds);
                        if seconds >= 1.45 { break; }
                        tokio::time::sleep(Duration::from_millis(16)).await;
                    }
                });
            }
            let updates = ready_handle.clone();
            ready_deps.runtime.spawn(async move {
                loop {
                    updates.update(|s, _| s.check_updates(false));
                    tokio::time::sleep(Duration::from_secs(6 * 60 * 60)).await;
                }
            });
            // Reconcile external CLI sign-ins as well as browser callbacks after the login terminal exits.
            let auth_handle = ready_handle.clone();
            let auth_deps = Arc::clone(&ready_deps);
            ready_deps.runtime.spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    let (tx, outdated) = tokio::sync::oneshot::channel();
                    auth_handle.update(move |s, _| {
                        s.recheck_outdated();
                        let _ = tx.send(s.selected_outdated());
                    });
                    // Only the recheck above may probe a CLI that is known to be outdated.
                    if outdated.await.unwrap_or(true) { continue; }
                    let kind = ProviderKind::Antigravity;
                    let cfg = auth_deps.config.read().clone();
                    if cfg.provider != kind || auth_deps.harness.status().running { continue; }
                    let id = cfg.account_id(&kind);
                    let fresh = buadive_providers::discovery::discover_provider(kind.clone(), false, None).await;
                    if fresh.signed_in.is_none() { continue; }
                    auth_handle.update(move |s, _| {
                        if s.connecting.is_some() || s.live_status.running || s.cfg_snapshot.provider != kind
                            || s.cfg_snapshot.account_id(&kind) != id || s.selected_outdated() { return; }
                        let Some(old) = s.providers.iter_mut().find(|p| p.kind == kind) else { return };
                        if old.signed_in == fresh.signed_in && old.account_email == fresh.account_email {return;}
                        *old = fresh;
                        s.connection_note = None;
                        s.reconfigure_session();
                        if let Some(deps) = &s.deps {
                            let engine = deps.harness.providers.for_account(id);
                            deps.runtime.spawn(async move { engine.disconnect(&kind).await; });
                        }
                        s.trigger_provider_discovery(true);
                    });
                }
            });
            // 1. Initial fast CLI probe + automatic background live model discovery
            let probe_handle = ready_handle.clone();
            let probe_deps = Arc::clone(&ready_deps);
            probe_deps.runtime.spawn(async move {
                let quick = probe_all_providers(false, &[]).await;
                let last = quick.clone();
                probe_handle.update(move |s, _| {
                    if s.discovery_version != 0 { return; }
                    s.set_providers(quick);
                    s.discovering_providers = false;
                });
                let live = probe_all_providers(true, &last).await;
                probe_handle.update(move |s, _| {
                    if s.discovery_version != 0 { return; }
                    s.set_providers(live);
                });
            });

            // 2. Reactive TraceStore event stream -> pushes UI updates immediately (0% idle spin!)
            let trace_handle = ready_handle.clone();
            let trace_deps = Arc::clone(&ready_deps);
            let trace_rt = trace_deps.runtime.clone();
            trace_rt.spawn(async move {
                let mut rx = trace_deps.harness.traces.subscribe();
                while !matches!(rx.recv().await, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                    while rx.try_recv().is_ok() {}
                    trace_handle.update(|s, _| s.sync_from_live());
                }
            });

            // 3. Lightweight heartbeat ONLY while voice/agent is active or Notch requested Companion focus
            let pulse_handle = ready_handle.clone();
            let pulse_deps = Arc::clone(&ready_deps);
            let pulse_rt = pulse_deps.runtime.clone();
            pulse_rt.spawn(pet::live(Arc::clone(&ready_deps)));
            pulse_rt.spawn(async move {
                let mut was_active = false;
                let mut was_running = false;
                let mut beat = 0u32;
                let mut voice_state = None;
                let mut notes_seen = None;
                let mut memory_seen = None;
                #[cfg(target_os = "linux")]
                let mut last_meter = (0u8, String::new(), false, false);
                let notch_visibility = || {
                    let cfg = pulse_deps.config.read();
                    (cfg.hide_notch, cfg.speech_only_notch)
                };
                let mut notch_hidden = notch_visibility();
                let mut asks_first = pulse_deps.config.read().confirm_dialog_enabled;
                loop {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    beat = beat.wrapping_add(1);
                    if pulse_deps.quit_signal.load(Ordering::SeqCst) {
                        pulse_handle.quit();
                        break;
                    }
                    let running = pulse_deps.harness.status().running;
                    let listening = pulse_deps.voice.is_listening();
                    // "Live picture": about once a second, kept only in memory and gone with the task.
                    if running && beat % 8 == 0 && PICTURE_SEEN.load(Ordering::Relaxed) && !PICTURE_BUSY.swap(true, Ordering::SeqCst) {
                        let (to, cfg) = (pulse_handle.clone(), pulse_deps.config.read().clone());
                        tokio::task::spawn_blocking(move || {
                            let picture = chat::picture_of_work(&cfg);
                            PICTURE_BUSY.store(false, Ordering::SeqCst);
                            if let Some(picture) = picture { to.update(move |s, _| s.p.picture = picture.filter(|_| s.live_status.running)); }
                        });
                    }
                    let open_req = pulse_deps
                        .open_companion_signal
                        .swap(false, Ordering::SeqCst)
                        | pulse_deps.instance.open_requested();

                    if open_req { pulse_handle.open(); }
                    if OPEN_NOTES.swap(false, Ordering::SeqCst) { pulse_handle.update(|s, _| s.tab = ActiveTab::Notes); }
                    if let Some(rule) = buadive_core::mine::take_edit() { pulse_handle.update(move |s, _| s.open_memory(&rule)); }
                    let memory = buadive_core::mine::version();
                    if memory_seen.replace(memory) != Some(memory) {
                        pulse_handle.update(|s, _| { s.refresh_memory(); s.p.shortcuts = buadive_core::shortcuts::list(); });
                    }
                    let notes = buadive_core::kept::version();
                    if notes_seen.replace(notes) != Some(notes) {
                        pulse_handle.update(|s, _| s.p.notes = buadive_core::kept::list());
                    }
                    if (running || listening) && !was_active { crate::notch::wake(); }
                    let pulse_voice = pulse_deps.companion_voice();
                    // The status text and load count too: a reload can end in the same state it started in,
                    // and leaving either out left the UI on "Checking speech files…" (#97).
                    let next = (pulse_voice.ready, pulse_voice.listening, pulse_voice.monitoring, pulse_voice.last_error.clone(),
                        pulse_voice.backend_label.clone(), pulse_voice.revision);
                    let voice_changed = voice_state.as_ref() != Some(&next);
                    if voice_changed { crate::notch::wake(); }
                    voice_state = Some(next);
                    // Voice can change this setting. Without this, the next save here would undo it.
                    let hidden = notch_visibility();
                    if std::mem::replace(&mut notch_hidden, hidden) != hidden {
                        pulse_handle.update(move |s, _| {
                            s.cfg_snapshot.hide_notch = hidden.0;
                            s.cfg_snapshot.speech_only_notch = hidden.1;
                        });
                    }
                    // So can a question on the screen, with "Full control".
                    let asks = pulse_deps.config.read().confirm_dialog_enabled;
                    if std::mem::replace(&mut asks_first, asks) != asks {
                        pulse_handle.update(move |s, _| s.cfg_snapshot.confirm_dialog_enabled = asks);
                    }
                    #[cfg(target_os = "linux")]
                    let needs_pulse = {
                        // Don't rebuild the companion for silent microphone frames.
                        let meter = ((level(&pulse_voice) * 10.) as u8,
                            pulse_voice.partial_transcript.clone(), listening, running);
                        let changed = meter != last_meter;
                        last_meter = meter;
                        running || was_running || (changed && (listening || was_active))
                    };
                    #[cfg(not(target_os = "linux"))]
                    let needs_pulse = running || listening || was_active;
                    if needs_pulse || open_req || voice_changed {
                        let pulse_deps_status = pulse_deps.harness.status();
                        pulse_handle.update(move |s, _| {
                            s.live_status = pulse_deps_status;
                            // A queued frame must not relight the mic after Stop.
                            if let Some(deps) = &s.deps {
                                s.voice_ui = capture_state(pulse_voice, deps.voice.is_listening());
                            }
                            s.p.watching |= running;
                            if !running { s.p.picture = None; }
                            if !running && was_running { s.sync_from_live(); }
                        });
                    }
                    was_active = running || listening;
                    was_running = running;
                }
            });
        })
        .run();
}

impl CompanionState {
    /// Fills a page with made-up tasks, for the pictures of the window.
    fn show_example(&mut self, screen: &str) {
        use buadive_core::activity::Task;
        use buadive_core::shortcuts::{Item, Plan, Shortcut, Step, WORKDAYS};
        let step = |tool: &str, args: serde_json::Value, item: Option<&str>, ai: bool| Step {
            tool: tool.into(), args, item: item.map(|name| Item { name: name.into(), role: "button".into(), nth: 0, of: 1 }), app: "app.exe".into(), ai,
        };
        let morning = vec![step("open_url", serde_json::json!({"url": "https://mail.example.com"}), None, false),
            step("open_url", serde_json::json!({"url": "https://calendar.example.com"}), None, false), step("click", serde_json::json!({}), Some("Today"), false)];
        let report = vec![step("open_app", serde_json::json!({"app": "Excel"}), None, false), step("done", serde_json::json!({}), None, true), step("click", serde_json::json!({}), Some("Send"), false)];
        let task = |n: i64, hours: i64, goal: &str, ok: bool, ms: u64, answer: &str, steps: &[Step]| Task {
            id: format!("example-{n}"), at: chrono::Utc::now() - chrono::Duration::hours(hours), goal: goal.into(), ok: Some(ok), ms, answer: answer.into(), steps: steps.to_vec(),
            rules: if n == 1 { vec!["When I open my morning pages, use the tabs that are open".into()] } else { Vec::new() }, next: Vec::new(), how: Vec::new(), chat: String::new(),
            done: steps.iter().enumerate().map(|(i, step)| { let mut one = chat::done_of(step); (one.id, one.ms) = (format!("shot-{}", i % 3), 1200 + 900 * i as u64); one }).collect(),
        };
        for (i, of) in [parts::Scene::Web, parts::Scene::Plan, parts::Scene::Doc].into_iter().enumerate() { self.p.shots.insert(format!("shot-{i}"), parts::scene_pixels(of).clone()); }
        self.p.tasks = vec![
            task(1, 0, "Open my morning pages", true, 6200, "Your mail and your calendar are open.", &morning),
            task(2, 1, "Find the best price for wireless headphones and compare three shops", true, 48_000, "Model B is the best buy: $199, with the longest battery.", &report),
            task(3, 26, "Send the weekly report to Sam", false, 9100, "You said no before it was sent.", &report),
            task(4, 75, "Tell me what is in my Downloads folder", true, 11_000, "55 files. Most are pictures.", &morning[..1]),
        ];
        self.p.shortcuts = vec![
            Shortcut { name: "Morning pages".into(), also: Vec::new(), goal: "Open my morning pages".into(), steps: morning.clone(), plan: None, last_day: String::new(), took_ms: 6200 },
            Shortcut { name: "Weekly report".into(), also: Vec::new(), goal: "Send the weekly report to Sam".into(), steps: report.clone(), plan: Some(Plan { hour: 16, minute: 0, days: 1 << 4 }), last_day: String::new(), took_ms: 21_000 },
            Shortcut { name: "Start work".into(), also: Vec::new(), goal: "Open my work apps".into(), steps: morning, plan: Some(Plan { hour: 9, minute: 0, days: WORKDAYS }), last_day: String::new(), took_ms: 4100 },
        ];
        self.voice_ui.listening = false;
        let screen = screen.strip_suffix("-light").map_or(screen, |name| { self.cfg_snapshot.theme = "light".into(); name });
        match screen {
            "activity" => { self.tab = ActiveTab::Activity; self.p.task_open = Some("example-2".into()); }
            "search" => self.tab = ActiveTab::Activity,
            "slim" => self.cfg_snapshot.slim_menu = true,
            "model-picker" => self.p.picker = Some("ask-model"),
            "speed-picker" => self.p.picker = Some("ask-speed"),
            "notes" => {
                self.tab = ActiveTab::Notes;
                let note = |n: u8, hours: i64, text: &str, from: &str| buadive_core::kept::Note {
                    id: format!("note-{n}"), at: chrono::Utc::now() - chrono::Duration::hours(hours), text: text.into(), from: from.into(), color: n, done: vec![],
                    remind: (n == 1).then(|| chrono::Utc::now() + chrono::Duration::hours(30)), over: false,
                };
                self.p.notes = vec![note(1, 0, "Call Sam about the fridge", ""), note(2, 1, "Get the permit\n- Fill in the form\n- Take it to the town office\n- Pay the fee", "How to get a permit"),
                    note(4, 3, "The fruit market closes at 21:00.", "Fruit market"), note(0, 26, "Mango: $4.20\nOrange: $3.50\nPineapple: $3.80", "What people pay for fresh juice"), note(3, 50, "Blue is nicer than green for the cups", "")];
            }
            "shortcuts" => { self.tab = ActiveTab::Shortcuts; self.p.shortcut_open = Some("Weekly report".into()); }
            "new-shortcut" => { self.begin_shortcut(Some("example-1".into())); self.p.when = 3; }
            "learn" => self.tab = ActiveTab::Learn,
            "memory" => memory::example(self),
            "memory-rule" => { memory::example(self); let rule = self.mem.mine.rules[0].clone(); self.edit_rule(Some(&rule)); self.mem.places = true; }
            "memory-bring" => { memory::example(self); self.mem.bring = 1; }
            "memory-keep" => {
                memory::example(self);
                self.mem.found = buadive_core::mine::suggested("RULE: When I write an email, keep it short\nABOUT: My name is Sam\nABOUT: I like cooking videos").into_iter().map(|one| (one, true)).collect();
                self.mem.bring = 2;
            }
            "listening" => { self.voice_ui.listening = true; self.voice_ui.rms_level = 0.05; self.voice_ui.partial_transcript = "find the best price for".into(); }
            "step-large" => { self.tab = ActiveTab::Activity; self.p.task_open = Some("example-1".into()); self.p.large = Some("shot-1".into()); }
            "running" | "running-first" | "finished" => {
                if screen == "running" { self.p.picture = Some(parts::scene_pixels(parts::Scene::Plan).clone()); }
                self.p.watching = true;
                self.p.now = self.p.tasks.first().cloned();
                self.live_status.running = screen != "finished";
                self.live_status.goal = "Open my morning pages".into();
                self.live_status.tool_text = "Opening the calendar".into();
            }
            "chat" | "chat-large" => {
                self.cfg_snapshot.large_step_pictures = screen == "chat-large";
                self.tab = ActiveTab::Home;
                self.p.watching = true;
                let mut asked = self.p.tasks[2].clone();
                (asked.goal, asked.ok, asked.ms, asked.steps, asked.done) = ("Which one has the longest battery?".into(), Some(true), 3900, Vec::new(), Vec::new());
                asked.answer = "Model B has the longest battery, with 40 hours. Model A comes next with 30 hours, and it is also lighter. Model C has only 22 hours, but it charges fully in one hour. If you often travel, Model B is the better choice of the three.".into();
                self.p.earlier = vec![self.p.tasks[1].clone(), asked];
                let mut stopped = self.p.tasks[3].clone();
                (stopped.goal, stopped.ok, stopped.ms, stopped.steps, stopped.done, stopped.answer) = ("Put it in the".into(), Some(false), 1400, Vec::new(), Vec::new(), "Cancelled by user.".into());
                self.p.earlier.push(stopped);
                self.p.now = Some(self.p.tasks[0].clone());
            }
            "answer" | "answer-links" => {
                self.tab = ActiveTab::Home;
                self.p.watching = true;
                let mut task = self.p.tasks[0].clone();
                (task.ms, task.rules) = (31_000, Vec::new());
                if screen == "answer" {
                    task.goal = "Can you help me? I need a new lamp for my desk. Find three good desk lamps on the web, show me the pictures, and tell me which one is the best for reading at night".into();
                    task.answer = "**Lamp A is the best for reading**\nIt is the brightest of the three, and its light can be made warm.\n~~~cards\nLamp A | $31, warm light | https://shop.example/a\nLamp B | $25, small | https://store.example/b\nLamp C | $18, no warm light | https://market.example/c\n~~~\n~~~bars\nLamp A: 800 lumen\nLamp B: 520 lumen\nLamp C: 450 lumen\n~~~".into();
                    task.next = vec!["Save them as a table".into(), "Show cheaper ones".into()];
                    for (card, of) in [("Lamp A|https://shop.example/a", parts::Scene::Web), ("Lamp B|https://store.example/b", parts::Scene::Paint)] { self.p.cards.insert(card.into(), Some((parts::scene_pixels(of).clone(), if card.contains('B') { "photos.example".into() } else { "shop.example".into() }))); }
                } else {
                    task.goal = "Find me a link to download the game".into();
                    task.answer = "The maker's own site has it for free.\n- It needs 1.2 GB\n- It works on Windows 11\n~~~links\nExample Game | Free, 1.2 GB | https://game.example/download\n~~~\n| | Free | Full |\n|---|---|---|\n| Price | $0 | $12 |\n| Levels | 10 | 80 |\nWhich one do you want?".into();
                    task.ok = Some(false);
                }
                self.p.now = Some(task);
            }
            "welcome" => self.setup_page = Some(0),
            "setup-ai" => self.setup_page = Some(1),
            "setup-voice" => { self.setup_page = Some(2); self.voice_ui.listening = true; self.voice_ui.rms_level = 0.05; }
            "setup-download" => { self.setup_page = Some(2); self.speech_installed = false; self.voice_ui.ready = false; self.voice_ui.backend_label.clear(); }
            "setup-careful" => self.setup_page = Some(3),
            "setup-ready" => self.setup_page = Some(4),
            "find-setting" => { self.tab = ActiveTab::Settings; self.p.settings_find = TextEdit::new("mouse"); }
            "add-account" => { self.tab = ActiveTab::Settings; self.settings_page = settings::AI; self.p.more = true; self.adding_account = Some(ProviderKind::Codex); }
            "timeline" => self.tab = ActiveTab::Timeline,
            "tests" => self.tab = ActiveTab::Tests,
            "trace-engine" => {
                self.tab = ActiveTab::Settings;
                self.settings_page = settings::AI;
                self.cfg_snapshot.provider = ProviderKind::OpenAiByok;
                providers::trace_engine::preview_waiting(self);
            }
            name => {
                if let Some(layout) = name.strip_prefix("settings-").and_then(|n| ["side", "tabs", "one"].iter().position(|l| *l == n)) {
                    self.cfg_snapshot.settings_layout = layout as u8;
                    self.tab = ActiveTab::Settings;
                    return;
                }
                let at = match name {
                    "ai" => settings::AI,
                    "voice" => settings::VOICE,
                    "control" => settings::CONTROL,
                    "bar" => settings::BAR,
                    "look" => settings::LOOK,
                    "privacy" | "permissions" => settings::PRIVACY,
                    "storage" => settings::STORAGE,
                    "start" | "about" => settings::ABOUT,
                    _ => return,
                };
                self.tab = ActiveTab::Settings;
                self.settings_page = at;
            }
        }
    }
}

fn preview_runtime(state: CompanionState, size: (f32, f32), scale: f32) -> rune::Runtime<CompanionState> {
    let mut rt = rune::Runtime::new(state, view, size, rune::Env::new(true, scale));
    for font in companion_fonts() {
        rt.add_font(font.to_vec());
    }
    rt.set_font_families(FAMILIES.0, FAMILIES.1);
    rt
}

/// Renders the Rune UI headlessly to a PNG file (zero display required!) so we can visually inspect it.
pub fn render_headless_snap(out_path: &str, screen: &str, lang: Option<UiLanguage>) -> anyhow::Result<()> {
    use rune::render::cpu_boot::{CpuPainter, Scene, Target};

    let mut state = CompanionState::preview_demo();
    if let Some(lang) = lang {
        state.cfg_snapshot.ui_language = lang;
    }
    state.show_example(screen);
    let w_pt = 1180.0f32;
    // Long pages are shown whole.
    let h_pt = if matches!(screen.trim_end_matches("-light"), "control" | "settings-tabs" | "learn" | "answer" | "chat" | "chat-large") { 1500.0f32 } else if matches!(screen.trim_end_matches("-light"), "ai" | "look" | "add-account" | "settings-one" | "voice" | "trace-engine") { 2300.0f32 } else { 740.0 };
    let scale = 1.5f32;
    let (w_pt, h_pt, scale) = match std::env::var("BUADIVE_SNAP_SIZE") {
        Ok(value) => {
            let (w, h) = value.split_once('x').ok_or_else(|| anyhow::anyhow!("Expected WIDTHxHEIGHT"))?;
            (w.parse::<u16>()?.clamp(240, 3840) as f32, h.parse::<u16>()?.clamp(200, 2160) as f32, 1.0f32)
        }
        Err(_) => (w_pt, h_pt, scale),
    };
    let mut rt = preview_runtime(state, (w_pt, h_pt), scale);
    // The example in Look moves, also on a computer that has movement turned off.
    rt.set_system_reduced_motion(false);
    rt.set_live_visible(true);
    rt.frame(0.0);
    rt.frame(0.1);
    // The moving example in Look shows its click and its answer a little later.
    if screen.starts_with("look") { for _ in 0..34 { rt.frame(0.1); } }
    let px_w = (w_pt * scale).round() as u32;
    let px_h = (h_pt * scale).round() as u32;
    let stride = px_w as usize * 4;
    let mut bgra = vec![0u8; stride * px_h as usize];
    let mut painter = CpuPainter::new(2);
    {
        let core = rt.core_mut();
        painter.fill_masks(&mut core.text.atlas);
        let scene = Scene::new(
            &core.instances,
            &core.text.atlas,
            &core.images,
            (px_w, px_h),
            core.clear_color(),
        )
        .srgb_blend(core.srgb_blend())
        .fade_stops(core.fade_stops())
        .font_smoothing(core.font_smoothing())
        .spatial_nodes(core.spatial_nodes());
        painter
            .paint(&scene, &mut Target::with_stride(&mut bgra, px_w, px_h, stride))
            .map_err(|e| anyhow::anyhow!("Rune CpuPainter failed: {:?}", e))?;
    }

    // Convert BGRA (premultiplied) -> straight RGBA for FramePixels::to_png()
    let mut rgba = vec![0u8; bgra.len()];
    for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        let a = src[3];
        if a == 255 {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        } else if a > 0 {
            let af = a as f32 / 255.0;
            dst[0] = ((src[2] as f32 / af).round().clamp(0.0, 255.0)) as u8;
            dst[1] = ((src[1] as f32 / af).round().clamp(0.0, 255.0)) as u8;
            dst[2] = ((src[0] as f32 / af).round().clamp(0.0, 255.0)) as u8;
            dst[3] = a;
        }
    }

    let fp = rune::FramePixels {
        width: px_w,
        height: px_h,
        scale,
        rgba: rgba.into(),
    };
    let png = fp
        .to_png()
        .ok_or_else(|| anyhow::anyhow!("FramePixels::to_png returned None"))?;
    std::fs::write(out_path, png)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime(close_to_tray: bool) -> rune::Runtime<CompanionState> {
        let app = App::new(AppSpec::new(
            "Doable test",
            (1140.0, 720.0),
            CompanionState::preview_demo,
            view,
        ));
        let handle = app.handle();
        app.init(move || {
            let mut state = CompanionState::preview_demo();
            state.app_handle = Some(handle);
            state.cfg_snapshot.close_to_tray = close_to_tray;
            state
        })
        .headless_runtime((1140.0, 720.0), rune::Env::new(true, 1.0))
    }

    #[cfg(unix)]
    #[test]
    fn update_warning_and_prewarming_wait_for_a_supported_version() {
        use std::os::unix::fs::PermissionsExt;
        const ROOT: &str = "BUADIVE_RECHECK_TEST";
        let Some(root) = std::env::var_os(ROOT).map(std::path::PathBuf::from) else {
            // Use a new process so no other tests inherit the fixture PATH.
            let root = std::env::temp_dir().join(format!("buadive-recheck-{}", buadive_core::Uuid::new_v4()));
            std::fs::create_dir(&root).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "companion::tests::update_warning_and_prewarming_wait_for_a_supported_version"])
                .env("PATH", format!("{}:/usr/bin:/bin", root.display())).env("HOME", &root).env(ROOT, &root)
                .status().unwrap();
            std::fs::remove_dir_all(root).unwrap();
            assert!(status.success());
            return;
        };
        let (cli, version, calls) = (root.join("codex"), root.join("version"), root.join("calls"));
        std::fs::write(&cli, format!("#!/bin/sh\necho \"$*\" >> '{}'\ncat '{}'\n", calls.display(), version.display())).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut state = CompanionState::preview_demo();
        state.cfg_snapshot.provider = ProviderKind::Codex;
        // Returns whether prewarming resumed, whether it is blocked, and what the CLI was asked.
        let mut step = |output: &str| {
            std::fs::write(&version, output).unwrap();
            let _ = std::fs::remove_file(&calls);
            let codex = state.providers.iter().find(|p| p.kind == ProviderKind::Codex).unwrap();
            let fresh = rt.block_on(buadive_providers::discover_provider(ProviderKind::Codex, false, codex.outdated.clone()));
            let resumed = state.apply_recheck(fresh);
            (resumed, state.selected_outdated(), std::fs::read_to_string(&calls).unwrap())
        };
        assert_eq!(step("codex-cli 0.99.0"), (false, true, "--version\n".into()));
        assert_eq!(step("updating"), (false, true, "--version\n".into()));
        assert_eq!(step("codex-cli 0.180.0"), (true, false, "--version\nlogin status\n".into()));
        assert_eq!(step("codex-cli 0.180.0"), (false, false, "--version\nlogin status\n".into()));
    }

    fn byok_card() -> rune::Runtime<CompanionState> {
        let mut state = CompanionState::preview_demo();
        state.tab = ActiveTab::Settings;
        state.settings_page = settings::AI;
        state.p.more = true;
        state.choose_account(ProviderKind::OpenAiByok, None);
        state.openai_url_edit = TextEdit::new("https://a.example/v1");
        state.commit_config(false);
        let mut rt = preview_runtime(state, (1140., 3200.), 1.);
        rt.frame(0.);
        rt
    }

    #[test]
    fn byok_test_result_clears_on_edit_before_the_endpoint_is_saved() {
        let mut rt = byok_card();
        rt.update(|s, _| {
            s.byok_test_status = Some((true, "Connected".into()));
            s.toast = Some("Connected".into());
        });
        rt.frame(0.1);
        rt.click_by_role("textbox", "Custom endpoint");
        rt.key(Key::Command('a').into());
        assert!(rt.state.byok_test_status.is_some());
        rt.paste("https://b.example/v1");
        rt.frame(0.2);
        assert_eq!(rt.state.openai_url_edit.text, "https://b.example/v1");
        assert_eq!(rt.state.cfg_snapshot.api().openai_base_url, "https://a.example/v1");
        assert!(rt.state.byok_test_status.is_none());
        assert!(rt.state.toast.is_none());
        rt.click_by_role("textbox", "Exact model name");
        assert_eq!(rt.state.cfg_snapshot.api().openai_base_url, "https://b.example/v1");
    }

    #[test]
    fn byok_test_key_and_model_edits_clear_only_the_test_error() {
        let mut rt = byok_card();
        let failed = |s: &mut CompanionState, _: &mut Tx| {
            s.byok_test_status = Some((false, "Offline".into()));
            s.toast = Some("Saved settings".into());
        };
        rt.update(failed);
        rt.frame(0.1);
        rt.click("byok-access-key");
        rt.paste("replacement");
        rt.frame(0.2);
        assert_eq!(rt.state.openai_key_edit.text, "replacement");
        assert!(rt.state.byok_test_status.is_none());
        assert_eq!(rt.state.toast.as_deref(), Some("Saved settings"));

        rt.update(failed);
        rt.frame(0.3);
        rt.click_by_role("textbox", "Exact model name");
        rt.key(Key::Text("x".into()).into());
        rt.frame(0.4);
        assert!(rt.state.byok_test_status.is_none());
    }

    #[test]
    fn byok_test_ignores_late_answers_after_a_preset_or_account_change() {
        let mut rt = byok_card();
        let old = rt.state.begin_byok_test();
        rt.invalidate();
        rt.frame(0.1);
        assert!(rt.find_by_role("button", "Testing…").unwrap().disabled);
        rt.click("byok-preset-OpenRouter");
        rt.frame(0.2);
        assert!(!rt.find_by_role("button", "Test connection").unwrap().disabled);
        let s = &mut rt.state;
        let current = s.begin_byok_test();
        s.toast = Some("Unrelated notice".into());
        s.finish_byok_test(old, Ok("Connected".into()));
        assert_eq!(s.byok_test_id, Some(current));
        assert!(s.byok_test_status.is_none());
        assert_eq!(s.toast.as_deref(), Some("Unrelated notice"));
        s.finish_byok_test(current, Err(anyhow::anyhow!("Offline")));
        assert!(s.byok_test_id.is_none());
        assert_eq!(s.byok_test_status, Some((false, "Offline".into())));
        assert_eq!(s.toast.as_deref(), Some("Offline"));

        let pending = s.begin_byok_test();
        s.use_byok_account(ProviderKind::OpenAiByok, "Work", "other-model", |_| {}).unwrap();
        assert!(s.byok_test_id.is_none());
        let latest = s.begin_byok_test();
        s.finish_byok_test(latest, Ok("Connected".into()));
        s.finish_byok_test(pending, Err(anyhow::anyhow!("Late failure")));
        assert_eq!(s.byok_test_status, Some((true, "Connected".into())));
        assert_eq!(s.toast.as_deref(), Some("Connected"));
    }

    #[test]
    fn deepinfra_and_opencode_go_are_openai_compatible_presets() {
        for (label, host, path) in [
            ("1Endpoint", "1endpoint.dev", "/api/v1"),
            ("DeepInfra", "api.deepinfra.com", "/v1/openai"),
            ("OpenCode Go", "opencode.ai", "/inference/go/openai/v1"),
        ] {
            let url = providers::openai::PRESETS.iter().find(|(l, _)| *l == label).unwrap().1;
            let parsed = reqwest::Url::parse(url).unwrap();
            assert_eq!(parsed.scheme(), "https");
            assert_eq!(parsed.host_str(), Some(host));
            assert_eq!(parsed.path(), path);
        }
        // The already-shipped presets stay untouched.
        assert!(providers::openai::PRESETS.iter().any(|(l, u)| *l == "Groq (Fast)" && u.contains("api.groq.com")));
        assert!(providers::openai::PRESETS.iter().any(|(l, u)| *l == "OpenRouter" && u.contains("openrouter.ai")));
    }

    #[test]
    fn aimlapi_preset_sets_only_the_openai_byok_endpoint() {
        let url = providers::openai::PRESETS.iter().find(|(label, _)| *label == "AI/ML API").unwrap().1;
        let parsed = reqwest::Url::parse(url).unwrap();
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("api.aimlapi.com"));
        assert_eq!(parsed.path(), "/v1");

        let mut state = CompanionState::preview_demo();
        state.tab = ActiveTab::Settings;
        state.settings_page = settings::AI;
        state.cfg_snapshot.provider = ProviderKind::OpenAiByok;
        state.model_edit = TextEdit::new("openai/gpt-4.1-mini");
        state.openai_key_edit = TextEdit::new("test-key");
        let mut rt = preview_runtime(state, (1140., 3200.), 1.);
        rt.frame(0.);
        assert_eq!(rt.state.cfg_snapshot.byok.openai_base_url, "");

        rt.click("byok-preset-AI/ML API");
        rt.frame(0.1);
        let cfg = &rt.state.cfg_snapshot;
        assert_eq!(cfg.byok.openai_base_url, "https://api.aimlapi.com/v1");
        assert_eq!(cfg.byok.openai_api_key, "test-key");
        assert_eq!(cfg.model, "openai/gpt-4.1-mini");
        assert_eq!(cfg.provider, ProviderKind::OpenAiByok);
    }

    #[test]
    fn gemini_fallback_keys_have_their_own_fields_and_survive_a_round_trip() {
        let mut state = CompanionState::preview_demo();
        state.tab = ActiveTab::Settings;
        state.settings_page = settings::AI;
        state.cfg_snapshot.provider = ProviderKind::GeminiByok;
        state.model_edit = TextEdit::new("gemini-helium");
        state.gemini_key_edit = TextEdit::new("key-one");
        state.gemini_fallback_edits[0] = TextEdit::new("key-two, key-three");
        state.gemini_fallback_edits[2] = TextEdit::new(" key-four ");
        let mut rt = preview_runtime(state, (1140., 3200.), 1.);
        rt.frame(0.);
        rt.click("sw-gemini-free-key");
        rt.frame(0.1);
        let api = rt.state.cfg_snapshot.byok.clone();
        assert!(api.gemini_free_key);
        assert_eq!(api.gemini_keys(), ["key-one", "key-two", "key-three", "key-four"]);
        let shown: Vec<String> = (0..=GEMINI_FALLBACKS).map(|i| gemini_key_field(&api, i).text.to_string()).collect();
        assert_eq!(&shown[..5], ["key-one", "key-two", "key-three", "key-four", ""]);

        // More keys than fields are kept, not dropped.
        let many: Vec<String> = (0..13).map(|i| format!("k{i}")).collect();
        let api = buadive_core::config::ByokConfig { gemini_api_key: many.join(","), ..Default::default() };
        assert_eq!(gemini_key_field(&api, GEMINI_FALLBACKS).text.to_string(), "k9,k10,k11,k12");
    }

    #[test]
    fn pasted_gemini_keys_fill_the_fields_in_any_layout() {
        let key = |c: &str| format!("AIzaTest0-_{}", c.repeat(28));
        let (a, b, c, d) = (key("a"), key("b"), key("c"), key("d"));
        let mut state = CompanionState::preview_demo();
        state.cfg_snapshot.provider = ProviderKind::GeminiByok;
        state.gemini_key_edit = TextEdit::new(&a);
        state.add_gemini_keys(&format!("# my keys\r\nGEMINI_API_KEY_FOR_PROJECT_NUMBER=\"{b}\"\r\n{c}, {a}; {d}\n"));
        assert_eq!(state.cfg_snapshot.byok.gemini_keys(), [&a, &b, &c, &d]);
        assert_eq!(state.gemini_key_edit.text.to_string(), a);
        assert_eq!(state.gemini_fallback_edits[2].text.to_string(), d);
        let status = state.byok_test_status.clone().unwrap();
        assert!(status.0 && status.1.contains('3') && !status.1.contains("AIza"), "{status:?}");

        state.add_gemini_keys("nothing useful");
        assert!(!state.byok_test_status.clone().unwrap().0);
        assert_eq!(state.cfg_snapshot.byok.gemini_keys().len(), 4);

        let many: Vec<String> = (10..60).map(|i| format!("AIzaMany{i}{}", "x".repeat(29))).collect();
        state.add_gemini_keys(&many.join("\n"));
        assert!(!state.byok_test_status.clone().unwrap().0);
        assert!(state.cfg_snapshot.byok.gemini_api_key.len() <= GEMINI_KEYS_MAX_CHARS);
    }

    #[test]
    fn martllm_preset_sets_only_the_openai_byok_endpoint() {
        let url = providers::openai::PRESETS
            .iter()
            .find(|(label, _)| *label == "MartLLM")
            .unwrap()
            .1;
        let parsed = reqwest::Url::parse(url).unwrap();
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("api.martllm.com"));
        assert_eq!(parsed.path(), "/v1");

        let mut state = CompanionState::preview_demo();
        state.tab = ActiveTab::Settings;
        state.settings_page = settings::AI;
        state.cfg_snapshot.provider = ProviderKind::OpenAiByok;
        state.model_edit = TextEdit::new("google/gemini-3.1-flash-lite");
        state.openai_key_edit = TextEdit::new("test-key");
        let mut rt = preview_runtime(state, (1140., 3200.), 1.);
        rt.frame(0.);
        assert_eq!(rt.state.cfg_snapshot.byok.openai_base_url, "");

        rt.click("byok-preset-MartLLM");
        rt.frame(0.1);
        let cfg = &rt.state.cfg_snapshot;
        assert_eq!(cfg.byok.openai_base_url, "https://api.martllm.com/v1");
        assert_eq!(cfg.byok.openai_api_key, "test-key");
        assert_eq!(cfg.model, "google/gemini-3.1-flash-lite");
        assert_eq!(cfg.provider, ProviderKind::OpenAiByok);
    }

    #[test]
    fn aiapi_network_preset_sets_the_endpoint_and_drops_another_services_key() {
        let url = providers::openai::PRESETS
            .iter()
            .find(|(label, _)| *label == "AI API (aiapi.network)")
            .unwrap()
            .1;
        let parsed = reqwest::Url::parse(url).unwrap();
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("api.aiapi.network"));
        assert_eq!(parsed.path(), "/v1");

        let mut state = CompanionState::preview_demo();
        state.tab = ActiveTab::Settings;
        state.settings_page = settings::AI;
        state.cfg_snapshot.provider = ProviderKind::OpenAiByok;
        state.model_edit = TextEdit::new("gpt-6.1-terra");
        state.openai_key_edit = TextEdit::new("test-key");
        let mut rt = preview_runtime(state, (1140., 3200.), 1.);
        rt.frame(0.);
        assert_eq!(rt.state.cfg_snapshot.byok.openai_base_url, "");

        rt.click("byok-preset-AI API (aiapi.network)");
        rt.frame(0.1);
        let cfg = &rt.state.cfg_snapshot;
        assert_eq!(cfg.byok.openai_base_url, "https://api.aiapi.network/v1");
        assert_eq!(cfg.byok.openai_api_key, "");
        assert_eq!(cfg.model, "gpt-6.1-terra");
        assert_eq!(cfg.provider, ProviderKind::OpenAiByok);

        // Clicking the active preset again keeps the AI API key.
        rt.state.openai_key_edit = TextEdit::new("aiapi-key");
        rt.click("byok-preset-AI API (aiapi.network)");
        rt.frame(0.2);
        assert_eq!(rt.state.cfg_snapshot.byok.openai_api_key, "aiapi-key");
    }

    #[test]
    fn mute_wins_over_a_late_capture_frame() {
        let mut state = CompanionState::preview_demo();
        state.runs.clear();
        let frame = VoiceUiState {
            ready: true,
            listening: true,
            partial_transcript: "previous phrase".into(),
            rms_level: 0.8,
            waveform: [0.8; 16],
            ..Default::default()
        };
        state.voice_ui = capture_state(frame.clone(), true);
        let mut rt = preview_runtime(state, (1140., 720.), 1.);
        rt.frame(0.);
        assert!(rt.find("titlebar-kill-switch").is_some());

        rt.update(move |s, _| s.voice_ui = capture_state(frame, false));
        rt.frame(0.15);
        assert!(!rt.state.voice_ui.listening);
        assert!(rt.state.voice_ui.partial_transcript.is_empty());
        assert_eq!(rt.state.voice_ui.rms_level, 0.);
        assert!(rt.find("titlebar-kill-switch").is_none());
        assert!(!capture_state(VoiceUiState::default(), true).listening);
    }

    #[test]
    fn timeline_keeps_history_open_during_live_updates() {
        for size in [(1140., 720.), (1400., 900.)] {
            let mut state = CompanionState::preview_demo();
            state.tab = ActiveTab::Timeline;
            let history = state.runs[0].sanitized_for_history();
            let mut live = RunTrace::new("Open Calculator", "codex", "gpt-6-luna", "low");
            live.command_count = 1;
            state.live_status.running = true;
            state.live_status.last_run_id = Some(live.run_id.clone());
            state.live_status.goal = live.goal.clone();
            state.sync_runs(vec![history.clone(), live.clone()]);
            assert_eq!(state.selected_run_id.as_ref(), Some(&live.run_id));

            let mut rt = preview_runtime(state, size, 1.);
            rt.frame(0.);
            rt.click(&format!("run-{}", history.run_id));
            rt.frame(0.1);
            assert!(rt.find("restored-run-note").is_some());

            let event = buadive_core::TraceEvent::new(1, TraceEventKind::ToolResult, "Calculator", "Opened");
            let event_key = format!("event-{}", event.id);
            live.events.push(event);
            rt.update(|s, _| s.sync_runs(vec![history, live]));
            rt.frame(0.1);
            assert!(rt.find("restored-run-note").is_some());
            assert!(rt.find(&event_key).is_none());

            rt.click_by_role("button", "Back to running task");
            rt.frame(0.1);
            assert!(rt.find(&event_key).is_some());
            assert!(rt.find_by_role("button", "Back to running task").is_err());
        }
    }

    #[test]
    fn timeline_follows_a_new_command_but_not_completion() {
        let mut state = CompanionState::preview_demo();
        let history = state.runs[0].run_id.clone();
        let mut run = RunTrace::new("Open Calculator", "codex", "gpt-6-luna", "low");
        run.command_count = 1;
        state.runs.push(run);
        let mut runs = state.runs.clone();
        runs[1].success = Some(true);
        state.sync_runs(runs.clone());
        assert_eq!(state.selected_run_id.as_ref(), Some(&history));

        // The next command can finish before the next refresh.
        runs[1].command_count += 1;
        state.sync_runs(runs);
        assert_eq!(state.selected_run_id.as_ref(), Some(&state.runs[1].run_id));
    }

    #[test]
    fn paused_tasks_render_with_cancel_buttons_on_the_live_run_only() {
        for size in [(1140., 720.), (1400., 900.)] {
            let mut state = CompanionState::preview_demo();
            state.tab = ActiveTab::Timeline;
            let run = state.runs.last_mut().unwrap();
            run.success = None;
            state.live_status.running = true;
            state.live_status.last_run_id = Some(run.run_id.clone());
            state.live_status.paused_tasks = vec![
                buadive_agent::PausedTaskStatus::new("A long paused task title ".repeat(12)),
                buadive_agent::PausedTaskStatus::new("An older paused task"),
            ];
            let key = format!("cancel-paused-{}", state.live_status.paused_tasks[0].id);
            let older_key = format!("cancel-paused-{}", state.live_status.paused_tasks[1].id);

            let mut rt = preview_runtime(state, size, 1.);
            rt.frame(0.);
            let elements = rt.elements();
            let bounds = |key: &str| {
                elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap().rect
            };
            let [x, y, w, h] = bounds(&key);
            assert!(x >= 0. && x + w <= size.0);
            assert!(y + h <= bounds(&older_key)[1]);

            rt.update(|s, _| s.live_status.last_run_id = Some("another-run".into()));
            rt.frame(0.);
            assert!(rt.find(&key).is_none());

            rt.update(|s, _| {
                s.live_status.last_run_id = s.runs.last().map(|r| r.run_id.clone());
                s.live_status.running = false;
            });
            rt.frame(0.);
            assert!(rt.find(&key).is_none());
        }
    }

    #[test]
    fn typing_spaces_keeps_the_draft_local_by_default() {
        let mut state = CompanionState::preview_demo();
        state.goal_edit = TextEdit::new("open the document ");
        state.handle_goal_changed();
        assert!(!state.text_steerer.has_started());
        assert_eq!(state.goal_edit.text, "open the document ");
        state.cfg_snapshot.live_word_steer = true;
        state.handle_goal_changed();
        assert!(state.text_steerer.has_started());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn permissions_page_offers_fixes_only_for_missing_access() {
        for (allowed, size) in [(true, (1140., 720.)), (false, (1400., 900.))] {
            let mut state = CompanionState::preview_demo();
            state.tab = ActiveTab::Settings;
            state.permissions = settings::permissions::Permissions::preview(allowed);
            let mut rt = preview_runtime(state, size, 1.);
            rt.frame(0.);
            rt.click("section-6");
            rt.frame(0.1);
            assert!(rt.find("permission-ScreenCapture").is_some());
            assert_eq!(rt.find("permission-reset-ScreenCapture").is_some(), !allowed);
            assert_eq!(rt.find("permission-open-ScreenCapture").is_some(), !allowed);
            assert!(rt.find("permission-reset-Accessibility").is_none());
        }
    }

    #[test]
    fn typed_shortcut_normalizes_mac_symbols_and_spaces() {
        let mut s = CompanionState::preview_demo();
        for (typed, expected) in [("Command + Option + K", "Cmd+Alt+K"),
            ("\u{2318}+\u{21e7}+K", "Cmd+Shift+K"), ("⌘⇧K", "Cmd+Shift+K"), (" Ctrl + Alt + Space ", "Ctrl+Alt+Space")] {
            s.hotkey_edit = TextEdit::new(typed);
            s.apply_typed_hotkey();
            assert_eq!(s.cfg_snapshot.hotkeys.toggle_notch, expected);
            assert_eq!(s.hotkey_edit.text, expected);
        }
    }

    #[test]
    fn closing_only_hides_to_tray_when_enabled_and_recoverable() {
        assert!(runtime(true).state.hide_to_tray(true));
        assert!(!runtime(false).state.hide_to_tray(true), "off by default: close still quits");
        assert!(!runtime(true).state.hide_to_tray(false), "never hide without a tray icon to return from");

        let mut detached = CompanionState::preview_demo();
        detached.cfg_snapshot.close_to_tray = true;
        assert!(!detached.hide_to_tray(true), "nothing to hide without a window");
    }

    #[test]
    fn system_close_request_quits_when_the_tray_icon_is_missing() {
        // No notch thread runs in tests, so there is no tray icon.
        let mut rt = runtime(true);
        let mut response = CloseResponse::Defer;
        rt.update(|s, tx| response = handle_close_request(s, tx));
        assert_eq!(response, CloseResponse::Close);
    }

    #[test]
    fn recent_activity_can_scroll_to_and_open_the_oldest_run() {
        for size in [(1140., 720.), (1400., 900.)] {
            let mut state = CompanionState::preview_demo();
            state.tab = ActiveTab::Timeline;
            state.runs = (1..=50)
                .map(|i| RunTrace {
                    run_id: i.to_string(),
                    success: Some(true),
                    ..RunTrace::new(format!("Run {i}"), "codex", "test", "low")
                })
                .collect();
            state.selected_run_id = None;

            let mut rt = preview_runtime(state, size, 1.);
            rt.frame(0.);

            let (x, y) = rt.find("run-50").expect("newest run");
            rt.wheel(x, y, -10_000.);
            rt.click("run-1");
            assert_eq!(rt.state.selected_run_id.as_deref(), Some("1"));
        }
    }

    #[test]
    fn summary_messages_copy_selected_plain_text() {
        let mut state = CompanionState::preview_demo();
        state.tab = ActiveTab::Timeline;
        let reply = "Files:\nα.txt\nβ.txt";
        state.runs.last_mut().unwrap().events = vec![
            buadive_core::TraceEvent::new(0, TraceEventKind::RunStarted, "Start", "Goal: Show files"),
            buadive_core::TraceEvent::new(1, TraceEventKind::RunCompleted, "Done", reply),
        ];
        let mut rt = preview_runtime(state, (1140., 720.), 1.);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        rt.frame(0.);
        for (body, expected) in [("Show files", "Show files"), (reply, "α.txt\nβ.txt")] {
            let message = rt.elements().into_iter().find(|e| e.text.as_deref() == Some(body)).unwrap();
            let start = body.len() - expected.len();
            rt.update(|_, tx| tx.select_text(message.path, start..body.len()));
            rt.frame(0.1);
            rt.key(KeyEvent { key: Key::Command('c'), mods: rune::Mods { cmd: true, ..Default::default() } });
            rt.frame(0.1);
            assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(expected));
        }
        assert_eq!(rt.find_all_by_role("button", "Copy message").len(), 2);
    }

    #[test]
    fn restored_sanitized_runs_render_cleanly_in_sidebar_and_timeline() {
        let mut with_summary = RunTrace::new(
            "Open YouTube and find MrBeast",
            "antigravity",
            "gemini-helium",
            "low",
        );
        with_summary.events.push(buadive_core::TraceEvent::new(
            0,
            TraceEventKind::RunStarted,
            "Run started",
            "Goal: Open YouTube",
        ));
        with_summary.events.push(buadive_core::TraceEvent::new(
            1,
            TraceEventKind::RunStarted,
            "Run started",
            "Goal: Go to MrBeast",
        ));
        with_summary.events.push(buadive_core::TraceEvent::new(
            1,
            TraceEventKind::DomSnapshot,
            "DOM",
            "sensitive dom tree",
        ));
        with_summary.total_ms = Some(3200);
        with_summary.success = Some(true);
        with_summary.summary = Some("Navigated to MrBeast videos.".into());
        let with_summary = with_summary.sanitized_for_history();
        assert!(with_summary.events.is_empty());
        assert_eq!(with_summary.command_count(), 2);

        let mut without_summary = RunTrace::new("Quick stopped run", "codex", "gpt-6-luna", "low");
        without_summary.success = Some(false);
        let without_summary = without_summary.sanitized_for_history();

        let id_with = with_summary.run_id.clone();
        let id_without = without_summary.run_id.clone();

        for size in [(1140., 720.), (1400., 900.)] {
            let mut state = CompanionState::preview_demo();
            state.tab = ActiveTab::Timeline;
            state.runs = vec![without_summary.clone(), with_summary.clone()];
            state.selected_run_id = None;
            state.live_status.running = false;
            let mut rt = preview_runtime(state, size, 1.);
            rt.frame(0.);
            rt.click(&format!("run-{id_with}"));
            rt.frame(0.1);
            assert_eq!(rt.state.selected_run_id.as_deref(), Some(id_with.as_str()));
            assert!(rt.find("restored-run-summary").is_some());
            rt.update(|_, tx| tx.select_all_text("restored-run-summary"));
            rt.frame(0.1);
            assert_eq!(rt.selected_text(), with_summary.summary);
            assert!(rt.find_by_role_in("restored-run-summary", "button", "Copy message").is_ok());
            assert!(rt.find("restored-run-note").is_some());

            // Switching to Details mode must also degrade cleanly with zero events.
            rt.click("details");
            rt.frame(0.1);
            assert!(rt.state.details);
            assert!(rt.find("restored-run-summary").is_some());
            assert!(rt.find("restored-run-note").is_some());

            rt.click(&format!("run-{id_without}"));
            rt.frame(0.1);
            assert!(rt.find("restored-run-summary").is_none());
            assert!(rt.find("restored-run-note").is_some());
        }
    }

    #[test]
    fn recent_activity_controls_remove_only_completed_runs() {
        for size in [(1140., 720.), (1400., 900.)] {
            let mut state = CompanionState::preview_demo();
            state.tab = ActiveTab::Timeline;
            let run = |id: &str, success| RunTrace {
                run_id: id.into(), success, ..RunTrace::new(id, "test", "model", "low")
            };
            state.runs = vec![run("first", Some(true)), run("second", Some(false)), run("active", None)];
            state.selected_run_id = Some("second".into());
            let mut rt = preview_runtime(state, size, 1.);
            rt.frame(0.);
            assert!(rt.find("remove-run-active").is_none());
            rt.click("remove-run-first");
            assert!(rt.find("run-first").is_none());
            assert_eq!(rt.state.selected_run_id.as_deref(), Some("second"));

            rt.click("clear-recent");
            rt.click("cancel-clear-recent");
            assert!(rt.find("run-second").is_some());
            rt.click("clear-recent");
            // The running task finishes while the confirmation is open.
            rt.update(|s, _| s.runs.last_mut().unwrap().success = Some(true));
            rt.click("confirm-clear-recent");
            assert_eq!(rt.state.runs.len(), 1);
            assert_eq!(rt.state.selected_run_id.as_deref(), Some("active"));
            rt.click("remove-run-active");
            assert!(rt.state.selected_run_id.is_none());
            assert!(rt.find("clear-recent").is_none());
        }
    }

    /// A page of Settings, high enough that nothing has to be scrolled to.
    /// The window with this state, large enough for a whole page.
    pub(super) fn shown(state: CompanionState) -> rune::Runtime<CompanionState> {
        let mut rt = preview_runtime(state, (1140., 1800.), 1.);
        rt.frame(0.);
        rt
    }

    fn settings_at(page: usize, change: impl FnOnce(&mut CompanionState)) -> rune::Runtime<CompanionState> {
        let mut state = CompanionState::preview_demo();
        state.tab = ActiveTab::Settings;
        state.settings_page = page;
        change(&mut state);
        let mut rt = preview_runtime(state, (1140., 3200.), 1.);
        rt.frame(0.);
        rt
    }

    #[test]
    fn set_up_switches_to_an_ai_that_is_already_signed_in() {
        let mut state = CompanionState::preview_demo();
        state.setup_page = Some(1);
        let cfg = &mut state.cfg_snapshot;
        cfg.add_account(ProviderKind::Codex, "Work", "saved-codex-model").unwrap();
        let work = cfg.account_id(&ProviderKind::Codex).unwrap();
        cfg.select_account(ProviderKind::Antigravity, None, "gemini-helium");
        let mut rt = preview_runtime(state, (1140., 1400.), 1.);
        rt.frame(0.);
        rt.click("ai-codex");
        rt.frame(0.1);

        let cfg = &rt.state.cfg_snapshot;
        assert_eq!(cfg.provider, ProviderKind::Codex);
        assert_eq!(cfg.account_id(&ProviderKind::Codex), Some(work));
        assert_eq!(cfg.model, "saved-codex-model");
        assert_eq!(rt.state.setup_page, Some(1));
    }

    #[test]
    fn voice_settings_offer_the_download_until_it_has_finished() {
        let mut rt = settings_at(settings::VOICE, |s| {
            s.speech_model = SpeechModel::Moonshine;
            s.speech_installed = false;
        });
        assert!(rt.find("install-voice").is_some());
        rt.update(|s, _| s.installing = Some(42));
        rt.frame(0.1);
        assert!(rt.find("install-voice").is_none());
        rt.update(|s, _| { s.installing = None; s.speech_installed = true; });
        rt.frame(0.1);
        assert!(rt.find("install-voice").is_none());
    }

    #[test]
    fn wake_words_and_listening_at_start_exclude_each_other() {
        let mut rt = settings_at(settings::VOICE, |s| s.cfg_snapshot.voice.always_listening = true);
        rt.click("sw-wake");
        assert!(rt.state.cfg_snapshot.voice.wake_on_hey_dive);
        assert!(!rt.state.cfg_snapshot.voice.always_listening);
        rt.frame(0.3);
        rt.click("sw-always-listen");
        assert!(rt.state.cfg_snapshot.voice.always_listening);
        assert!(!rt.state.cfg_snapshot.voice.wake_on_hey_dive);
        // The voice of the computer reads the answers, so the other engine stays quiet.
        assert_eq!(rt.state.cfg_snapshot.voice.feedback_mode, buadive_core::VoiceFeedbackMode::Silent);

        let mut rt = settings_at(settings::CONTROL, |_| {});
        let before = rt.state.cfg_snapshot.pointer_context;
        rt.click("sw-pointer-context");
        assert_eq!(rt.state.cfg_snapshot.pointer_context, !before);
    }

    #[test]
    fn every_speech_model_can_be_chosen() {
        let mut rt = settings_at(settings::VOICE, |_| {});
        assert!(rt.find(&format!("speech-{}", SpeechModel::Moonshine.file_name())).is_none());
        rt.click("speech-more");
        rt.frame(0.1);
        for model in SpeechModel::PRIMARY.into_iter().chain(SpeechModel::LEGACY) {
            assert!(rt.find(&format!("speech-{}", model.file_name())).is_some(), "missing {}", model.display_name());
        }
        for model in [SpeechModel::Moonshine, SpeechModel::Qwen3Asr, SpeechModel::Cohere2Nano] {
            rt.click(&format!("speech-{}", model.file_name()));
            rt.frame(0.1);
            assert_eq!(rt.state.speech_model, model);
        }
    }

    #[test]
    fn one_choice_sets_how_fast_it_works() {
        let mut rt = settings_at(settings::AI, |s| s.cfg_snapshot.codex_fast = false);
        rt.click("speed-2");
        let cfg = rt.state.cfg_snapshot.clone();
        assert_eq!(cfg.speed(), Some(2));
        assert!(cfg.realtime_mode && cfg.speculative_thought_nav && cfg.streaming_execution);
        // What costs more, or sends nothing of the user's rules, is its own choice.
        assert!(!cfg.codex_fast);
        assert_eq!(cfg.cli_isolation, AppConfig::default().cli_isolation);
        rt.frame(0.3);
        rt.click("speed-1");
        assert_eq!(rt.state.cfg_snapshot.speed(), Some(1));
        assert!(!rt.state.cfg_snapshot.realtime_mode);
    }

    #[test]
    fn a_speed_shows_as_chosen_on_every_model_of_every_ai() {
        let mut state = CompanionState::preview_demo();
        for kind in ProviderKind::all().iter() {
            for model in chat::models_of(&state, kind) {
                state.cfg_snapshot.provider = kind.clone();
                state.cfg_snapshot.model = model.id.clone();
                for card in 0..3 {
                    state.cfg_snapshot.set_speed(card);
                    state.fit_effort();
                    let shown = state.speed_card();
                    assert!(shown.is_some(), "{} {} {card}", kind.id(), model.id);
                    assert_eq!(shown == Some(2), card == 2, "{} {}", kind.id(), model.id);
                }
            }
        }
        use ReasoningEffort::*;
        assert_eq!(nearest_effort(&[None, Medium], Low), Medium);
        assert_eq!(nearest_effort(&[None, Low, Medium], High), Medium);
        assert_eq!(nearest_effort(&[], High), High);
    }

    #[test]
    fn speed_and_model_are_chosen_from_the_box_on_home() {
        let mut state = CompanionState::preview_demo();
        for p in &mut state.providers { p.installed = true; p.signed_in = Some(true); }
        let mut rt = preview_runtime(state, (1140., 720.), 1.);
        rt.frame(0.);
        rt.click("ask-speed");
        rt.frame(0.2);
        rt.click("pick-speed-2");
        rt.frame(0.4);
        assert_eq!(rt.state.cfg_snapshot.speed(), Some(2));
        assert!(rt.find("pick-speed-2").is_none());
        rt.click("ask-model");
        rt.frame(0.6);
        // A model of another AI changes the AI too.
        let other = rt.state.providers.iter().find(|p| p.kind != rt.state.cfg_snapshot.provider && !p.kind.is_byok()).unwrap().kind.clone();
        let id = fallback_models(&other)[0].id.clone();
        rt.update(|s, _| s.choose_model(&other, &id));
        assert_eq!((&rt.state.cfg_snapshot.provider, &rt.state.cfg_snapshot.model), (&other, &id));
        // The test window has no key handler of its own.
        rt.update(|s, tx| assert!(handle_key_capture(s, &Key::Escape.into(), tx)));
        rt.frame(0.8);
        assert!(rt.state.p.picker.is_none());
    }

    #[test]
    fn a_chat_keeps_every_message_with_its_path() {
        let mut state = CompanionState::preview_demo();
        state.show_example("chat");
        let old: Vec<String> = state.p.earlier.iter().map(|t| t.id.clone()).collect();
        let mut rt = preview_runtime(state, (1140., 1500.), 1.);
        rt.frame(0.);
        for id in &old { assert!(rt.find(&format!("talk-{id}")).is_some(), "{id}"); }
        rt.update(|s, _| {
            // Only messages of this chat are above, in their order, however long ago they were.
            let now = buadive_core::activity::Task { chat: "a".into(), ..s.p.tasks[0].clone() };
            let at = |minutes: i64, id: &str, chat: &str| buadive_core::activity::Task { id: id.into(), chat: chat.into(), at: now.at - chrono::Duration::minutes(minutes), ..now.clone() };
            let all = vec![at(5, "b", "a"), at(5, "b", "a"), at(9, "other", ""), at(2000, "a", "")];
            assert_eq!(pages::said_before_in(Some(&now), all.clone().into_iter()).into_iter().map(|t| t.id).collect::<Vec<_>>(), ["a", "b"]);
            // The side list has one line for each chat, with its first words.
            let mut list = all;
            list.remove(1);
            list[2].goal = "Asked first".into();
            assert_eq!(chat::chats_of(&list).into_iter().map(|(t, name)| (t.id.as_str(), name)).collect::<Vec<_>>(), [("b", "Asked first"), ("other", now.goal.as_str())]);
            s.new_task();
            assert!(s.p.earlier.is_empty());
        });
    }

    #[test]
    fn an_answer_has_cards_a_graph_and_next_steps_and_long_words_stay_inside() {
        for (size, screen) in [((1140., 1400.), "answer"), ((900., 1400.), "answer"), ((1140., 1200.), "answer-links")] {
            let mut state = CompanionState::preview_demo();
            state.show_example(screen);
            let mut rt = preview_runtime(state, size, 1.);
            rt.frame(0.);
            if screen == "answer" {
                for key in ["card-1", "card-3", "answer-drawing", "next-0", "next-1", "asked"] { assert!(rt.find(key).is_some(), "{key}"); }
                assert!(rt.find("next-2").is_none());
            } else {
                assert!(rt.find("link-open-1").is_some() && rt.find("link-copy-1").is_some() && rt.find("next-0").is_none());
            }
        }
    }

    #[test]
    fn a_task_shows_its_whole_path_with_pictures() {
        let mut state = CompanionState::preview_demo();
        state.show_example("running");
        let mut rt = preview_runtime(state, (1140., 1100.), 1.);
        rt.frame(0.);
        assert!(rt.find("job-stop").is_some() && rt.find("step-0").is_some() && rt.find("live-picture").is_some());
        rt.update(|s, _| { s.live_status.running = false; s.p.now.as_mut().unwrap().ok = Some(true); });
        rt.frame(0.1);
        assert!(rt.find("job-stop").is_none() && rt.find("live-picture").is_none());
        // The steps of a finished task are there at once, and a small picture opens large.
        assert!(rt.find("step-0").is_some());
        rt.click("shot-0");
        rt.frame(0.2);
        assert!(rt.find("large-picture").is_some());
        rt.update(|s, tx| assert!(handle_key_capture(s, &Key::Escape.into(), tx)));
        rt.frame(0.2);
        assert!(rt.find("large-picture").is_none());
        // A line with more in it shows every tool used there, and the path itself is never hidden.
        assert!(rt.find("step-0").is_some() && rt.find("worked").is_some());
        // Large pictures are a choice in Settings. Small ones are the default.
        let wide = |rt: &rune::Runtime<CompanionState>| rt.elements().iter().find(|e| e.key.as_deref() == Some("shot-0")).map_or(0., |e| e.rect[2]);
        let small = wide(&rt);
        rt.update(|s, _| s.cfg_snapshot.large_step_pictures = true);
        rt.frame(0.3);
        assert!(small < 130. && wide(&rt) > 300., "{small} {}", wide(&rt));
    }

    #[test]
    fn every_look_of_settings_can_be_drawn() {
        for look in 0..3 {
            let mut state = CompanionState::preview_demo();
            (state.tab, state.settings_page, state.cfg_snapshot.settings_layout) = (ActiveTab::Settings, settings::LOOK, look);
            // High enough for all groups on one page.
            let mut rt = preview_runtime(state, (1140., 12000.), 1.);
            rt.frame(0.);
            assert!(rt.find("sw-cursor").is_some());
            rt.click("layout-1");
            assert_eq!(rt.state.cfg_snapshot.settings_layout, 1);
            rt.frame(0.2);
            rt.click(&format!("section-{}", settings::BAR));
            assert_eq!(rt.state.settings_page, settings::BAR);
        }
    }

    #[test]
    fn accounts_can_be_opened_for_every_ai() {
        for kind in ProviderKind::all().iter() {
            let mut rt = settings_at(settings::AI, |s| s.cfg_snapshot.provider = kind.clone());
            rt.click("ai-more");
            rt.frame(0.2);
            assert!(rt.state.p.more, "{}", kind.id());
        }
    }

    #[test]
    fn a_list_that_was_open_does_not_come_back() {
        let mut rt = preview_runtime(CompanionState::preview_demo(), (1140., 720.), 1.);
        rt.frame(0.);
        rt.click("ask-speed");
        rt.frame(0.2);
        rt.update(|s, _| { s.search_tasks(); s.new_task(); });
        rt.frame(0.2);
        assert!(rt.find("pick-speed-0").is_none());
    }

    #[test]
    fn an_old_chat_opens_with_all_its_messages() {
        let mut state = CompanionState::preview_demo();
        state.show_example("home");
        state.p.tasks[1].chat = "example-3".into();
        let mut rt = preview_runtime(state, (1140., 1500.), 1.);
        rt.frame(0.);
        assert!(rt.find("old-example-2").is_some() && rt.find("old-example-3").is_none(), "one line for the chat");
        rt.click("old-example-2");
        rt.frame(0.1);
        assert!(rt.find("talk-example-3").is_some() && rt.find("talk-example-4").is_none());
        assert!(rt.find("delete-example-3").is_some(), "the whole chat is deleted");
    }

    #[test]
    fn the_side_list_opens_old_tasks_and_starts_new_ones() {
        let mut state = CompanionState::preview_demo();
        state.show_example("home");
        let mut rt = preview_runtime(state, (1140., 720.), 1.);
        rt.frame(0.);
        rt.click("old-example-3");
        rt.frame(0.1);
        assert_eq!((rt.state.tab, rt.state.p.task_open.as_deref()), (ActiveTab::Activity, Some("example-3")));
        rt.click("menu-New chat");
        rt.frame(0.2);
        assert_eq!(rt.state.tab, ActiveTab::Home);
        rt.click("menu-Saved");
        rt.frame(0.3);
        assert_eq!(rt.state.tab, ActiveTab::Notes);
        rt.click("saved-1");
        assert_eq!(rt.state.tab, ActiveTab::Shortcuts);
        rt.click("side-toggle");
        assert!(rt.state.cfg_snapshot.slim_menu);
    }

    #[test]
    fn a_better_dive_vision_is_offered_until_later_is_pressed() {
        let rt = settings_at(settings::AI, |s| s.preview_vision_update = true);
        assert!(rt.find("btn-install-ultra-fast").is_some());
        let mut state = CompanionState::preview_demo();
        state.preview_vision_update = true;
        let mut rt = preview_runtime(state, (1140., 1400.), 1.);
        rt.frame(0.);
        assert!(rt.find("vision-update").is_some());
        rt.click("vision-later");
        rt.frame(0.1);
        assert!(rt.state.vision_update_dismissed);
        assert!(rt.find("vision-update").is_none());
    }

    #[test]
    fn the_language_changes_at_once_in_set_up_and_settings() {
        let at = |lang| UiLanguage::ALL.iter().position(|l| *l == lang).unwrap();
        let mut state = CompanionState::preview_demo();
        state.setup_page = Some(1);
        let mut rt = preview_runtime(state, (1140., 1400.), 1.);
        rt.frame(0.);
        rt.click(&format!("setup-language-{}", at(UiLanguage::ChineseSimplified)));
        rt.frame(0.1);
        assert_eq!(rt.state.cfg_snapshot.ui_language, UiLanguage::ChineseSimplified);
        rt.update(|s, _| s.setup_page = None);
        rt.frame(0.1);
        assert!(rt.find_by_role("button", "设置").is_ok());

        // Every page can be drawn in every language.
        for lang in UiLanguage::ALL {
            let mut rt = settings_at(settings::LOOK, |_| {});
            rt.click(&format!("ui-language-{}", at(lang)));
            rt.frame(0.1);
            assert_eq!(rt.state.cfg_snapshot.ui_language, lang);
            for page in settings::AI..=settings::ABOUT {
                rt.update(|s, _| s.settings_page = page);
                rt.frame(0.1);
            }
            for tab in [ActiveTab::Home, ActiveTab::Activity, ActiveTab::Timeline, ActiveTab::Notes, ActiveTab::Shortcuts, ActiveTab::Learn, ActiveTab::Tests] {
                rt.update(|s, _| s.tab = tab);
                rt.frame(0.1);
            }
        }
    }
}
