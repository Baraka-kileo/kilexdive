mod accounts;
mod pages;
mod parts;
mod settings;
use buadive_agent::{AgentHarness, LiveStatus};
use buadive_core::{
    AppConfig, ProviderKind, ReasoningEffort, RunTrace, SpeechModel,
    SteerEvent, SteeringHub, TraceEventKind,
};
use buadive_providers::{
    discovery::fallback_models, probe_all_providers, test_byok_connection, ModelInfo, ProviderStatus,
};
use buadive_voice::{
    list_input_devices, IncrementalWordSteerer, SteerDecision, VoiceEngine, VoiceUiState,
};
use parking_lot::RwLock;
use rune::{
    col, el, icon, row, text, App, AppHandle, AppSpec, CloseResponse, Color, ColorScheme, Cx, El, Icon, Key,
    KeyEvent, ScrollSpec, TextEdit, TextStyle, Titlebar, Tx,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Slider, Switch,
    TextInput,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

// Crisp 16x16 minimal Lucide-style vector icons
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
fn bg_void() -> Color { shade(0x000000, 0xFFFFFF) }
fn bg_sidebar() -> Color { shade(0x000000, 0xF7F7F9) }
fn bg_surface() -> Color { shade(0x111113, 0xF6F6F8) }
fn bg_elevated() -> Color { shade(0x1D1D20, 0xEAEAEE) }
fn bg_hover() -> Color { shade(0x2A2A2F, 0xDFDFE5) }
/// The chosen one of a few small buttons.
fn bg_chosen() -> Color { shade(0x3C3C43, 0xFFFFFF) }
fn bg_code() -> Color { shade(0x0A0A0B, 0xF0F0F3) }
fn border_subtle() -> Color { shade(0x222226, 0xE1E1E6) }
fn border_strong() -> Color { shade(0x3A3A41, 0xCACAD2) }
fn text_primary() -> Color { shade(0xF7F7F9, 0x141417) }
fn text_muted() -> Color { shade(0xA3A3AD, 0x5F5F69) }
fn text_dim() -> Color { shade(0x82828D, 0x74747F) }
fn good() -> Color { shade(0x4ADE80, 0x15803D) }
fn bad() -> Color { shade(0xF87171, 0xB91C1C) }
/// The chosen colour, light enough on dark and dark enough on white.
fn accent() -> Color {
    let a = buadive_cursor::style::accent();
    let (r, g, b) = if is_dark() { a.light } else { a.main };
    Color::srgb_u8(r, g, b)
}
fn on_accent() -> Color { shade(0x1F0812, 0xFFFFFF) }
/// Small words in the chosen colour.
fn link() -> Color {
    let (r, g, b) = buadive_cursor::style::accent().deep;
    if is_dark() { accent().mix(Color::srgb(0xFFFFFF), 0.25) } else { Color::srgb_u8(r, g, b) }
}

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
    pub start_in_background: bool,
}

pub struct CompanionState {
    deps: Option<Arc<AppDeps>>,
    app_handle: Option<AppHandle<CompanionState>>,

    tab: ActiveTab,
    goal_edit: TextEdit,
    model_edit: TextEdit,
    hotkey_edit: TextEdit,
    openai_key_edit: TextEdit,
    openai_url_edit: TextEdit,
    anthropic_key_edit: TextEdit,
    anthropic_url_edit: TextEdit,
    gemini_key_edit: TextEdit,
    gemini_url_edit: TextEdit,
    quick_google_edit: TextEdit,
    quick_jev_edit: TextEdit,
    quick_testing: bool,
    /// How fast the quick brain answered, or why it did not.
    quick_result: Option<(bool, String)>,

    recording_hotkey: bool,
    hotkey_error: Option<String>,
    byok_testing: bool,
    byok_test_status: Option<(bool, String)>,
    network_checking: bool,
    network_summary: Option<String>,
    cli_startup: Option<String>,
    active_lens_label: Option<String>,
    /// Speech model picked in Settings. It becomes active once its file is installed.
    speech_model: SpeechModel,
    speech_installed: bool,

    live_word_steer: bool,
    text_steerer: IncrementalWordSteerer,
    text_session: u64,
    selected_run_id: Option<String>,
    details: bool,
    settings_page: usize,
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
    /// What the pages remember.
    p: pages::Pages,
}

impl CompanionState {
    fn from_deps(deps: Arc<AppDeps>, handle: Option<AppHandle<CompanionState>>) -> Self {
        let cfg = deps.config.read().clone();
        let stride = cfg.voice.steer_word_stride;
        Self {
            tab: ActiveTab::Home,
            goal_edit: TextEdit::new(""),
            model_edit: TextEdit::new(&cfg.model),
            hotkey_edit: TextEdit::new(&cfg.hotkeys.toggle_notch),
            openai_key_edit: TextEdit::new(&cfg.api().openai_api_key),
            openai_url_edit: TextEdit::new(&cfg.api().openai_base_url),
            anthropic_key_edit: TextEdit::new(&cfg.api().anthropic_api_key),
            anthropic_url_edit: TextEdit::new(&cfg.api().anthropic_base_url),
            gemini_key_edit: TextEdit::new(&cfg.api().gemini_api_key),
            gemini_url_edit: TextEdit::new(&cfg.api().gemini_base_url),
            quick_google_edit: TextEdit::new(&cfg.quick_google_key),
            quick_jev_edit: TextEdit::new(&cfg.quick_jev_key),
            quick_testing: false,
            quick_result: None,
            recording_hotkey: false,
            hotkey_error: None,
            byok_testing: false,
            byok_test_status: None,
            network_checking: false,
            network_summary: None,
            cli_startup: deps.harness.providers.startup_status_for(&cfg.provider),
            active_lens_label: None,
            speech_model: SpeechModel::from_path(&cfg.voice.stt_model_path),
            speech_installed: SpeechModel::from_path(&cfg.voice.stt_model_path).installed_path().is_some(),
            live_word_steer: true,
            text_session: buadive_voice::next_session(),
            text_steerer: IncrementalWordSteerer::new(stride),
            details: false,
            settings_page: 0,
            update_status: "Automatic updates enabled".into(),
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
            setup_page: (!welcome_marker().is_file()).then_some(0),
            intro_seconds: 0.,
            selected_run_id: None,
            toast: None,
            live_status: deps.harness.status(),
            voice_ui: deps.voice.ui_state(),
            input_devices: list_input_devices(),
            runs: deps.harness.traces.runs(),
            providers: Vec::new(),
            discovering_providers: true,
            p: pages::Pages::new(buadive_core::activity::list(), buadive_core::shortcuts::list()),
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
            openai_key_edit: TextEdit::new(""),
            openai_url_edit: TextEdit::new(""),
            anthropic_key_edit: TextEdit::new(""),
            anthropic_url_edit: TextEdit::new(""),
            gemini_key_edit: TextEdit::new(""),
            gemini_url_edit: TextEdit::new(""),
            quick_google_edit: TextEdit::new(""),
            quick_jev_edit: TextEdit::new(""),
            quick_testing: false,
            quick_result: None,
            recording_hotkey: false,
            hotkey_error: None,
            byok_testing: false,
            byok_test_status: None,
            network_checking: false,
            network_summary: Some("Online · 24 ms".into()),
            cli_startup: None,
            active_lens_label: None,
            speech_model: SpeechModel::Moonshine,
            speech_installed: true,
            live_word_steer: true,
            text_session: buadive_voice::next_session(),
            text_steerer: IncrementalWordSteerer::new(3),
            details: false,
            settings_page: 0,
            update_status: "Automatic updates enabled".into(),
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
            setup_page: None,
            intro_seconds: 3.,
            selected_run_id: Some(rid.clone()),
            toast: None,
            live_status: LiveStatus {
                running: false,
                step: 2,
                goal: "open youtube and go to mrbeast".into(),
                status_text: "Ready · Moonshine Medium Streaming · Alt+Shift+Space".into(),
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
                listening: true,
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
                    signed_in: Some(true),
                    account_email: None,
                    executable_path: Some(r"C:\Users\alish\AppData\Local\agy\bin\agy.EXE".into()),
                    protocol: "acp-stdio (warm)".into(),
                    login_command: "agy acp --login".into(),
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
            p: pages::Pages::new(Vec::new(), Vec::new()),
            cfg_snapshot: cfg,
        }
    }

    fn sync_from_live(&mut self) {
        let Some(ref deps) = self.deps else { return };
        let prior = self.runs.last().map(|r| r.run_id.clone());
        self.live_status = deps.harness.status();
        self.voice_ui = deps.voice.ui_state();
        self.runs = deps.harness.traces.runs();
        self.cli_startup = deps
            .harness
            .providers
            .startup_status_for(&self.cfg_snapshot.provider);
        self.active_lens_label = deps.harness.lens.current().map(|sel| {
            let win = if sel.window_title.is_empty() {
                "selected region".to_string()
            } else {
                truncate(&sel.window_title, 28)
            };
            format!("Spot you picked ({:?}) · {}", sel.mode, win)
        });
        if self.selected_run_id.is_none() || self.live_status.running || self.runs.last().map(|r| &r.run_id) != prior.as_ref() {
            if let Some(last) = self.runs.last() {
                self.selected_run_id = Some(last.run_id.clone());
            }
        }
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
        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(payload.to_string())) {
            Ok(_) => self.toast = Some(format!("Copied {} to clipboard", label)),
            Err(e) => self.toast = Some(format!("Clipboard error: {}", e)),
        }
    }

    fn handle_goal_changed(&mut self) {
        if self.goal_edit.text.trim().is_empty() {
            self.text_steerer.reset();
            self.text_session = buadive_voice::next_session();
            return;
        }
        if !self.live_word_steer { return; }
        if let SteerDecision::EmitPartial { full, delta, word_count, .. } =
            self.text_steerer.on_partial(&self.goal_edit.text, true)
        {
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
        if let SteerDecision::Finalize { full, word_count, .. } = self.text_steerer.on_final(raw) {
            if let Some(deps) = &self.deps {
                deps.hub.send(SteerEvent::text_final(full, word_count).in_session(self.text_session));
            }
        }
        self.tab = ActiveTab::Home;
        self.text_session = buadive_voice::next_session();
        self.goal_edit = TextEdit::new("");
    }

    fn finish_setup(&mut self) {
        let path = welcome_marker();
        if let Err(err) = std::fs::create_dir_all(path.parent().unwrap()).and_then(|_| std::fs::write(path, "1")) {
            self.toast = Some(format!("Could not remember setup: {err}"));
        }
        self.setup_page = None;
        self.tab = ActiveTab::Home;
    }

    fn connect_provider(&mut self, kind: ProviderKind, installed: bool, logout: bool) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.connecting.is_some() || deps.harness.status().running { return; }
        if logout && self.signout_confirm.as_ref() != Some(&kind) {
            self.signout_confirm = Some(kind.clone());
            self.connection_note = Some(if self.cfg_snapshot.account(&kind).is_none() {
                format!("Sign out of the shared {} CLI? This affects other apps using it.", kind.short_name())
            } else {
                format!("Sign out of this {} account?", kind.short_name())
            });
            return;
        }
        self.signout_confirm = None;
        self.logging_out = logout;
        self.discovery_version += 1;
        self.discovering_providers = false;
        self.connection_note = if kind == ProviderKind::Pi {
            Some("Use /login or /logout in Pi, then close the terminal.".into())
        } else { None };
        let id = self.cfg_snapshot.account_id(&kind);
        let engine = deps.harness.providers.for_account(id);
        self.connecting = Some(kind.clone());
        let onboarding = self.setup_page.is_some();
        deps.runtime.spawn(async move {
            engine.disconnect(&kind).await;
            let result = crate::dependencies::setup(&kind, installed, id, logout).await;
            engine.disconnect(&kind).await;
            let list = probe_all_providers(false).await;
            handle.update(move |s, _| {
                s.connecting = None;
                s.logging_out = false;
                s.providers = list;
                if result.is_ok() && installed { s.reset_session(); }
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

    fn check_updates(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.checking { return; }
        self.checking = true;
        deps.runtime.spawn(async move {
            let result = crate::updates::check().await;
            handle.update(move |s, _| {
                s.checking = false;
                s.update_status = result.unwrap_or_else(|e| format!("Check failed · {e}"));
            });
        });
    }

    fn restart_for_update(&mut self) {
        if let (Some(deps), Some(app)) = (&self.deps, &self.app_handle) {
            if deps.harness.status().running || deps.voice.is_listening() || self.connecting.is_some() || self.installing.is_some() {return;}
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
            self.activate_speech_model("active");
        }
    }

    fn activate_speech_model(&mut self, status: &str) {
        let label = self.speech_model.label();
        self.cfg_snapshot.voice.enabled = true;
        self.speech_installed = true;
        self.commit_config(true);
        if let Some(d) = &self.deps {
            d.voice.reload(self.cfg_snapshot.voice.clone());
            self.voice_ui.last_error = None;
            self.voice_ui.backend_label = format!("Loading {label}…");
        }
        self.toast = Some(format!("{label} {status}"));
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
        buadive_voice::play_sample(voice);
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
                match result {
                    Ok((Some(dir), _)) => {
                        crate::install::configure(&mut s.cfg_snapshot.voice, &dir, model);
                        s.activate_speech_model("installed and active");
                    }
                    Ok((None, Some(model_path))) => {
                        s.cfg_snapshot.voice.stt_model_path = model_path.to_string_lossy().into_owned();
                        s.activate_speech_model("installed and active");
                    }
                    Ok((None, None)) => {}
                    Err(e) => s.setup_error = Some(format!("{e:#}")),
                }
            });
        });
    }

    fn test_current_byok(&mut self) {
        let (Some(deps), Some(handle)) = (self.deps.clone(), self.app_handle.clone()) else { return };
        if self.byok_testing { return; }
        self.commit_config(true);
        let kind = self.cfg_snapshot.provider.clone();
        let byok = self.cfg_snapshot.api().clone();
        let model = self.cfg_snapshot.model.clone();
        self.byok_testing = true;
        self.byok_test_status = None;
        deps.runtime.spawn(async move {
            let res = test_byok_connection(&kind, &byok, &model).await;
            handle.update(move |s, _| {
                s.byok_testing = false;
                match res {
                    Ok(msg) => {
                        s.byok_test_status = Some((true, msg.clone()));
                        s.toast = Some(msg);
                    }
                    Err(e) => {
                        let emsg = format!("{e:#}");
                        s.byok_test_status = Some((false, emsg.clone()));
                        s.toast = Some(emsg);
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

    fn start_recording_hotkey(&mut self) {
        self.recording_hotkey = !self.recording_hotkey;
        self.hotkey_error = None;
        if self.recording_hotkey {
            self.toast = Some("Press your new keys now. Esc to cancel.".into());
        }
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
        self.commit_config(true);
        self.toast = Some(format!("Your keys are now {chord}"));
    }

    fn prewarm_selected_provider(&self) {
        let Some(ref deps) = self.deps else { return };
        let providers = deps.harness.providers.for_account(self.cfg_snapshot.account_id(&self.cfg_snapshot.provider));
        let kind = self.cfg_snapshot.provider.clone();
        let model = self.cfg_snapshot.model.clone();
        let effort = self.cfg_snapshot.reasoning_effort;
        let prompt = buadive_agent::build_turn_system_prompt(&self.cfg_snapshot, &model, effort);
        deps.runtime.spawn(async move {
            let _ = providers
                .warm_up_session(kind, &model, effort, &prompt)
                .await;
        });
    }

    fn toggle_voice(&mut self) {
        if !self.voice_ui.ready {
            self.tab = ActiveTab::Settings;
            self.settings_page = settings::VOICE;
            return;
        }
        if let Some(ref deps) = self.deps {
            deps.voice.toggle_listening();
            crate::notch::wake();
            self.voice_ui = deps.voice.ui_state();
        }
    }

    fn select_microphone(&mut self, device: Option<String>) {
        self.cfg_snapshot.voice.input_device = device.clone();
        if let Some(ref deps) = self.deps {
            deps.voice.set_input_device(device.clone());
            crate::notch::wake();
            self.voice_ui = deps.voice.ui_state();
        }
        self.commit_config(true);
        self.toast = Some(format!(
            "Microphone · {}",
            device.as_deref().unwrap_or("System default")
        ));
    }

    fn refresh_microphones(&mut self) {
        self.input_devices = list_input_devices();
        self.toast = Some(format!("Found {} microphone(s)", self.input_devices.len()));
    }

    fn stop_active(&mut self) {
        if let Some(ref deps) = self.deps {
            let _ = buadive_cursor::emergency_release_all_inputs();
            deps.harness.lens.clear();
            deps.hub.request_cancel();
            deps.voice.stop_listening();
            crate::notch::wake();
            self.toast = Some("Stopped".into());
        }
    }

    fn clear_memory(&mut self) {
        let store = buadive_core::MemoryStore::new_default();
        match store.clear_all() {
            Ok(_) => {
                if let Some(ref deps) = self.deps {
                    deps.new_session_signal.store(true, Ordering::SeqCst);
                }
                self.toast = Some("Forgotten".into());
            }
            Err(e) => {
                self.toast = Some(format!("Could not clear memory: {e:#}"));
            }
        }
    }

    fn clear_lens(&mut self) {
        if let Some(ref deps) = self.deps {
            deps.harness.lens.clear();
        }
        self.active_lens_label = None;
        self.toast = Some("Cleared".into());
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
            let summary = match &snap.status {
                buadive_core::NetworkStatus::Healthy { rtt_ms } => format!("Online · {} ms", rtt_ms),
                buadive_core::NetworkStatus::Degraded { rtt_ms, loss_pct, .. } => {
                    format!("Slow network · {} ms ({}% loss)", rtt_ms, loss_pct)
                }
                buadive_core::NetworkStatus::Offline { .. } => {
                    "Offline · no internet reachability".into()
                }
                buadive_core::NetworkStatus::Unknown => "Not checked".into(),
            };
            let toast = snap.user_prompt().unwrap_or_else(|| format!("Internet healthy ({})", summary));
            handle.update(move |s, _| {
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
        api.gemini_api_key = self.gemini_key_edit.text.trim().to_string();
        api.gemini_base_url = self.gemini_url_edit.text.trim().to_string();

        if let Some(ref deps) = self.deps {
            let account = self.cfg_snapshot.account_id(&self.cfg_snapshot.provider);
            deps.harness
                .providers
                .for_account(account)
                .invalidate_readiness(&self.cfg_snapshot.provider);
            *deps.config.write() = self.cfg_snapshot.clone();
            crate::notch::apply_look(&self.cfg_snapshot);
            crate::notch::wake();
        }
        if save_to_disk {
            match self.cfg_snapshot.save() {
                Ok(_) => {}
                Err(e) => self.toast = Some(format!("It was not saved: {e}")),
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
            self.toast = Some("Asking each AI what it has".into());
        }
        deps.runtime.spawn(async move {
            let list = probe_all_providers(live).await;
            handle.update(move |s, _| {
                if version != s.discovery_version { return; }
                s.providers = list;
                s.connection_note = None;
                s.discovering_providers = false;
                if live {
                    s.toast = Some("The models are up to date".into());
                }
            });
        });
    }
}

fn inter_style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).tracking(size * buadive_cursor::typography::TRACKING)
}

fn zinc_kit() -> Kit {
    let mut k = rune_theme_opencode::kit(is_dark()).clone();
    let ty = &mut k.ty;
    for style in [&mut ty.ui, &mut ty.ui_medium, &mut ty.ui_compact, &mut ty.small,
        &mut ty.small_medium, &mut ty.body, &mut ty.body_medium, &mut ty.text_small,
        &mut ty.text_small_medium, &mut ty.text_xsmall, &mut ty.text_xsmall_medium, &mut ty.mono] {
        *style = inter_style(style.size, style.weight).lh(style.line_height);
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
    DARK.store(match s.cfg_snapshot.theme.as_str() { "light" => false, "windows" => cx.system_dark(), _ => true }, Ordering::Relaxed);
    s.fade_toast();
    let k = zinc_kit();
    let inner = match s.setup_page {
        Some(page) => pages::setup(s, page, &k),
        None => row().w_full().fill(bg_void()).child(pages::menu(s)).child(col().grow(1.).shrink().min_w(0.).h_full().child(match s.tab {
            ActiveTab::Home => pages::home(s, &k),
            ActiveTab::Activity => pages::activity_page(s, &k),
            ActiveTab::Notes => pages::notes_page(s, &k),
            ActiveTab::Shortcuts => pages::shortcuts_page(s, &k),
            ActiveTab::Learn => pages::learn(s),
            ActiveTab::Settings => settings::page(s, &k),
        })),
    };
    let toast = s.toast.as_ref().map(|words| row().w_full().justify_center().px(40.)
        .child(row().px(18.).py(11.).radius(13.).fill(text_primary()).child(parts::say(words.clone(), 13.5, 540., bg_void()).wrap().shrink().min_w(0.)))
        .pin(Some(0.), None, Some(0.), Some(22.)));
    col().w_full().h_full().fill(bg_void())
        .child(build_custom_titlebar(s))
        .child(inner.grow(1.0).shrink().min_h(0.0))
        .children(toast)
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
    } else if let Some(ref cli_boot) = s.cli_startup {
        row()
            .px(8.0)
            .py(2.0)
            .radius(5.0)
            .fill(bg_elevated())
            .border(1.0, border_strong())
            .child(
                text(format!("First-time startup · {cli_boot}"))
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

fn provider_button(s: &CompanionState, p: &ProviderStatus, k: &Kit, prefix: &str) -> El {
    let kind = p.kind.clone();
    if kind.is_byok() {
        let pk = kind.clone();
        return Button::new("Configure API")
            .variant(ButtonVariant::Neutral)
            .on_press(move |s: &mut CompanionState| {
                let id = s.cfg_snapshot.account_id(&pk);
                s.choose_account(pk.clone(), id);
                s.settings_page = settings::AI;
            })
            .build(k)
            .key(format!("{prefix}-{}", p.id));
    }
    let installed = p.installed;
    let is_signed_in = p.signed_in == Some(true);
    let verb = if s.connecting.as_ref() == Some(&kind) {
        if s.logging_out { "Signing out…" } else if installed { "Signing in…" } else { "Installing…" }
    } else if is_signed_in {
        "Signed in"
    } else if installed {
        "Sign in"
    } else if crate::dependencies::package(&kind).is_some() {
        "Install"
    } else {
        "Setup guide"
    };
    let label = if prefix == "welcome" {
        format!("{verb}  ·  {}", kind.short_name())
    } else {
        verb.to_string()
    };
    Button::new(label)
        .variant(if is_signed_in { ButtonVariant::GhostMuted } else { ButtonVariant::Neutral })
        .disabled(is_signed_in || s.connecting.is_some() || s.discovering_providers || s.live_status.running)
        .on_press(move |s: &mut CompanionState| s.connect_provider(kind.clone(), installed, false))
        .build(k)
        .key(format!("{prefix}-{}", p.id))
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

fn field_label(label: &str) -> El {
    text(label.to_string())
        .font(inter_style(11.5, 500.0).lh(14.0))
        .color(text_muted())
}

fn code_block(content: &str, color: Color) -> El {
    el()
        .w_full()
        .px(10.0)
        .py(8.0)
        .radius(6.0)
        .fill(bg_code())
        .border(1.0, border_subtle())
        .child(
            text(content.to_string())
                .font(inter_style(11.5, 400.0).lh(16.0))
                .color(color)
                .wrap(),
        )
}

const LOOK_SAMPLE: &str = "# Your answers look like this\n- **Short** points, one per line\n- The **important words** stand out\n- It goes away by itself, or press Esc";

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

fn self_mic_matches(configured: &Option<String>, candidate: Option<&str>) -> bool {
    match (configured.as_deref().map(str::trim).filter(|s| !s.is_empty()), candidate) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Inline BYOK API Key + Base URL override + live "Test API" card rendered right inside
/// the OpenAI / Anthropic / Gemini provider area in Settings → Model.
fn build_byok_config_section(s: &CompanionState, k: &Kit) -> El {
    let (key_label, key_placeholder, url_placeholder, key_edit, url_edit, kind) =
        match s.cfg_snapshot.provider {
            ProviderKind::OpenAiByok => (
                "OpenAI API Key",
                "sk-...",
                "https://api.openai.com/v1 (optional proxy/compatible endpoint)",
                &s.openai_key_edit,
                &s.openai_url_edit,
                ProviderKind::OpenAiByok,
            ),
            ProviderKind::AnthropicByok => (
                "Anthropic API Key",
                "sk-ant-...",
                "https://api.anthropic.com (optional proxy/gateway URL)",
                &s.anthropic_key_edit,
                &s.anthropic_url_edit,
                ProviderKind::AnthropicByok,
            ),
            _ => (
                "Gemini API Key",
                "AIza...",
                "https://generativelanguage.googleapis.com (optional URL override)",
                &s.gemini_key_edit,
                &s.gemini_url_edit,
                ProviderKind::GeminiByok,
            ),
        };

    let key_input = match kind {
        ProviderKind::OpenAiByok => TextInput::new(key_edit)
            .secure()
            .width(None)
            .placeholder(key_placeholder)
            .on_edit(|s: &mut CompanionState| &mut s.openai_key_edit)
            .on_blur(|s: &mut CompanionState, _| s.commit_config(true))
            .build(k)
            .label(key_label),
        ProviderKind::AnthropicByok => TextInput::new(key_edit)
            .secure()
            .width(None)
            .placeholder(key_placeholder)
            .on_edit(|s: &mut CompanionState| &mut s.anthropic_key_edit)
            .on_blur(|s: &mut CompanionState, _| s.commit_config(true))
            .build(k)
            .label(key_label),
        _ => TextInput::new(key_edit)
            .secure()
            .width(None)
            .placeholder(key_placeholder)
            .on_edit(|s: &mut CompanionState| &mut s.gemini_key_edit)
            .on_blur(|s: &mut CompanionState, _| s.commit_config(true))
            .build(k)
            .label(key_label),
    };

    let url_input = match kind {
        ProviderKind::OpenAiByok => TextInput::new(url_edit)
            .width(None)
            .placeholder(url_placeholder)
            .on_edit(|s: &mut CompanionState| &mut s.openai_url_edit)
            .on_blur(|s: &mut CompanionState, _| s.commit_config(true))
            .build(k)
            .label("Base URL override"),
        ProviderKind::AnthropicByok => TextInput::new(url_edit)
            .width(None)
            .placeholder(url_placeholder)
            .on_edit(|s: &mut CompanionState| &mut s.anthropic_url_edit)
            .on_blur(|s: &mut CompanionState, _| s.commit_config(true))
            .build(k)
            .label("Base URL override"),
        _ => TextInput::new(url_edit)
            .width(None)
            .placeholder(url_placeholder)
            .on_edit(|s: &mut CompanionState| &mut s.gemini_url_edit)
            .on_blur(|s: &mut CompanionState, _| s.commit_config(true))
            .build(k)
            .label("Base URL override"),
    };

    let status_el = if let Some((ok, ref msg)) = s.byok_test_status {
        text(msg.clone())
            .font(inter_style(11.5, 500.0).lh(15.0))
            .color(if ok { good() } else { bad() })
            .truncate()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
    } else {
        field_label("They are saved by themselves.")
    };

    col()
        .w_full()
        .mt(4.0)
        .px(12.0)
        .py(12.0)
        .gap(10.0)
        .radius(8.0)
        .fill(bg_code())
        .border(1.0, border_subtle())
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(4.0)
                        .child(field_label(key_label))
                        .child(key_input),
                )
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(4.0)
                        .child(field_label("Address, only if you use another one"))
                        .child(url_input),
                ),
        )
        .child(if kind == ProviderKind::OpenAiByok {
            let mut presets = row().w_full().flex_wrap().gap(6.0).items_center();
            presets = presets.child(field_label("Presets:"));
            for (label, url) in [
                ("OpenAI", ""),
                ("OpenRouter", "https://openrouter.ai/api/v1"),
                ("Ollama (Local)", "http://127.0.0.1:11434/v1"),
                ("LM Studio (Local)", "http://127.0.0.1:1234/v1"),
            ] {
                let active = s.openai_url_edit.text.trim().eq_ignore_ascii_case(url);
                let target_url = url.to_string();
                presets = presets.child(
                    row()
                        .key(format!("byok-preset-{label}"))
                        .px(8.0)
                        .py(4.0)
                        .radius(5.0)
                        .fill(if active { bg_hover() } else { bg_elevated() })
                        .border(1.0, if active { text_primary().alpha(0.55) } else { border_subtle() })
                        .hover(bg_hover())
                        .on_press(move |s: &mut CompanionState| {
                            s.openai_url_edit = TextEdit::new(&target_url);
                            s.commit_config(true);
                        })
                        .child(
                            text(label)
                                .font(inter_style(11.0, if active { 600.0 } else { 400.0 }).lh(14.0))
                                .color(if active { text_primary() } else { text_muted() }),
                        ),
                );
            }
            presets
        } else {
            row()
        })
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    Button::new(if s.byok_testing { "Testing…" } else { "Test API" })
                        .disabled(s.byok_testing)
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut CompanionState| s.test_current_byok())
                        .build(k)
                        .key("btn-test-byok"),
                )
                .child(status_el),
        )
}

/// Captures a live key chord when interactive shortcut recording is active.
fn handle_key_capture(s: &mut CompanionState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if !s.recording_hotkey {
        return false;
    }
    if ev.key == Key::Escape {
        s.recording_hotkey = false;
        s.hotkey_error = None;
        s.toast = Some("Shortcut recording cancelled".into());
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
        s.hotkey_error = Some("Use Ctrl, Alt, or Shift + Space, letter, digit, or F1–F11".into());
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
        s.hotkey_error = Some("Hold at least one modifier (Ctrl, Alt, or Shift) with the key".into());
        return true;
    }
    parts.push(key_name);
    let chord = parts.join("+");
    s.apply_recorded_hotkey(chord);
    true
}

/// Where the app lives while its window is closed.
const TRAY: &str = if cfg!(target_os = "macos") { "menu bar" } else { "tray" };

/// Handles closes that come from the system, such as Alt+F4, Cmd+W or the taskbar's Close window.
fn handle_close_request(s: &mut CompanionState, _tx: &mut Tx) -> CloseResponse {
    if s.hide_to_tray(crate::notch::tray_ready()) {
        CloseResponse::Defer
    } else {
        CloseResponse::Close
    }
}

/// Applies the executable's embedded BUA PNG icon (`buadive.ico` resource #1) to our Win32 window
/// so the Windows taskbar and Alt-Tab switcher show the crisp BUA Dive logo instead of a generic exe icon.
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
    let spec = AppSpec::<CompanionState> {
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new(
            parts::NAME,
            (1140.0, 720.0),
            CompanionState::preview_demo,
            view,
        )
    };

    let app = App::new(spec)
        .color_scheme(ColorScheme::Dark)
        .titlebar(Titlebar::new(34.0).controls(false))
        .on_key_capture(handle_key_capture)
        .on_close_request(handle_close_request);
    let handle = app.handle();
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
            #[cfg(target_os = "macos")]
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
                    updates.update(|s, _| s.check_updates());
                    tokio::time::sleep(Duration::from_secs(6 * 60 * 60)).await;
                }
            });
            // Reconcile external CLI sign-ins as well as browser callbacks after the login terminal exits.
            let auth_handle = ready_handle.clone();
            let auth_deps = Arc::clone(&ready_deps);
            ready_deps.runtime.spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    let kind = ProviderKind::Antigravity;
                    let cfg = auth_deps.config.read().clone();
                    if cfg.provider != kind || auth_deps.harness.status().running { continue; }
                    let id = cfg.account_id(&kind);
                    let fresh = buadive_providers::discovery::discover_provider(kind.clone(), false).await;
                    if fresh.signed_in.is_none() { continue; }
                    auth_handle.update(move |s, _| {
                        if s.connecting.is_some() || s.live_status.running || s.cfg_snapshot.provider != kind
                            || s.cfg_snapshot.account_id(&kind) != id { return; }
                        let Some(old) = s.providers.iter_mut().find(|p| p.kind == kind) else { return };
                        if old.signed_in == fresh.signed_in && old.account_email == fresh.account_email {return;}
                        *old = fresh;
                        s.connection_note = None;
                        s.reset_session();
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
                let quick = probe_all_providers(false).await;
                probe_handle.update(move |s, _| {
                    if s.discovery_version != 0 { return; }
                    s.providers = quick;
                    s.discovering_providers = false;
                });
                let live = probe_all_providers(true).await;
                probe_handle.update(move |s, _| {
                    if s.discovery_version != 0 { return; }
                    s.providers = live;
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
            pulse_rt.spawn(async move {
                let mut was_active = false;
                let mut was_running = false;
                let mut beat = 0u32;
                let mut voice_state = None;
                let mut notes_seen = None;
                let mut notch_hidden = pulse_deps.config.read().hide_notch;
                loop {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    // The face on Home blinks now and then.
                    beat = (beat + 1) % 43;
                    if beat <= 1 { pulse_handle.update(move |s, _| if s.tab == ActiveTab::Home { s.p.blink = beat == 0; }); }
                    if pulse_deps.quit_signal.load(Ordering::SeqCst) {
                        pulse_handle.quit();
                        break;
                    }
                    let running = pulse_deps.harness.status().running;
                    let listening = pulse_deps.voice.is_listening();
                    let open_req = pulse_deps
                        .open_companion_signal
                        .swap(false, Ordering::SeqCst)
                        | pulse_deps.instance.open_requested();

                    if open_req { pulse_handle.open(); }
                    if OPEN_NOTES.swap(false, Ordering::SeqCst) { pulse_handle.update(|s, _| s.tab = ActiveTab::Notes); }
                    let notes = buadive_core::kept::version();
                    if notes_seen.replace(notes) != Some(notes) {
                        pulse_handle.update(|s, _| s.p.notes = buadive_core::kept::list());
                    }
                    if (running || listening) && !was_active { crate::notch::wake(); }
                    let pulse_voice = pulse_deps.voice.ui_state();
                    let next = (pulse_voice.ready, pulse_voice.last_error.clone());
                    let voice_changed = voice_state.as_ref() != Some(&next);
                    voice_state = Some(next);
                    // Voice can change this setting. Without this, the next save here would undo it.
                    let hidden = pulse_deps.config.read().hide_notch;
                    if std::mem::replace(&mut notch_hidden, hidden) != hidden {
                        pulse_handle.update(move |s, _| s.cfg_snapshot.hide_notch = hidden);
                    }
                    if running || listening || was_active || open_req || voice_changed {
                        let pulse_deps_status = pulse_deps.harness.status();
                        pulse_handle.update(move |s, _| {
                            s.live_status = pulse_deps_status;
                            s.voice_ui = pulse_voice;
                            s.p.watching |= running;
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
        };
        self.p.tasks = vec![
            task(1, 0, "Open my morning pages", true, 6200, "Your mail and your calendar are open.", &morning),
            task(2, 1, "Find the best price for wireless headphones and compare three shops", true, 48_000, "Model B is the best buy: $199, with the longest battery.", &report),
            task(3, 26, "Send the weekly report to Sam", false, 9100, "You said no before it was sent.", &report),
            task(4, 75, "Tell me what is in my Downloads folder", true, 11_000, "55 files. Most are pictures.", &morning[..1]),
        ];
        self.p.shortcuts = vec![
            Shortcut { name: "Morning pages".into(), goal: "Open my morning pages".into(), steps: morning.clone(), plan: None, last_day: String::new(), took_ms: 6200 },
            Shortcut { name: "Weekly report".into(), goal: "Send the weekly report to Sam".into(), steps: report.clone(), plan: Some(Plan { hour: 16, minute: 0, days: 1 << 4 }), last_day: String::new(), took_ms: 21_000 },
            Shortcut { name: "Start work".into(), goal: "Open my work apps".into(), steps: morning, plan: Some(Plan { hour: 9, minute: 0, days: WORKDAYS }), last_day: String::new(), took_ms: 4100 },
        ];
        self.voice_ui.listening = false;
        let screen = screen.strip_suffix("-light").map_or(screen, |name| { self.cfg_snapshot.theme = "light".into(); name });
        match screen {
            "activity" => self.tab = ActiveTab::Activity,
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
            "listening" => { self.voice_ui.listening = true; self.voice_ui.rms_level = 0.05; self.voice_ui.partial_transcript = "find the best price for".into(); }
            "running" | "finished" => {
                self.p.watching = true;
                self.p.now = self.p.tasks.first().cloned();
                self.live_status.running = screen == "running";
                self.live_status.goal = "Open my morning pages".into();
                self.live_status.tool_text = "Opening the calendar".into();
            }
            "welcome" => self.setup_page = Some(0),
            "setup-ai" => self.setup_page = Some(1),
            "setup-voice" => { self.setup_page = Some(2); self.voice_ui.listening = true; self.voice_ui.rms_level = 0.05; }
            "setup-download" => { self.setup_page = Some(2); self.speech_installed = false; self.voice_ui.ready = false; self.voice_ui.backend_label.clear(); }
            "setup-careful" => self.setup_page = Some(3),
            "setup-ready" => self.setup_page = Some(4),
            "find-setting" => { self.tab = ActiveTab::Settings; self.p.settings_find = TextEdit::new("mouse"); }
            "add-account" => { self.tab = ActiveTab::Settings; self.settings_page = settings::AI; self.p.more = true; self.adding_account = Some(ProviderKind::Codex); }
            name => if let Some(at) = ["look", "voice", "ai", "control", "privacy", "start"].iter().position(|n| *n == name) {
                self.tab = ActiveTab::Settings;
                self.settings_page = at;
            },
        }
    }
}

/// Renders the Rune UI headlessly to a PNG file (zero display required!) so we can visually inspect it.
pub fn render_headless_snap(out_path: &str, screen: &str) -> anyhow::Result<()> {
    use rune::render::cpu_boot::{CpuPainter, Scene, Target};

    let mut state = CompanionState::preview_demo();
    state.show_example(screen);
    let w_pt = 1180.0f32;
    // Long pages are shown whole.
    let h_pt = if matches!(screen.trim_end_matches("-light"), "look" | "voice" | "ai" | "add-account" | "home" | "learn") { 1500.0f32 } else { 740.0 };
    let scale = 1.5f32;
    let mut rt = rune::Runtime::new(state, view, (w_pt, h_pt), rune::Env::new(true, scale));
    for font_bytes in rune_theme_opencode::FONTS {
        rt.add_font(font_bytes.to_vec());
    }
    rt.set_font_families(
        rune_theme_opencode::FAMILIES.0,
        rune_theme_opencode::FAMILIES.1,
    );
    rt.frame(0.0);
    rt.frame(0.1);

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
        .srgb_blend(core.srgb_blend());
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
            "BUA Dive test",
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
}
