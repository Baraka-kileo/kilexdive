use crate::agenda::{self, Change, Paused};
use crate::controller::{self, ControllerDecision, EvidenceNeed};
use crate::executor::{Look, ToolExecutor};
use crate::gate::{ActionKey, DispatchCheck, ExecutionGate, GateVerdict, WindowBinding};
use crate::lens_flow::resolve_lens_selection;
use crate::parts::{Next, Tries};
use crate::prepare::SessionPreparer;
use crate::prompt::system_prompt;
use crate::proof::Proof;
use crate::task_record::{SendAuthVerdict, TaskRecord};
use crate::verify::VerificationTracker;
use anyhow::Result;
use buadive_core::{
    diagnose_provider_error, diagnose_slow_turn, AppConfig, FailureDiagnosis, RunTrace,
    SteerEvent, SteerSource, SteeringHub, TraceEvent, TraceEventKind, TraceStore,
    VerificationState,
};
use buadive_cursor::{emergency_release_all_inputs, DiveLensStore};
use buadive_providers::stream_parser::extract_checklist;
use buadive_providers::{
    extract_decision, AgentDecision, ChatImage, Need, PlannedStep, ProviderEngine, StreamParseEvent,
    StreamingActionParser, TurnDelta, TurnRequest,
};
use buadive_uia::UiSnapshot;
use parking_lot::RwLock;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Presentation state is explicit so provider text cannot change the activity indicator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Activity {
    #[default]
    Idle,
    /// Local subscription CLI (e.g. `agy acp`, `codex app-server`, `claude`) is booting for the first time.
    StartingCli,
    Reading,
    Thinking,
    Acting,
    Watching,
    Verifying,
}

pub type ConfirmHandler = dyn Fn(&crate::ask::Ask) -> Consent + Send + Sync;

#[derive(Debug, Clone, Default)]
pub struct LiveStatus {
    pub activity: Activity,
    pub output_clock: String,
    pub action_flash: Option<(Instant, Instant, String)>,
    pub running: bool,
    pub offline_retry: Option<String>,
    pub step: usize,
    pub goal: String,
    pub status_text: String,
    pub last_run_id: Option<String>,
    /// Row 2 in Dynamic Notch: live streaming / latest reasoning thought
    pub thinking_text: String,
    /// Row 3 in Dynamic Notch: latest active tool call / action summary
    pub tool_text: String,
    /// Expanded Row 3 log: recent tool calls with timings in this session
    pub tool_history: Vec<String>,
    /// Row 4 in Dynamic Notch: latest response / answer transcript from BUADive
    pub output_text: String,
    /// Timestamp when `output_text` was last updated (keeps notch gently open to read responses)
    pub output_updated_at: Option<Instant>,
    /// `output_text` only confirms something the user can already see.
    pub output_quiet: bool,
    /// The answer so far, while the model is still writing it. Not yet accepted as the reply.
    pub draft_text: String,
    /// Compact network warning badge shown in Notch & Companion when internet is degraded/offline
    pub network_badge: Option<String>,
    /// Actionable user-facing network guidance when internet health drops
    pub network_prompt: Option<String>,
    /// Checklist items done, and how many there are. (0, 0) without a checklist.
    pub steps: (usize, usize),
    /// The checklist itself, for the list in the notch.
    pub parts: Vec<crate::parts::Part>,
    /// Buttons that answer the question the last job ended with. Empty if there is none.
    pub question: Vec<String>,
    /// The last job really did what was asked. False while it runs, and after a stop, question or problem.
    pub succeeded: bool,
    /// The one thing on the screen that `output_text` is about: left, top, right, bottom.
    pub about: Option<(i32, i32, i32, i32)>,
    /// Everything the last job did can be taken back now, by saying "undo".
    pub undo: bool,
}

impl LiveStatus {
    fn show_parts(&mut self, task: &TaskRecord) {
        self.steps = task.steps();
        self.parts = task.parts();
    }

    fn publish_reply(&mut self, text: &str) {
        self.output_text = text.to_owned();
        self.output_clock = chrono::Local::now().format("%H:%M:%S").to_string();
        self.output_updated_at = Some(Instant::now());
        self.draft_text.clear();
        self.output_quiet = false;
        self.question.clear();
        self.succeeded = false;
        (self.about, self.undo) = (None, false);
    }

    pub(crate) fn begin_tool(&mut self, tool: &str, args: &serde_json::Value) {
        self.activity = match tool {
            "wait" | "watch_dom" => Activity::Watching,
            "inspect" | "screenshot" | "snippet" | "research" => Activity::Reading,
            _ => Activity::Acting,
        };
        let label = crate::executor::action_caption(tool, args);
        let now = Instant::now();
        let start = self.action_flash.as_ref()
            .filter(|(_, last, _)| last.elapsed().as_millis() < 1400)
            .map_or(now, |(start, _, _)| *start);
        self.action_flash = (self.activity == Activity::Acting).then(|| (start, now, label.clone()));
        self.tool_text = format!("{label}…");
    }
}

/// What came of the plans for one request, to know when a plan without steps means "finished".
#[derive(Debug, Default)]
struct PlanLog {
    goal: String,
    last_tool: String,
    /// Something was done, not only looked at.
    acted: bool,
    /// Plans without steps in a row.
    empty: usize,
}

impl PlanLog {
    /// New words make it another request.
    fn about(&mut self, goal: &str) {
        if self.goal != goal {
            *self = Self { goal: goal.to_owned(), ..Self::default() };
        }
    }

    fn worked(&mut self, goal: &str, tool: &str) {
        self.about(goal);
        self.last_tool = tool.to_owned();
        self.acted |= is_mutating_desktop_tool(tool) && !matches!(tool, "screenshot" | "watch_dom" | "camera");
        self.empty = 0;
    }

    fn failed(&mut self, goal: &str) {
        *self = Self { goal: goal.to_owned(), ..Self::default() };
    }

    fn planned_nothing(&mut self, goal: &str) {
        self.about(goal);
        self.empty += 1;
    }

    /// The model has nothing left to do and only forgot to say so.
    fn is_finished(&self, goal: &str, task: &TaskRecord) -> bool {
        self.goal == goal
            && self.acted
            && self.empty > 0
            && task.open_items().is_empty()
            && (self.pointed_out() || self.empty > 1)
    }

    /// Notes that point something out are the whole answer.
    fn pointed_out(&self) -> bool {
        matches!(self.last_tool.as_str(), "note" | "draw" | "annotate_screen" | "highlight")
    }

    /// The model saw the finished sentence and found nothing to do in it, often because it was misheard.
    fn is_meaningless(&self, goal: &str, task: &TaskRecord) -> bool {
        self.goal == goal && self.empty > 0 && task.completed_effects.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct SessionTurn {
    pub goal: String,
    pub summary: String,
}

/// Watermarked summary generated asynchronously in the background before context rollover
/// so rotating to a fresh session swaps in compressed history + verbatim delta turns with 0ms stall.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompactedMemory {
    pub summary: String,
    pub covered_turns: usize,
    pub covered_actions: usize,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone)]
pub struct AgentRunOutcome {
    pub run_id: String,
    pub latest_input: SteerEvent,
    pub used_provider: bool,
    pub provider_turns_in_session: usize,
    pub model_signature: String,
    pub model_label: String,
    pub history: Vec<SessionTurn>,
    pub total_history_turns: usize,
    pub compacted: Option<CompactedMemory>,
    pub recent_actions: Vec<String>,
    pub success: bool,
    pub summary: String,
    pub steps_taken: usize,
    pending_tasks: Vec<Paused>,
    cancel_epoch: u64,
    /// The user pressed or said Stop. Only "continue" picks this job up again.
    stopped: bool,
    pub task_record: Option<TaskRecord>,
    pub total_ms: u64,
}

/// The answer to "may I do this?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    Yes,
    No,
    /// They were still talking about the job, so the new words come first.
    Talking,
}

/// What ended the wait for something only the user can do.
enum UsersTurn {
    Said(SteerEvent),
    ScreenChanged(Box<UiSnapshot>),
    /// Stopped, or nothing happened for a long time.
    Nothing,
}

#[derive(Clone)]
pub struct AgentHarness {
    pub providers: ProviderEngine,
    pub executor: ToolExecutor,
    pub traces: TraceStore,
    pub hub: SteeringHub,
    pub live_status: Arc<RwLock<LiveStatus>>,
    pub dom_watch_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub preparer: SessionPreparer,
    pub verifier: VerificationTracker,
    pub lens: DiveLensStore,
    pub context_sync: Option<Arc<dyn Fn(&str, Vec<String>) + Send + Sync>>,
    /// Which of the words that were heard are meant for the app.
    ear: Arc<parking_lot::Mutex<Vec<Judged>>>,
    settings: Arc<parking_lot::Mutex<Option<AppConfig>>>,
    /// What the last answer was about.
    named: Arc<parking_lot::Mutex<Vec<String>>>,
    /// Optional native confirmation hook for consequential actions (e.g. un-bypassable Win32 Confirm dialog).
    pub confirm_handler: Option<Arc<ConfirmHandler>>,
}

impl AgentHarness {
    pub fn new(
        providers: ProviderEngine,
        executor: ToolExecutor,
        traces: TraceStore,
        hub: SteeringHub,
    ) -> Self {
        Self {
            providers,
            executor,
            traces,
            hub,
            live_status: Arc::new(RwLock::new(LiveStatus::default())),
            dom_watch_flag: None,
            preparer: SessionPreparer::new(),
            verifier: VerificationTracker::new(),
            lens: DiveLensStore::new(),
            context_sync: None,
            ear: Default::default(),
            settings: Default::default(),
            named: Default::default(),
            confirm_handler: None,
        }
    }

    pub fn with_confirm_handler<F>(mut self, f: F) -> Self
    where
        F: Fn(&crate::ask::Ask) -> Consent + Send + Sync + 'static,
    {
        self.confirm_handler = Some(Arc::new(f));
        self
    }

    pub fn with_dom_watch_flag(mut self, flag: Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.dom_watch_flag = Some(flag);
        self
    }

    pub fn with_lens_store(mut self, lens: DiveLensStore) -> Self {
        self.lens = lens;
        self
    }

    pub fn with_context_sync<F>(mut self, f: F) -> Self
    where
        F: Fn(&str, Vec<String>) + Send + Sync + 'static,
    {
        self.context_sync = Some(Arc::new(f));
        self
    }

    /// Concurrently prepares foreground UIA snapshot, network health, and coalesced provider
    /// readiness on mic activation or filler speech ("Uh, can you...") with zero planning turns.
    pub async fn prepare_for_activation(&self, cfg: &AppConfig) {
        let account = cfg.account_id(&cfg.provider);
        let providers = self.providers.for_account(account);
        let ctx = self
            .preparer
            .prepare_concurrent(
                &self.executor.uia,
                &providers,
                cfg,
                &self.hub,
                false,
                ready_reply,
            )
            .await;
        {
            let mut st = self.live_status.write();
            st.network_badge = ctx.network.notch_badge();
            st.network_prompt = ctx.network.user_prompt();
        }
        if let Some(ref snap) = ctx.snapshot {
            self.record_snapshot_visit(snap);
        }
        // The user is speaking now, and starting a conversation later would cost them over a second.
        // Only Claude's program holds one conversation that can be checked. The others start theirs
        // after a first check, so that no unused ones pile up.
        let is_claude = matches!(cfg.provider, buadive_core::ProviderKind::Claude);
        let spare = async {
            if is_claude || matches!(ctx.readiness, Ok((_, false))) {
                let prompt = build_turn_system_prompt(cfg, &cfg.model, cfg.reasoning_effort);
                let _ = providers.keep_spare(cfg.provider.clone(), &cfg.model, cfg.reasoning_effort, &prompt).await;
            }
        };
        tokio::join!(spare, providers.quick.warm(cfg));
    }

    /// Probes internet reachability/RTT and updates (or clears) the live network status badge
    /// & actionable prompt in both Dynamic Notch and Companion App.
    pub async fn refresh_network_status(
        &self,
        cfg: &AppConfig,
        force: bool,
    ) -> buadive_core::NetworkSnapshot {
        let account = cfg.account_id(&cfg.provider);
        let providers = self.providers.for_account(account);
        let snap = if cfg.network_health_monitoring {
            providers.network_monitor().probe(force).await
        } else {
            providers.network_monitor().snapshot()
        };
        let mut st = self.live_status.write();
        if cfg.network_health_monitoring {
            st.network_badge = snap.notch_badge();
            st.network_prompt = snap.user_prompt();
        } else {
            st.network_badge = None;
            st.network_prompt = None;
        }
        snap
    }

    pub fn status(&self) -> LiveStatus {
        self.live_status.read().clone()
    }

    pub fn set_status_text(&self, text: impl Into<String>) {
        self.live_status.write().status_text = text.into();
    }

    async fn retry_offline(&self, attempt: u8, run_id: &str, step: usize) {
        let label = format!("Trying again, {attempt} of 3");
        {
            let mut st = self.live_status.write();
            st.network_prompt = Some(label.clone());
            st.offline_retry = Some(label.clone());
            st.status_text = label.clone();
            st.thinking_text = label.clone();
        }
        self.traces.push_event(run_id, TraceEvent::new(
            step, TraceEventKind::StatusUpdate, "Offline retry", &label,
        ));
        tokio::select! {
            _ = self.hub.cancelled() => {}
            _ = tokio::time::sleep(Duration::from_secs(1 << (attempt - 1))) => {}
        }
        let mut st = self.live_status.write();
        st.offline_retry = None;
        st.network_prompt = None;
    }

    /// Run a desktop task with live speech and UIA steering.
    pub async fn run_task(
        &self,
        initial_goal: impl Into<String>,
        cfg: AppConfig,
        pinned_hwnd: Option<isize>,
    ) -> Result<AgentRunOutcome> {
        let mut events = self.hub.subscribe();
        let text = initial_goal.into();
        let initial = SteerEvent::text_final(&text, text.split_whitespace().count());
        self.run_with_events(initial, cfg, pinned_hwnd, None, &mut events).await
    }

    pub async fn run_with_events(
        &self, mut input: SteerEvent, cfg: AppConfig, pinned_hwnd: Option<isize>,
        resume: Option<&AgentRunOutcome>, steer_rx: &mut tokio::sync::broadcast::Receiver<SteerEvent>,
    ) -> Result<AgentRunOutcome> {
        let started = Instant::now();
        input.text = input.text.trim().to_string();
        let mut marks;
        {
            let mut status = self.live_status.write();
            anyhow::ensure!(!status.running, "Another task is already active");
            marks = crate::marks::Marks::default();
            self.hub.reset_for_run();
            status.running = true;
            status.activity = Activity::Reading;
            status.output_text.clear();
            status.draft_text.clear();
            status.output_clock.clear();
            status.action_flash = None;
            status.output_updated_at = None;
            status.steps = (0, 0);
            status.parts.clear();
            status.question.clear();
            status.succeeded = false;
            (status.about, status.undo) = (None, false);
            crate::undo::new_job();
        }
        // RAII guard guarantees `live_status.running` ALWAYS resets to `false` on ANY early return,
        // error, cancel, or unwind — the Notch Stop button and runner can NEVER get stuck!
        struct RunActiveGuard {
            live_status: Arc<RwLock<LiveStatus>>,
            dom_watch_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
            cursor: Option<buadive_cursor::CursorAnimator>,
        }
        impl Drop for RunActiveGuard {
            fn drop(&mut self) {
                if let Some(ref c) = self.cursor {
                    c.working(false);
                }
                let mut st = self.live_status.write();
                st.running = false;
                st.draft_text.clear();
                st.offline_retry = None;
                st.activity = Activity::Idle;
                if let Some(ref flag) = self.dom_watch_flag {
                    flag.store(false, std::sync::atomic::Ordering::SeqCst);
                }
            }
        }
        *self.settings.lock() = Some(cfg.clone());
        let _marks = crate::pointing::NoMarksLeft;
        let _run_guard = RunActiveGuard {
            live_status: Arc::clone(&self.live_status),
            dom_watch_flag: self.dom_watch_flag.clone(),
            cursor: self.executor.cursor.clone().filter(|_| cfg.animate_cursor),
        };
        if let Some(ref c) = _run_guard.cursor {
            c.working(true);
        }
        if let Some(ref flag) = self.dom_watch_flag {
            flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
        }

        let (run_id, offset) = resume.and_then(|prior| {
            let id = &prior.run_id;
            self.traces.resume(id, &input.text).map(|step| {
                self.traces.update_model_info(id, cfg.provider.id(), &cfg.model, cfg.reasoning_effort.as_str());
                (id.to_string(), step)
            })
        }).unwrap_or_else(|| (self.traces.start_run(RunTrace::new(
            &input.text, cfg.provider.id(), &cfg.model, cfg.reasoning_effort.as_str(),
        )), 0));

        {
            let mut st = self.live_status.write();
            st.running = true;
            st.step = 0;
            st.goal = input.text.clone();
            st.status_text = format!("Starting: {}", input.text);
            st.thinking_text.clear();
            st.tool_text.clear();
            st.last_run_id = Some(run_id.clone());
        }

        let continuation = resume.filter(|prev| prev.run_id == run_id && input.extends(&prev.latest_input));
        let event = if continuation.is_some() {
            TraceEvent::new(offset, TraceEventKind::WordSteer,
                format!("Live continuation ({} words)", input.word_count), format!("Full: \"{}\"", input.text))
        } else {
            TraceEvent::new(offset, TraceEventKind::RunStarted,
                format!("Started ({} · {})", cfg.provider.short_name(), cfg.model), format!("Goal: {}", input.text))
        };
        self.traces.push_event(&run_id, event);

        // Capture initial foreground (or pinned sandbox) UIA DOM (reusing fresh SessionPreparer cache!)
        // Race against `hub.cancelled()` so pressing Stop during a heavy browser UIA scan aborts in <1ms!
        let mut last_snap: Option<UiSnapshot> = match pinned_hwnd {
            None if crate::local::early_launch(&input, Some(&self.executor.apps)).is_some() => {
                self.preparer.fresh_snapshot(Duration::from_millis(350))
            }
            Some(hwnd) => {
                let _ = self.executor.focus_hwnd(hwnd);
                tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => None,
                    snap = async {
                        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                        self.executor.uia.snapshot_window(hwnd, 90).await.ok()
                    } => snap,
                }
            }
            None => match self.preparer.fresh_snapshot(Duration::from_millis(350)) {
                Some(cached) => Some(cached),
                None => tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => None,
                    snap = self.executor.uia.snapshot_foreground(90) => snap.ok(),
                },
            },
        };

        let mut mouse_note = String::new();
        if pinned_hwnd.is_none() && continuation.is_none() && let Some(snap) = &last_snap {
            if buadive_uia::is_self_window(&snap.window) {
                // Our own window is never what a request is about.
                let theirs = window_in_use(&snap.open_windows, buadive_cursor::cursor_pos());
                if theirs.is_some_and(|w| self.executor.focus_hwnd(w.hwnd).is_ok()) {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    last_snap = tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => None,
                        snap = self.executor.uia.snapshot_foreground(90) => snap.ok(),
                    };
                }
            } else {
                let under = window_under(&snap.open_windows, buadive_cursor::cursor_pos());
                if let Some(w) = under.filter(|w| w.hwnd != snap.window.hwnd && !cfg.is_app_excluded(&w.process_name, &w.title)) {
                    let title: String = w.title.chars().take(60).collect();
                    mouse_note = format!("[MOUSE]: The user's mouse is on another window, \"{title}\". \"This\" or \"here\" may mean that one.\n");
                }
            }
        }

        // Structured TaskRecord preserving constraints, target bindings, pending draft slots,
        // and recent canvas shape geometry across consecutive turns in the same session!
        let stopped = resume.is_some_and(|p| p.stopped);
        let continues = agenda::is_continue(&input.text) && !crate::rest::has_left();
        let mut new_job = continuation.is_none() && !continues;
        if new_job { crate::opening::new_job(); }
        crate::opening::heard(&input.text, false);
        let mut task_record = match resume.filter(|_| !stopped || continues).and_then(|p| p.task_record.clone()) {
            Some(mut prev_rec) if resume.is_some_and(|p| p.run_id == run_id) => {
                if !stopped && prev_rec.try_fill_pending_draft(&input) {
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            offset,
                            TraceEventKind::LocalDecision,
                            "Filled pending draft slot",
                            prev_rec.status_report(),
                        ),
                    );
                    prev_rec.remember_words(&input);
                    new_job = false;
                } else {
                    // Earlier sentences still count when the last answer asked for more, when the user
                    // says "continue", and for the rest of the same sentence. Otherwise a new job begins.
                    let answers_a_question = resume.is_some_and(|p| !p.success) && !agenda::starts_new_job(&input);
                    if continuation.is_none() && !answers_a_question && !continues {
                        prev_rec.start_job(&input);
                    } else {
                        new_job = false;
                        // "Close it" after a question is a request of its own, not a yes to the open parts.
                        if continues {
                            prev_rec.set_open_items_aside(false);
                        } else if continuation.is_none() && agenda::actions_named(&input.text).is_some_and(|n| n > 0) {
                            prev_rec.set_open_items_aside(true);
                        }
                    }
                    prev_rec.ingest_utterance(&input);
                }
                prev_rec
            }
            Some(prev_rec) => {
                let mut fresh = TaskRecord::from_utterance(&input);
                if last_snap.as_ref().is_some_and(is_canvas_app_snap) {
                    fresh.canvas_shapes = prev_rec.canvas_shapes;
                }
                fresh
            }
            _ => TaskRecord::from_utterance(&input),
        };
        // Notes about the last job would only be in the way of another one.
        if new_job {
            buadive_cursor::clear_marks();
        }
        // "Continue" means the last job, so that request becomes the goal again.
        let resumed_goal = resume
            .filter(|p| p.run_id == run_id && continuation.is_none() && continues)
            .and_then(|p| goal_to_continue(&task_record.whole_request().unwrap_or_else(|| p.latest_input.text.clone())));
        if let Some(goal) = &resumed_goal {
            input.text = goal.clone();
            input.word_count = goal.split_whitespace().count();
            task_record.goal = goal.clone();
            self.traces.update_goal(&run_id, goal.as_str());
            self.live_status.write().goal = goal.clone();
        }
        let mut active_canvas_tool = String::from("Shape");
        let mut last_canvas_click_xy: Option<(i32, i32)> = None;
        let mut last_hotkey_was_select_all = false;
        if let Some(onset) = input.speech_onset_ms {
            self.traces.update_metrics(&run_id, |m| {
                m.speech_onset_ms = Some(onset);
                if input.is_final {
                    m.final_transcript_ms = Some(started.elapsed().as_millis() as u64);
                } else {
                    m.first_intent_ms = Some(started.elapsed().as_millis() as u64);
                }
            });
        }
        let mut exec_gate = ExecutionGate::new();
        if last_snap.is_some() {
            exec_gate.note_dom_refreshed();
        }
        let mut first_dispatch_recorded = false;
        let mut first_effect_recorded = false;
        let mut exec_total_ms = 0u64;
        let mut verify_total_ms = 0u64;
        let mut model_calls_count = 0usize;
        let mut model_executed_actions = 0usize;
        let mut unexecuted_done_rejects = 0usize;
        let mut done_guard = DoneGuard::default();
        let mut plan_log = PlanLog::default();
        let mut missing_visual_checks = 0usize;
        let mut saw_visual_on_last_turn: bool;
        let mut local_actions_count = 0usize;
        let mut streamed_actions_count = 0usize;
        let mut screenshot_bytes_total = 0u64;
        let mut started_before_speech_end = false;
        let mut verification_state = VerificationState::Executed;
        let mut active_lens_prompt: Option<String> = None;
        let mut pending_images: Vec<ChatImage> = Vec::new();

        // Resolve any active Dive Lens visual selection ONCE (ShowMe / AssistMe / DoIt)
        if let Some(sel) = self.lens.current() {
            let resolved = resolve_lens_selection(&self.executor.uia, &sel).await;
            self.traces.push_event(
                &run_id,
                TraceEvent::new(
                    offset,
                    TraceEventKind::LensSelection,
                    format!("Dive Lens ({:?})", sel.mode),
                    &resolved.prompt_block,
                ),
            );
            active_lens_prompt = Some(resolved.prompt_block);
            if let Some(crop) = resolved.crop_image {
                screenshot_bytes_total += crop.base64_data.len() as u64;
                pending_images.push(crop);
            }
        }

        if let Some(ref snap) = last_snap {
            self.record_snapshot_visit(snap);
            self.traces.push_event(
                &run_id,
                TraceEvent::new(
                    offset,
                    TraceEventKind::DomSnapshot,
                    format!("Initial UIA DOM ({} nodes)", snap.nodes.len()),
                    snap.to_compact_prompt(90),
                )
                .with_duration(snap.captured_ms),
            );
        }
        let mut verification_frame = false;
        let mut parse_failures = 0;
        let mut provider_blocked = false;
        let mut reminded_renderer = false;
        let mut last_action_report = String::new();
        let mut lesson_lost = 0;
        // A shortcut that no longer fitted the screen, and the words it was started with.
        let mut repairs: Option<(String, String)> = None;
        let mut last_tool_sig = String::new();
        let mut repeat_count = 0usize;
        let mut recovery_note = mouse_note;
        let mut needs_visual_verify = false;
        let mut verify_passes = 0usize;
        const MAX_VISUAL_VERIFY_PASSES: usize = 2;
        let mut final_success = false;
        let mut final_quiet = false;
        let mut final_summary = String::new();
        let mut steps_taken = 0usize;
        let mut committed_prefix = resumed_goal.clone().unwrap_or_default();
        // The unfinished sentence we already waited for, so each one is held only once.
        let mut held_for = String::new();
        // How many parts of the sentence being spoken need no request any more.
        let mut answered = 0usize;
        // The user went on with their question, so the answer to its first half must go.
        let mut question_goes_on = false;

        let account = cfg.account_id(&cfg.provider);
        let providers = self.providers.for_account(account);
        let model_signature = format!(
            "{}:{}:{}:{account:?}",
            cfg.provider.id(),
            cfg.model,
            cfg.reasoning_effort.as_str()
        );
        let model_label = cfg.model_pill_label();
        // Roll over the underlying ACP LLM context every 10 turns (or on model switch) so turn #92
        // stays just as fast as turn #1 (~2s instead of 14s!). At turn 7 (70% full), fire an async
        // background sidecar pre-compactor + standby session pre-warm so Turn 10 swaps with 0ms stall!
        const MAX_ACP_TURNS_BEFORE_ROLLOVER: usize = 10;
        const PRECOMPACT_TRIGGER_TURN: usize = 7;
        let switched_model = resume.filter(|p| p.run_id == run_id && p.model_signature != model_signature);
        let same_acp_context = resume.is_some_and(|p| {
            p.used_provider
                && p.run_id == run_id
                && p.model_signature == model_signature
                && p.provider_turns_in_session < MAX_ACP_TURNS_BEFORE_ROLLOVER
        });
        let mut needs_session = !same_acp_context;
        let mut told_guides = Vec::new();
        let mut told_ideas = crate::ideas::Told::default();
        let mut used_provider = same_acp_context;
        let mut provider_turns_in_session = if same_acp_context {
            resume.map_or(0, |p| p.provider_turns_in_session)
        } else {
            0
        };
        let mut prior_history: Vec<SessionTurn> = resume
            .map(|p| p.history.clone())
            .unwrap_or_default();
        let mut total_history_turns: usize = resume
            .map(|p| p.total_history_turns.max(p.history.len()))
            .unwrap_or(0);
        let mut compacted_memory: Option<CompactedMemory> = resume
            .filter(|p| p.run_id == run_id)
            .and_then(|p| p.compacted.clone());
        let precompact_slot: Arc<RwLock<Option<CompactedMemory>>> = Arc::new(RwLock::new(None));
        let mut precompact_launched = false;
        let mut recent_actions: Vec<String> = resume
            .map(|p| p.recent_actions.clone())
            .unwrap_or_default();
        let mut total_actions_count: usize = recent_actions.len();
        if resumed_goal.is_some() {
            // A result here also keeps the instant commands from running the old request again.
            last_action_report = if recent_actions.is_empty() {
                "No action has run yet.".to_string()
            } else {
                recent_actions.join("\n")
            };
            recovery_note = continue_note(&task_record);
            held_for = input.text.clone();
        }

        // T3-style Provider Context Handoff when user switches provider/model mid-session!
        let mut handoff_packet: Option<String> = None;
        if let Some(prev) = switched_model {
            let mut packet = format!(
                "[PROVIDER CONTEXT HANDOFF]\nSwitched from {} to {} inside the SAME continuous session.\nContinue seamlessly from the current desktop state without repeating already completed work.\n",
                prev.model_label, model_label
            );
            if !prev.history.is_empty() {
                packet.push_str("Prior completed turns handed off:\n");
                for (i, h) in prev.history.iter().rev().take(6).rev().enumerate() {
                    packet.push_str(&format!("{}. User: \"{}\" -> {}\n", i + 1, h.goal, h.summary));
                }
            }
            if !prev.recent_actions.is_empty() {
                packet.push_str("Recent actions already executed:\n");
                for act in prev.recent_actions.iter().rev().take(8).rev() {
                    packet.push_str(&format!("- {}\n", act));
                }
            }
            let mem = self.executor.memory.compact_prompt_context(1100);
            if !mem.is_empty() {
                packet.push_str(&mem);
            }
            let visible_note = format!(
                "Handed off {} turn(s) and {} action(s) from {} -> {}",
                prev.history.len(),
                prev.recent_actions.len(),
                prev.model_label,
                model_label
            );
            self.traces.push_event(
                &run_id,
                TraceEvent::new(
                    offset,
                    TraceEventKind::ContextHandoff,
                    format!("Handoff · {} → {}", prev.model_label, model_label),
                    visible_note,
                ),
            );
            handoff_packet = Some(packet);
        }
        // Keep a separate checkpoint for each unfinished task. Never queue stale model
        // steps or screen coordinates: resumption always starts from a fresh observation.
        let cancel_epoch = self.hub.cancel_epoch();
        let mut pending = resume.filter(|p| p.run_id == run_id && p.cancel_epoch == cancel_epoch)
            .map(|p| p.pending_tasks.clone()).unwrap_or_default();
        let mut transition: Option<Change> = None;
        // What the user was asked to do on the screen. The job stays open until they did it.
        let mut waiting: Option<String> = None;
        let mut waits = 0usize;
        let mut round = 0usize;
        let mut offline_attempts = 0u8;
        let readiness_ttl = Duration::from_secs(cfg.readiness_ttl_secs.max(15));
        let mut model_ready = providers.is_ready_cached(
            &cfg.provider,
            cfg.api(),
            &cfg.model,
            cfg.reasoning_effort,
            readiness_ttl,
        );
        let mut bot_game: Option<crate::bot::Game> = None;
        // What is left of a request in which no part needs the AI, and the words it was made from.
        let mut chain: std::collections::VecDeque<crate::local::LocalLaunch> = Default::default();
        let mut chain_for = String::new();
        let mut ran_locally: Vec<(&'static str, serde_json::Value)> = Vec::new();
        // The request that was last compared with the names of shortcuts, and whether one did a part of it.
        let mut compared = String::new();
        let mut half_done = false;
        // The page was opened while the AI still wrote, and nobody waited for the rest of it.
        let mut page_still_opening = false;
        let mut progress = Progress::default();
        // Parts from an earlier run were read off pages that this one has not seen.
        let mut proof = Proof::new(!task_record.todo.is_empty());
        let mut tries = Tries::default();
        let mut left_at = None;
        let mut hands = buadive_cursor::Hands::default();
        let mut escalation = crate::model_profile::EscalationTracker::new(2);
        let rescue_model =
            crate::model_profile::rescue_model(&cfg.stuck_escalation_model, &cfg.provider, &cfg.model);
        let app_notes = buadive_core::AppNotesStore::load();
        'planning: loop {
            if std::mem::take(&mut page_still_opening) && pinned_hwnd.is_none() {
                last_snap = None;
            }
            if cfg.model.trim().is_empty() {
                final_summary = "No model selected. Choose a model in Settings.".into();
                self.traces.push_event(&run_id, TraceEvent::new(offset,TraceEventKind::Error,"Model required",&final_summary));
                break;
            }
            // What the user names stays in the list of a full page.
            self.executor.uia.set_wanted_words(&input.text);
            if self.hub.is_cancelled() {
                let cancel_t0 = Instant::now();
                let _ = emergency_release_all_inputs();
                exec_gate.on_cancel();
                let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                final_success = false;
                final_summary = "Cancelled by user.".into();
                break;
            }
            if let Some(ask) = waiting.take() {
                task_record.back_to_the_user();
                const MAX_WAITS: usize = 8;
                let step = offset + steps_taken;
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate, "Waiting for the user", &ask));
                {
                    let mut st = self.live_status.write();
                    st.publish_reply(&ask);
                    st.action_flash = None;
                    st.activity = Activity::Watching;
                }
                waits += 1;
                let turn = if waits > MAX_WAITS { UsersTurn::Nothing } else {
                    self.users_turn(steer_rx, last_snap.clone(), pinned_hwnd.is_none()).await
                };
                match turn {
                    UsersTurn::Said(ev) => {
                        // They were asked something, so this is the answer.
                        self.is_ours(&ev);
                        if self.set_aside(&input, &task_record, &ev) {
                            waits -= 1;
                            waiting = Some(ask);
                            continue;
                        }
                        // Another request now means that they left this job.
                        transition = agenda::route(&input, &ev).map(|change| match change {
                            Change::Interrupt(next) => Change::Replace(next),
                            other => other,
                        });
                        if transition.is_none() {
                            let before = input.text.clone();
                            self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut Vec::new(), &mut task_record);
                            if same_words(&before, &input.text) && !agenda::is_continue(&ev.text) {
                                waits -= 1;
                                waiting = Some(ask);
                                continue;
                            }
                        }
                        if pinned_hwnd.is_none() {
                            last_snap = self.executor.uia.snapshot_foreground(90).await.ok().or(last_snap);
                        }
                    }
                    UsersTurn::ScreenChanged(now) => last_snap = Some(*now),
                    UsersTurn::Nothing => {
                        if self.hub.is_cancelled() { continue; }
                        final_success = false;
                        final_summary = crate::parts::closing(&ask, &task_record);
                        self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate, "Needs Input", &final_summary));
                        break;
                    }
                }
                exec_gate.note_dom_refreshed();
                hands.rest();
                progress = Progress::default();
                recovery_note = format!(
                    "[USER'S TURN] You asked them: \"{ask}\". Look at the screen. If their part is done, do everything that is left of the whole job. If not, ask again with \"need\":\"screen\"."
                );
                continue;
            }
            if let Some(change) = transition.take() {
                bot_game = None;
                let step = offset + steps_taken;
                let log = |title: &str, detail: &str| self.traces.push_event(&run_id,
                    TraceEvent::new(step, TraceEventKind::StatusUpdate, title, detail));
                if let Some(ref flag) = self.dom_watch_flag {
                    flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
                }
                let mut restore = None;
                match change {
                    Change::Stop => {
                        let cancel_t0 = Instant::now();
                        let _ = emergency_release_all_inputs();
                        exec_gate.on_cancel();
                        self.hub.request_cancel();
                        let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                        self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                        final_summary = "Cancelled by user.".into();
                        break;
                    }
                    Change::DropPrevious | Change::DropOriginal => {
                        if !pending.is_empty() {
                            let index = if matches!(change, Change::DropOriginal) { 0 } else { pending.len() - 1 };
                            log("Discarded paused task", &pending.remove(index).input.text);
                        }
                        recovery_note = "Continue the current task only. Check progress before acting.".into();
                        continue;
                    }
                    Change::Discard | Change::Finished => {
                        if final_success {
                            prior_history.push(SessionTurn { goal: input.text.clone(), summary: final_summary.clone() });
                            total_history_turns += 1;
                            self.executor.memory.append_session_turn(&input.text, &final_summary);
                            log("Interruption completed", &final_summary);
                            let mut st = self.live_status.write();
                            st.publish_reply(&final_summary);
                            st.succeeded = really_done(&final_summary, &task_record);
                        } else {
                            log("Discarded current task", &input.text);
                        }
                        let Some(old) = pending.pop() else {
                            final_summary = "Discarded the current task.".into();
                            break;
                        };
                        restore = Some(old);
                    }
                    Change::Interrupt(next) if plan_log.is_meaningless(&input.text, &task_record) => {
                        log("Dropped a request without anything to do", &input.text);
                        input = next;
                        task_record.start_job(&input);
                        buadive_cursor::clear_marks();
                    }
                    Change::Interrupt(next) => {
                        log("Paused task", &input.text);
                        pending.push(Paused {
                            input: input.clone(),
                            prefix: std::mem::take(&mut committed_prefix),
                            actions: std::mem::take(&mut recent_actions),
                            last_result: std::mem::take(&mut last_action_report),
                            window: last_snap.as_ref().map(|s| s.window.clone()),
                            verify: needs_visual_verify, passes: verify_passes, round,
                            said: std::mem::take(&mut task_record.source_utterances),
                            done: std::mem::take(&mut task_record.completed_effects),
                            left: std::mem::take(&mut task_record.unresolved_steps),
                            todo: std::mem::take(&mut task_record.todo),
                        });
                        // Keep at most 2 paused tasks so stale 4-minute-old goals never resurface
                        if pending.len() > 2 {
                            pending.remove(0);
                        }
                        input = next;
                        task_record.start_job(&input);
                        buadive_cursor::clear_marks();
                    }
                    Change::Replace(next) => {
                        log("Replaced task", &input.text);
                        input = next;
                        // "No, not that one" makes no sense without the earlier sentences.
                        if agenda::is_correction(&input.text) {
                            task_record.remember_words(&input);
                        } else {
                            task_record.start_job(&input);
                            buadive_cursor::clear_marks();
                        }
                    }
                }
                plan_log = PlanLog::default();
                answered = 0;
                question_goes_on = false;
                pending_images.clear();
                verification_frame = false;
                parse_failures = 0;
                reminded_renderer = false;
                done_guard = DoneGuard::default();
                proof.next_job();
                tries = Tries::default();
                left_at = None;
                progress = Progress::default();
                last_tool_sig.clear();
                repeat_count = 0;
                handoff_packet = None;
                needs_session = true;
                provider_turns_in_session = 0;
                precompact_launched = false;
                final_success = false;
                final_summary.clear();
                if let Some(old) = restore {
                    input = old.input;
                    task_record.goal = input.text.clone();
                    task_record.source_utterances = old.said;
                    task_record.completed_effects = old.done;
                    task_record.unresolved_steps = old.left;
                    task_record.todo = old.todo;
                    task_record.todo_heard = task_record.heard_so_far();
                    task_record.asked = None;
                    committed_prefix = old.prefix;
                    recent_actions = old.actions;
                    last_action_report = old.last_result;
                    needs_visual_verify = old.verify;
                    verify_passes = old.passes;
                    round = old.round.saturating_sub(1);
                    log("Resuming task", &input.text);
                    let mut window_note = String::new();
                    if let Some(win) = old.window {
                        // Never auto-refocus BUA Dive's own companion window when resuming a task!
                        if !buadive_uia::is_self_window(&win) {
                            window_note = format!("Previously active window: {} ({}).", win.title, win.process_name);
                            // Check identity before restoring focus. A handle may have been recycled.
                            if pinned_hwnd.is_none() && win.hwnd != 0 && !win.process_name.is_empty()
                                && self.executor.uia.list_windows().await.is_ok_and(|wins|
                                    wins.iter().any(|w| w.hwnd == win.hwnd && w.process_name == win.process_name
                                        && w.title == win.title)) && !self.hub.is_cancelled() {
                                let _ = self.executor.focus_hwnd(win.hwnd);
                            }
                        }
                    }
                    recovery_note = format!(
                        "[RESUMED TASK] {window_note} Check the current window and restore the right app/tab before acting. Continue unfinished work only. Never repeat completed actions or use old element IDs. Recent progress:\n{}",
                        recent_actions.join("\n"));
                    if last_action_report.is_empty() && !recent_actions.is_empty() {
                        last_action_report = recent_actions.join("\n");
                    }
                } else {
                    log("New active task", &input.text);
                    crate::opening::new_job();
                    crate::opening::heard(&input.text, false);
                    round = 0;
                    needs_visual_verify = false;
                    verify_passes = 0;
                    committed_prefix.clear();
                    recent_actions.clear();
                    last_action_report.clear();
                    recovery_note.clear();
                }
                self.traces.update_goal(&run_id, &input.text);
                {
                    let mut st = self.live_status.write();
                    st.goal = input.text.clone();
                    st.activity = Activity::Reading;
                    st.action_flash = None;
                    st.thinking_text.clear();
                    st.tool_text.clear();
                    st.status_text = format!("{} · {} paused", input.text, pending.len());
                }
                last_snap = match pinned_hwnd {
                    Some(hwnd) => tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => None,
                        snap = self.executor.uia.snapshot_window(hwnd, 90) => snap.ok(),
                    },
                    None if last_action_report.is_empty() && instant_launch(&input, &self.executor.apps).is_some() => None,
                    None => tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => None,
                        snap = self.executor.uia.snapshot_foreground(90) => snap.ok(),
                    },
                };
                if self.hub.is_cancelled() { continue; }
            }
            input.is_final |= self.hub.has_ended(&input);
            if input.is_final && pinned_hwnd.is_none() && compared != input.text {
                half_done = false;
                let saved = buadive_core::shortcuts::named(&input.text);
                if let Some(saved) = &saved {
                    // From here on the job is the request that was saved.
                    let mut asked = SteerEvent::text_final(saved.goal.clone(), saved.goal.split_whitespace().count());
                    (asked.session, asked.utterance) = (input.session, input.utterance);
                    input = asked;
                    task_record.start_job(&input);
                    self.live_status.write().goal = saved.name.clone();
                }
                compared = input.text.clone();
                if let Some(saved) = saved {
                    steps_taken += 1;
                    let step = offset + steps_taken;
                    let began = Instant::now();
                    let (count, end) = self.replay(&saved, &run_id, step, &cfg, &mut last_snap, &mut hands, steer_rx).await;
                    total_actions_count += count;
                    local_actions_count += count;
                    exec_gate.note_dom_refreshed();
                    match end {
                        crate::replay::End::Done => {
                            buadive_core::shortcuts::took(&saved.name, began.elapsed().as_millis() as u64);
                            final_success = true;
                            verification_state = VerificationState::Executed;
                            final_summary = format!("{} is done.", saved.name);
                            if !pending.is_empty() {
                                transition = Some(Change::Finished);
                                continue;
                            }
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::RunCompleted,
                                "Done", &final_summary).with_duration(began.elapsed().as_millis() as u64));
                            break;
                        }
                        crate::replay::End::Refused => {
                            final_success = false;
                            verification_state = VerificationState::Blocked;
                            final_summary = "I did not do it.".into();
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::RunCompleted, "Needs Input", &final_summary));
                            break;
                        }
                        crate::replay::End::Stopped => continue,
                        crate::replay::End::Heard(ev) => {
                            half_done = count > 0;
                            recovery_note = format!("[SAVED JOB] {count} steps of it are done, and then the user spoke. Look at the screen first.");
                            transition = agenda::route(&input, &ev);
                            if transition.is_none() {
                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut Vec::new(), &mut task_record);
                                compared = input.text.clone();
                            }
                            if half_done { last_action_report = recovery_note.clone(); }
                            continue;
                        }
                        crate::replay::End::HandOver(note) => {
                            half_done = count > 0;
                            if !note.is_empty() && !saved.needs_ai() { repairs = Some((saved.name.clone(), input.text.clone())); }
                            if half_done { last_action_report = note.clone(); }
                            recovery_note = note;
                        }
                    }
                }
            }
            self.live_status.write().show_parts(&task_record);
            round += 1;
            let continuous_mode = is_continuous_until_stop_goal(&input.text);
            if !continuous_mode && cfg.max_steps > 0 && round > cfg.max_steps {
                break;
            }
            steps_taken += 1;
            let step = offset + steps_taken;
            if self.hub.is_cancelled() {
                final_summary = "Cancelled by user.".into();
                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(step, TraceEventKind::RunCancelled, "Run Cancelled", &final_summary),
                );
                break;
            }

            // Background watermarked pre-compaction + standby session pre-warm at 70% of rollover
            // budget (turn 7 of 10). Runs concurrently on an isolated sidecar session so turns 8-10
            // execute with ZERO interruption, and Turn 10 swaps in the compressed memory + verbatim
            // delta turns with 0ms stall!
            if provider_turns_in_session >= PRECOMPACT_TRIGGER_TURN
                && provider_turns_in_session < MAX_ACP_TURNS_BEFORE_ROLLOVER
                && !precompact_launched
                && used_provider
            {
                precompact_launched = true;
                // 1) Pre-warm the NEXT standby session so Turn 10 rollover skips ~1.2s session/new!
                let warm_providers = providers.clone();
                let warm_kind = cfg.provider.clone();
                let warm_model = cfg.model.clone();
                let warm_effort = cfg.reasoning_effort;
                let warm_prompt = build_turn_system_prompt(&cfg, &warm_model, warm_effort);
                tokio::spawn(async move {
                    let _ = warm_providers
                        .warm_up_session(warm_kind, &warm_model, warm_effort, &warm_prompt)
                        .await;
                });

                // 2) Compact older turns/actions in the background if there is real state to distill
                if let Some(digest_prompt) = build_precompaction_input(
                    compacted_memory.as_ref(),
                    &prior_history,
                    total_history_turns,
                    &recent_actions,
                    total_actions_count,
                    &input.text,
                ) {
                    let slot = Arc::clone(&precompact_slot);
                    let bg_providers = providers.clone();
                    let bg_kind = cfg.provider.clone();
                    let bg_byok = cfg.api().clone();
                    let bg_model = cfg.model.clone();
                    let snap_turns = total_history_turns;
                    let snap_actions = total_actions_count;
                    tokio::spawn(async move {
                        let t0 = Instant::now();
                        if let Ok(Some(summary)) = bg_providers
                            .compact_context(
                                &bg_kind,
                                &bg_byok,
                                &bg_model,
                                crate::prompt::compaction_prompt(),
                                &digest_prompt,
                            )
                            .await
                        {
                            let clean = summary.trim();
                            if !clean.is_empty() && clean.len() <= 1400 {
                                *slot.write() = Some(CompactedMemory {
                                    summary: clean.to_string(),
                                    covered_turns: snap_turns,
                                    covered_actions: snap_actions,
                                    elapsed_ms: t0.elapsed().as_millis() as u64,
                                });
                            }
                        }
                    });
                }
            }

            // In long-running sessions, roll over the underlying ACP session every 10 turns so
            // turn #100 stays just as fast (~2s) as turn #1 without overflowing provider context!
            // Never block waiting for background pre-compaction: swap instantaneously if ready!
            if provider_turns_in_session >= MAX_ACP_TURNS_BEFORE_ROLLOVER {
                needs_session = true;
                provider_turns_in_session = 0;
                precompact_launched = false;
                if let Some(ready) = precompact_slot.write().take() {
                    let detail = format!(
                        "Swapped pre-compacted summary (0ms main-loop stall · background {}ms · covered {} turns, {} actions)",
                        ready.elapsed_ms, ready.covered_turns, ready.covered_actions
                    );
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            TraceEventKind::ContextHandoff,
                            "Pre-compacted context swapped (0ms stall)",
                            detail,
                        ),
                    );
                    compacted_memory = Some(ready);
                }
            }

            self.live_status.write().step = step;
            input.is_final |= self.hub.has_ended(&input);

            let pending_launch = if round == 1 && pinned_hwnd.is_none() && last_action_report.is_empty() {
                instant_launch(&input, &self.executor.apps)
                    .map(|action| (input.clone(), action))
            } else { None };
            // Drain any queued 3-word user steers & coalesce DOM-change steers (keep latest 2!)
            let mut steer_notes = Vec::new();
            let mut dom_steers = Vec::new();
            while let Ok(ev) = steer_rx.try_recv() {
                if ev.source == SteerSource::DomChange {
                    dom_steers.push(ev);
                } else {
                    if self.set_aside(&input, &task_record, &ev) { continue; }
                    if let Some(change) = agenda::route(&input, &ev) {
                        transition = Some(change);
                        continue 'planning;
                    }
                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                }
            }
            // Wait locally for a missing object instead of sending an incomplete drawing
            // prompt and burning model turns inspecting an unchanged window.
            // New words restart the clock, noise does not.
            let mut hold_until = tokio::time::Instant::now() + UNFINISHED_HOLD;
            while should_hold(&input, &held_for, pending_launch.is_some()) {
                {
                    let mut st = self.live_status.write();
                    st.activity = Activity::Watching;
                    st.status_text = "Go on…".into();
                }
                tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => continue 'planning,
                    Some(ev) = next_user_intent(steer_rx) => {
                        if self.set_aside(&input, &task_record, &ev) { continue; }
                        if let Some(change) = agenda::route(&input, &ev) {
                            transition = Some(change);
                            continue 'planning;
                        }
                        let before = input.text.clone();
                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                        if input.text != before {
                            hold_until = tokio::time::Instant::now() + UNFINISHED_HOLD;
                        }
                    }
                    _ = tokio::time::sleep_until(hold_until) => {
                        held_for = input.text.clone();
                        break;
                    }
                }
            }
            let dom_len = dom_steers.len();
            for ev in dom_steers.into_iter().skip(dom_len.saturating_sub(2)) {
                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
            }

            // The instant commands read the whole text as one request, so a corrected one goes to the model.
            if chain_for != input.text {
                chain.clear();
            }
            if chain.is_empty() && !half_done && input.is_final && model_executed_actions == 0 && !input.text.contains(CORRECTION_MARK) {
                chain = crate::local::rest_of_chain(&input.text, &ran_locally, Some(&self.executor.apps)).into();
                chain_for = input.text.clone();
            }
            if (last_action_report.is_empty() || !chain.is_empty())
                && pinned_hwnd.is_none() && !input.text.contains(CORRECTION_MARK)
            {
                // DIVE3 §3.3: Zero-LLM `"Show numbers"` / `"Hide numbers"` / `"Click number 7"`
                // voice fast-path (<20 ms). Malformed/out-of-range numbers cancel cleanly.
                if input.is_final {
                    if let Some(num_cmd) = crate::numbers::parse_number_command(
                        &input.text,
                        self.executor.numbers.is_active(),
                    ) {
                        match num_cmd {
                            crate::numbers::NumberVoiceCommand::Invalid => {
                                let _ = self
                                    .executor
                                    .execute_observed(
                                        "hide_numbers",
                                        &serde_json::json!({}),
                                        last_snap.as_ref(),
                                        &cfg,
                                        false,
                                        Some(self.hub.clone()),
                                    )
                                    .await;
                                final_success = false;
                                final_summary =
                                    "Cancelled number selection (number out of range 1..48)."
                                        .into();
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(
                                        step,
                                        TraceEventKind::LocalDecision,
                                        "Cancelled invalid number command",
                                        &final_summary,
                                    ),
                                );
                                break;
                            }
                            other => {
                                let (tool, args) = match other {
                                    crate::numbers::NumberVoiceCommand::Show => {
                                        ("show_numbers", serde_json::json!({}))
                                    }
                                    crate::numbers::NumberVoiceCommand::Hide => {
                                        ("hide_numbers", serde_json::json!({}))
                                    }
                                    crate::numbers::NumberVoiceCommand::Click(n) => {
                                        ("click_number", serde_json::json!({"number": n}))
                                    }
                                    crate::numbers::NumberVoiceCommand::Invalid => unreachable!(),
                                };
                                local_actions_count += 1;
                                self.live_status.write().begin_tool(tool, &args);
                                match self
                                    .executor
                                    .execute_observed(
                                        tool,
                                        &args,
                                        last_snap.as_ref(),
                                        &cfg,
                                        tool == "click_number",
                                        Some(self.hub.clone()),
                                    )
                                    .await
                                {
                                    Ok(exec) => {
                                        exec_total_ms += exec.duration_ms;
                                        // "It" is something newer now.
                                        if is_mutating_desktop_tool(&exec.tool) && !matches!(exec.tool.as_str(), "note" | "annotate_screen" | "highlight") {
                                            crate::about::forget_shown();
                                        }
                                        if let Some(s) = exec.new_snapshot {
                                            self.record_snapshot_visit(&s);
                                        }
                                        final_success = true;
                                        final_quiet = true;
                                        final_summary = exec.summary.clone();
                                        self.traces.push_event(
                                            &run_id,
                                            TraceEvent::new(
                                                step,
                                                TraceEventKind::LocalDecision,
                                                format!("Local number · {tool}"),
                                                &exec.output,
                                            )
                                            .with_duration(exec.duration_ms),
                                        );
                                    }
                                    Err(err) => {
                                        final_success = false;
                                        final_summary = err.to_string();
                                        self.traces.push_event(
                                            &run_id,
                                            TraceEvent::new(
                                                step,
                                                TraceEventKind::Error,
                                                format!("Local number failed · {tool}"),
                                                &final_summary,
                                            ),
                                        );
                                    }
                                }
                                break;
                            }
                        }
                    }
                }

                // GS1-inspired deterministic controller: handles status queries ("What's left?"),
                // filler prep, missing-composer targeted UIA escalation, consequential auth checks,
                // and fast local actions before touching the cloud planner!
                let ctrl_decision = controller::decide(&input, last_snap.as_ref(), Some(&self.executor.apps));
                match &ctrl_decision {
                    ControllerDecision::Stop => {
                        self.hub.request_cancel();
                        let _ = emergency_release_all_inputs();
                        final_summary = "Cancelled by user.".into();
                        break;
                    }
                    ControllerDecision::AnswerStatus => {
                        final_success = true;
                        final_summary = task_record.status_report();
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::LocalDecision, "Status report", &final_summary),
                        );
                        break;
                    }
                    ControllerDecision::Hold { reason } => {
                        task_record.hold_outgoing_draft();
                        self.hub.set_paused(true);
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::LocalDecision, "Holding pending actions", reason),
                        );
                        final_success = true;
                        final_summary = format!("Paused and held pending actions. {}", task_record.status_report());
                        break;
                    }
                    ControllerDecision::RequireAuthorization { verb, reason, .. } => {
                        let live_hwnd = last_snap.as_ref().map_or(0, |s| s.window.hwnd);
                        let live_entity = last_snap.as_ref().map(|s| s.window.title.as_str());
                        let auth = task_record.authorize_standalone_send(live_hwnd, live_entity);
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::LocalDecision,
                                format!("Consequential gate: {verb}"),
                                format!("{reason} Verdict: {auth:?}"),
                            ),
                        );
                        if let SendAuthVerdict::TargetInvalidated { expected, actual } = auth {
                            final_success = false;
                            final_summary = format!(
                                "Stopped before sending: active conversation changed from '{}' to '{}'. Confirm the right chat first.",
                                expected, actual
                            );
                            verification_state = VerificationState::Blocked;
                            break;
                        }
                    }
                    ControllerDecision::GatherEvidence {
                        need: EvidenceNeed::TargetedUia { roles, name_hint, reason },
                        ..
                    } => {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::LocalDecision, "Targeted UIA escalation", reason),
                        );
                        let hwnd = last_snap.as_ref().map_or(0, |s| s.window.hwnd);
                        if let Ok(extra_nodes) = self
                            .executor
                            .uia
                            .query_controls(hwnd, roles.clone(), name_hint.clone(), 16)
                            .await
                        {
                            if let Some(ref mut snap) = last_snap {
                                for n in extra_nodes {
                                    if !snap.nodes.iter().any(|e| e.rect == n.rect && e.role == n.role) {
                                        snap.nodes.push(n);
                                    }
                                }
                                exec_gate.note_dom_refreshed();
                            }
                        }
                    }
                    _ => {}
                }

                // A control that the short list left out is looked up by name, which is far quicker than the AI.
                let wanted = crate::local::location_query(&input.text).or_else(|| {
                    crate::local::asks_to_press(&input.text).then(|| crate::local::click_target(&input.text)).flatten()
                });
                if input.is_final
                    && let Some(name) = wanted
                    && let Some(snap) = last_snap.as_mut()
                    && crate::local::point_out(&input.text, snap).is_none()
                    && crate::local::click_visible_button(&input.text, snap).is_none()
                    && crate::local::early_launch(&input, Some(&self.executor.apps)).is_none()
                {
                    let roles = ["btn", "link", "tab", "menu"].map(String::from).to_vec();
                    let found = self.executor.uia.query_controls(snap.window.hwnd, roles, Some(name), 16);
                    if let Ok(Ok(found)) = tokio::time::timeout(Duration::from_millis(900), found).await {
                        for node in found {
                            if !snap.nodes.iter().any(|n| n.rect == node.rect && n.role == node.role) {
                                snap.nodes.push(node);
                            }
                        }
                    }
                }

                let prefix = pending_launch.filter(|(first, _)| input.extends(first));
                let queued = chain.pop_front();
                let has_more = if queued.is_some() { !chain.is_empty() } else { prefix.is_some() };
                // A command that is complete in itself does not wait for the AI to be reachable.
                let mut without_ai = queued.is_some() || prefix.is_none();
                let playback = || {
                    let (tool, args) = crate::local::playback(&input.text, last_snap.as_ref()?)?;
                    Some(crate::local::LocalLaunch { tool, args, has_trailing_clause: false })
                };
                let direct = queued
                    .or_else(|| prefix.map(|(_, action)| action))
                    // "Mute" and "full screen" mean the video when one is in front.
                    .or_else(playback)
                    .or_else(|| crate::ideas::local(&input).filter(|_| pinned_hwnd.is_none()))
                    .or_else(|| crate::about::press_shown(&input.text, last_snap.as_ref()).filter(|_| input.is_final))
                    .or_else(|| {
                        if !cfg.controller_observation_mode {
                            match &ctrl_decision {
                                ControllerDecision::ExecuteLocal {
                                    tool,
                                    args,
                                    has_trailing_clause,
                                    ..
                                } => Some(crate::local::LocalLaunch {
                                    tool,
                                    args: args.clone(),
                                    has_trailing_clause: *has_trailing_clause,
                                }),
                                _ => None,
                            }
                        } else {
                            None
                        }
                    })
                    .or_else(|| crate::local::early_launch(&input, Some(&self.executor.apps)))
                    .or_else(|| {
                        crate::local::point_out(&input.text, last_snap.as_ref()?)
                    })
                    .or_else(|| {
                        let launch = crate::local::click_visible_button(&input.text, last_snap.as_ref()?)?;
                        // While the user still speaks, only a full name that no longer name starts with.
                        (input.is_final || crate::local::names_it_fully(&input.text, last_snap.as_ref()?)).then_some(launch)
                    });
                without_ai &= direct.as_ref().is_some_and(|launch| !launch.has_trailing_clause);
                if !model_ready
                    && (direct.is_some() && !without_ai
                        || crate::bot::requested(&input.text)
                        || crate::tictactoe::requested(&input.text))
                {
                    // Scoped ReadinessCache with single-flight coalescing (DIVE2.md §1):
                    // Reuses verified session readiness in 0ms; when unknown, holds desktop actions
                    // until the live probe succeeds and diagnoses network vs provider accurately!
                    let check = Instant::now();
                    let cli_cold = !providers.is_cli_warm(&cfg.provider).await;
                    let cli_boot_label = cli_cold
                        .then(|| ProviderEngine::cli_startup_label(&cfg.provider))
                        .flatten();
                    {
                        let mut st = self.live_status.write();
                        if let Some(lbl) = cli_boot_label {
                            st.activity = Activity::StartingCli;
                            st.status_text = lbl.to_string();
                        }
                        st.thinking_text = "Getting ready".into();
                    }
                    let result = tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => {
                            let cancel_t0 = Instant::now();
                            let _ = emergency_release_all_inputs();
                            exec_gate.on_cancel();
                            let bg_p = providers.clone();
                            let bg_k = cfg.provider.clone();
                            tokio::spawn(async move {
                                bg_p.cancel_inflight(&bg_k).await;
                            });
                            let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                            self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                            final_summary = "Cancelled by user.".into();
                            break;
                        }
                        res = providers.ensure_ready(
                            &cfg.provider,
                            cfg.api(),
                            &cfg.model,
                            cfg.reasoning_effort,
                            readiness_ttl,
                            ready_reply,
                        ) => res,
                    };
                    match result {
                        Ok((ms, cached)) => {
                            let check_ms = if cached { ms } else { check.elapsed().as_millis() as u64 };
                            self.traces.update_metrics(&run_id, |m| {
                                m.readiness_ms.get_or_insert(check_ms);
                            });
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::ReadinessCheck,
                                    if cached {
                                        "Model ready (cached)"
                                    } else if cli_boot_label.is_some() {
                                        "CLI cold start & model ready"
                                    } else {
                                        "Model ready"
                                    },
                                    if let Some(lbl) = cli_boot_label {
                                        format!("{model_label} ({lbl} finished in {check_ms}ms)")
                                    } else {
                                        model_label.clone()
                                    },
                                )
                                .with_duration(check_ms),
                            );
                            // Only a live readiness probe overwrote the active provider session;
                            // a cached hit must keep reusing the existing session!
                            if !cached {
                                needs_session = true;
                            }
                            model_ready = true;
                            self.live_status.write().thinking_text.clear();
                            if direct.is_some() && needs_session {
                                // Overlap SYSTEM_PROMPT thread/session warm-up with local app/URL launch
                                // only when a fresh session is actually needed, using the exact turn prompt!
                                let warm_p = providers.clone();
                                let warm_kind = cfg.provider.clone();
                                let warm_model = cfg.model.clone();
                                let warm_effort = cfg.reasoning_effort;
                                let warm_prompt = build_turn_system_prompt(&cfg, &warm_model, warm_effort);
                                tokio::spawn(async move {
                                    let _ = warm_p
                                        .warm_up_session(
                                            warm_kind,
                                            &warm_model,
                                            warm_effort,
                                            &warm_prompt,
                                        )
                                        .await;
                                });
                            }
                            if !cached && (last_snap.is_some() || !steer_rx.is_empty()) {
                                if last_snap.is_some() {
                                    last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
                                    exec_gate.note_dom_refreshed();
                                }
                                round = round.saturating_sub(1);
                                continue;
                            }
                        }
                        Err(raw_err) => {
                            let net = if cfg.network_health_monitoring {
                                providers.network_monitor().probe(true).await
                            } else {
                                providers.network_monitor().snapshot()
                            };
                            let (diag, msg) = diagnose_provider_error(
                                &raw_err,
                                &model_label,
                                cfg.provider.display_name(),
                                &net,
                            );
                            {
                                let mut st = self.live_status.write();
                                st.network_badge = net.notch_badge();
                                st.network_prompt = net.user_prompt();
                            }
                            // Nothing was planned yet, so this can start again and also hear new speech.
                            if cfg.network_health_monitoring && worth_retrying(&diag, offline_attempts) {
                                offline_attempts += 1;
                                providers.invalidate_readiness(&cfg.provider);
                                model_ready = false;
                                self.retry_offline(offline_attempts, &run_id, step).await;
                                if pinned_hwnd.is_none() { last_snap = None; }
                                round -= 1;
                                continue 'planning;
                            }
                            final_summary = msg;
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::Error,
                                    "Model unavailable",
                                    &final_summary,
                                )
                                .with_duration(check.elapsed().as_millis() as u64),
                            );
                            break;
                        }
                    }
                }
                if let Some(launch) = direct {
                    let tool = launch.tool;
                    let args = launch.args;
                    let has_trailing = has_more || launch.has_trailing_clause;
                    let local_rev = exec_gate.next_plan_revision();
                    let local_key = ActionKey {
                        run_id: run_id.clone(),
                        plan_revision: local_rev,
                        seq: 1,
                    };
                    let verdict = exec_gate.check_and_commit(&DispatchCheck {
                        key: local_key,
                        action_cancel_generation: cancel_epoch,
                        current_cancel_generation: self.hub.cancel_epoch(),
                        action_dom_generation: exec_gate.dom_generation(),
                        provider_ready: model_ready || without_ai,
                        tool,
                        args: &args,
                        bound_window: None,
                        current_window: None,
                        consequential_authorized: false,
                    });
                    if verdict != GateVerdict::Allow {
                        continue;
                    }
                    if !first_dispatch_recorded {
                        first_dispatch_recorded = true;
                        if !input.is_final {
                            started_before_speech_end = true;
                        }
                        let d_ms = started.elapsed().as_millis() as u64;
                        self.traces.update_metrics(&run_id, |m| {
                            m.first_dispatch_ms = Some(d_ms);
                            m.started_before_speech_end |= started_before_speech_end;
                        });
                    }
                    local_actions_count += 1;
                    {
                        let mut st = self.live_status.write();
                        st.begin_tool(tool, &args);
                        st.tool_history.push(format!("local · {}", tool));
                        if st.tool_history.len() > 10 {
                            st.tool_history.remove(0);
                        }
                    }
                    self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolCall,
                        format!("Local · {tool}"), "").with_tool(tool, crate::replay::with_item(args.clone(), last_snap.as_ref())));
                    // For local `scroll`, attempt a strictly bounded (110ms) foreground UIA snapshot
                    // if we don't have one yet so `resolve_scroll_target_point` hits open popups/dropdowns
                    // (e.g. YouTube Accounts menu) without ever stalling instant scroll latency!
                    if tool == "scroll" && last_snap.is_none() && pinned_hwnd.is_none() {
                        last_snap = tokio::time::timeout(
                            std::time::Duration::from_millis(110),
                            self.executor.uia.snapshot_foreground(60),
                        )
                        .await
                        .ok()
                        .and_then(|r| r.ok());
                    }
                    // Standalone local mini-actions (scroll, pause/play, hotkey, direct click with no
                    // trailing clause) don't need a 400-700ms post-action CV+UIA capture — finish in ~15-35ms!
                    // Race against live Stop or mid-action hard interruption (Discard/Replace/Interrupt)
                    // so interrupting even a 1.2s browser/app launch responds in <5ms!
                    let mut local_steered_in_flight = false;
                    let local_res = {
                        let local_exec_fut = self.executor.execute_observed(
                            tool,
                            &args,
                            last_snap.as_ref(),
                            &cfg,
                            has_trailing && (chain.is_empty() || crate::reply::name_to_open(tool, &args).is_some()),
                            Some(self.hub.clone()),
                        );
                        tokio::pin!(local_exec_fut);
                        loop {
                            tokio::select! {
                                biased;
                                _ = self.hub.cancelled() => {
                                    let cancel_t0 = Instant::now();
                                    let _ = emergency_release_all_inputs();
                                    exec_gate.on_cancel();
                                    let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                                    self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                                    final_summary = "Cancelled by user.".into();
                                    break None;
                                }
                                Some(ev) = next_user_intent(steer_rx) => {
                                    if self.set_aside(&input, &task_record, &ev) { continue; }
                                    if let Some(change) = agenda::route(&input, &ev) {
                                        let _ = emergency_release_all_inputs();
                                        transition = Some(change);
                                        continue 'planning;
                                    }
                                    if is_explicit_correction(&ev.text) && !agenda::is_bare_hold(&ev.text) {
                                        let _ = emergency_release_all_inputs();
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                        task_record.note_goal(&input);
                                        recovery_note = format!(
                                            "User redirected mid-action to: \"{}\". Act immediately on this updated goal.",
                                            input.text
                                        );
                                        continue 'planning;
                                    }
                                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                    task_record.note_goal(&input);
                                    local_steered_in_flight = true;
                                }
                                res = &mut local_exec_fut => break Some(res),
                            }
                        }
                    };
                    let Some(local_res) = local_res else {
                        break;
                    };
                    match local_res {
                        Ok(action) => {
                            exec_total_ms += action.duration_ms;
                            if !first_effect_recorded {
                                first_effect_recorded = true;
                                let eff_ms = started.elapsed().as_millis() as u64;
                                self.traces.update_metrics(&run_id, |m| m.first_effect_ms = Some(eff_ms));
                            }
                            task_record.record_effect(step, tool, &action.summary, VerificationState::Executed);
                            plan_log.worked(&input.text, tool);
                            ran_locally.push((tool, args.clone()));
                            answered += 1;
                            {
                                let mut st = self.live_status.write();
                                st.tool_text = action.summary.clone();
                                if let Some(last) = st.tool_history.last_mut() {
                                    *last = action.summary.clone();
                                }
                            }
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                                &action.summary, &action.output).with_duration(action.duration_ms));
                            recent_actions.push(format!("{}: {}", action.summary, action.output.chars().take(120).collect::<String>()));
                            total_actions_count += 1;
                            if recent_actions.len() > 10 { recent_actions.remove(0); }
                            last_action_report = action.output;
                            if let Some(ref s) = action.new_snapshot {
                                self.record_snapshot_visit(s);
                                exec_gate.note_dom_refreshed();
                            }
                            last_snap = action.new_snapshot;
                            // Say that something is open only after seeing it. New speech ends the look
                            // and is handled below.
                            let mut opened = None;
                            if !has_trailing && !local_steered_in_flight && pinned_hwnd.is_none()
                                && let Some(name) = crate::reply::name_to_open(tool, &args)
                            {
                                let mut later = self.hub.subscribe();
                                opened = tokio::select! {
                                    biased;
                                    _ = self.hub.cancelled() => None,
                                    _ = next_user_intent(&mut later) => None,
                                    seen = self.seen_in_front(&name) => seen,
                                };
                            }
                            if self.hub.is_cancelled() || action.aborted_by_user {
                                let _ = emergency_release_all_inputs();
                                final_summary = "Cancelled by user.".into();
                                break;
                            }
                            let mut redirected = has_trailing || local_steered_in_flight;
                            while let Ok(ev) = steer_rx.try_recv() {
                                if ev.is_user_intent() {
                                    if self.set_aside(&input, &task_record, &ev) { continue; }
                                    if let Some(change) = agenda::route(&input, &ev) {
                                        transition = Some(change);
                                        continue 'planning;
                                    }
                                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                    task_record.note_goal(&input);
                                    redirected = true;
                                }
                            }
                            if redirected {
                                if last_snap.is_none() && chain.is_empty() {
                                    last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
                                    if last_snap.is_some() { exec_gate.note_dom_refreshed(); }
                                }
                                continue;
                            }
                            final_success = true;
                            verification_state = VerificationState::Verified;
                            // Opening, switching and highlighting are visible.
                            final_quiet = true;
                            final_summary = crate::reply::local_ending(
                                tool, &args, opened.as_deref(), std::mem::take(&mut last_action_report));
                            if !pending.is_empty() {
                                transition = Some(Change::Finished);
                                continue;
                            }
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::RunCompleted,
                                "Done", &final_summary).with_duration(started.elapsed().as_millis() as u64));
                            break;
                        }
                        Err(e) => {
                            chain.clear();
                            self.live_status.write().action_flash = None;
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                                "Local action failed", e.to_string()));
                            last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
                            if last_snap.is_some() { exec_gate.note_dom_refreshed(); }
                        }
                    }
                }
            }

            if last_snap.is_none() && pinned_hwnd.is_none() {
                last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
            }
            // What was called finished is looked at now, with the screen after its last step.
            if let Some(note) = proof.settle(&mut task_record, last_snap.as_ref()) {
                if !recovery_note.is_empty() { recovery_note.push(' '); }
                recovery_note.push_str(&note);
            }
            self.live_status.write().show_parts(&task_record);

            // Half a sentence is worth a request only once it has a new part that can be done already. Each
            // new word goes back to the instant commands above, and the end of the sentence lets it through.
            if asks_too_early(&input, answered) {
                {
                    let mut st = self.live_status.write();
                    st.activity = Activity::Watching;
                    st.status_text = "Go on…".into();
                    st.draft_text.clear();
                }
                let silent = tokio::time::Instant::now() + UNFINISHED_HOLD;
                // The screen may change while they speak. Looking now costs no time at the end.
                let look = self.executor.uia.snapshot_foreground(90);
                tokio::pin!(look);
                let mut looking = pinned_hwnd.is_none();
                loop {
                    // The ending can get lost, for example when another voice was heard.
                    if self.hub.has_ended(&input) || tokio::time::Instant::now() >= silent {
                        input.is_final = true;
                        break;
                    }
                    tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => break,
                        Some(ev) = next_user_intent(steer_rx) => {
                            if self.set_aside(&input, &task_record, &ev) { continue; }
                            transition = agenda::route(&input, &ev);
                            if transition.is_none() {
                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                task_record.note_goal(&input);
                            }
                            break;
                        }
                        seen = &mut look, if looking => {
                            looking = false;
                            if let Ok(snap) = seen {
                                last_snap = Some(snap);
                                exec_gate.note_dom_refreshed();
                            }
                        }
                        _ = tokio::time::sleep(Duration::from_millis(5)) => {}
                    }
                }
                // Waiting is no step of the job.
                round -= 1;
                steps_taken -= 1;
                continue 'planning;
            }
            // This request covers all of it, so a next sentence has to bring something new.
            if input.is_final {
                answered = answered.max(agenda::finished_requests(&input.text).len());
            }
            if std::mem::take(&mut question_goes_on) {
                buadive_cursor::clear_marks();
                recovery_note = "The user went on with their question. Notes written for its first half were removed. Give one answer to the whole question.".into();
            }

            // Near-instant local Google Tic-Tac-Toe player (0 LLM calls per move, ~2s full game!)
            if input.is_final
                && pinned_hwnd.is_none()
                && crate::tictactoe::requested(&input.text)
                && last_snap
                    .as_ref()
                    .is_some_and(crate::tictactoe::is_tictactoe_window)
            {
                let target_hwnd = last_snap.as_ref().map(|s| s.window.hwnd).unwrap_or(0);
                let cursor_ref = self
                    .executor
                    .cursor
                    .as_ref()
                    .filter(|_| cfg.animate_cursor);
                let traces_ref = &self.traces;
                let run_id_ref = &run_id;
                let live_ref = &self.live_status;
                if let Some(res) = crate::tictactoe::play_fast_google_game(
                    target_hwnd,
                    &self.hub,
                    cursor_ref,
                    |ply, cell_name, (cx, cy)| {
                        let args = serde_json::json!({"square": cell_name, "x": cx, "y": cy, "ply": ply});
                        live_ref.write().begin_tool("tictactoe_move", &args);
                        traces_ref.push_event(
                            run_id_ref,
                            TraceEvent::new(
                                step,
                                TraceEventKind::ToolCall,
                                format!("Local · Tic-Tac-Toe {cell_name}"),
                                "",
                            )
                            .with_tool("click", args),
                        );
                    },
                )
                .await
                {
                    exec_total_ms += res.elapsed_ms;
                    local_actions_count += res.moves_played.len();
                    final_success = res.won;
                    final_quiet = false;
                    final_summary = res.summary;
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            TraceEventKind::RunCompleted,
                            if final_success { "Done" } else { "Stopped" },
                            &final_summary,
                        )
                        .with_duration(res.elapsed_ms),
                    );
                    if final_success && !pending.is_empty() {
                        transition = Some(Change::Finished);
                        continue;
                    }
                    break;
                }
            }

            // Route verified computer games before screenshot capture or provider startup.
            if input.is_final && pinned_hwnd.is_none() && crate::bot::requested(&input.text) {
                if bot_game.is_none() {
                    // The normal 90-node budget reserves 40 slots for inputs and controls,
                    // which can silently drop the newest moves even when Resign is visible.
                    if last_snap.as_ref().is_some_and(is_chess_snap) {
                        last_snap = self.executor.uia.snapshot_foreground(240).await.ok();
                    }
                    if let Some(snap) = &last_snap {
                        bot_game = crate::bot::Game::start(snap, &self.executor.uia).await;
                    }
                }
                if let Some(game) = bot_game.as_mut() {
                    if let Some(ref flag) = self.dom_watch_flag {
                        flag.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                    let begin = Instant::now();
                    let mv = game.next();
                    let label = mv.map(|m| game.label(m)).unwrap_or_else(|| "Awaiting opponent".into());
                    let args = serde_json::json!({"move":label, "ply":game.moves.len(), "search_ms":begin.elapsed().as_millis()});
                    self.live_status.write().begin_tool("computer_chess", &args);
                    self.set_status_text(format!("Computer chess · {label}"));
                    self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolCall,
                        format!("Local · {label}"), "").with_tool("computer_chess", args));
                    let result = tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => {
                            final_summary = "Cancelled by user.".into();
                            break;
                        }
                        Some(ev) = next_user_intent(steer_rx) => {
                            bot_game = None;
                            last_snap = None;
                            if let Some(ref flag) = self.dom_watch_flag {
                                flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
                            }
                            transition = agenda::route(&input, &ev);
                            if transition.is_none() {
                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                            }
                            continue 'planning;
                        }
                        result = game.play(mv, &self.executor.uia, self.executor.cursor.as_ref().filter(|_| cfg.animate_cursor)) => result,
                    };
                    let elapsed = begin.elapsed().as_millis() as u64;
                    match result {
                        Ok((fresh, end)) => {
                            last_action_report = format!("Recorded {label}. Latest moves: {}",
                                game.moves[game.moves.len().saturating_sub(6)..].join(" "));
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                                "Checked computer board", &last_action_report).with_duration(elapsed));
                            last_snap = Some(fresh);
                            if let Some(won) = end {
                                final_success = won;
                                final_quiet = false;
                                final_summary = if won {format!("Checkmate verified after {label}.")}
                                    else {"Game ended without a verified checkmate by our side.".into()};
                                if won && !pending.is_empty() {
                                    transition = Some(Change::Finished);
                                    continue;
                                }
                                self.traces.push_event(&run_id, TraceEvent::new(step,
                                    if won {TraceEventKind::RunCompleted} else {TraceEventKind::Error},
                                    "Computer game ended", &final_summary));
                                break;
                            }
                            continue;
                        }
                        Err(e) => {
                            final_summary = e.to_string();
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                                "Stopped computer game", &final_summary).with_duration(elapsed));
                            break;
                        }
                    }
                }
            } else {
                bot_game = None;
            }

            let stalled = !continuous_mode && progress.stalled(&input.text);
            if stalled && progress.try_another_way() {
                recovery_note = "Your last turns changed nothing. Do not wait or repeat. Do it another way now, with a direct tool if there is one. If that is impossible, say what stands in the way.".into();
            } else if stalled && let Some(note) = task_record.go_on_without("", "I got stuck there", false) {
                progress = Progress::default();
                recovery_note = note;
            } else if stalled {
                final_summary = crate::parts::closing("I got stuck and stopped. Say \"continue\" and I'll try another way.", &task_record);
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                    "No progress", &final_summary));
                break;
            }
            // Skydive-style hybrid vision-DOM:
            // - After a visual creation/drawing batch (`needs_visual_verify`), auto-capture a crisp
            //   360p verification frame so the model inspects its own artwork for seams/gaps/defects
            //   (coding-agent Build -> Verify -> Polish loop).
            // - Otherwise, auto-attach a blazing-fast 240p GDI StretchBlt frame (~15ms, ~12KB!)
            //   directly into this turn when the app is sparse-UIA (<= 8 interactive nodes, e.g.
            //   Blender/Paint/games), a browser/native visual canvas (Excalidraw, Figma, Miro,
            //   Tldraw, Canva), or a Turn-1 spatial drawing/annotation request.
            let mut auto_shot_note = String::new();
            let mut paper = None;
            if pending_images.is_empty()
                && needs_visual_verify
                && verify_passes < MAX_VISUAL_VERIFY_PASSES
            {
                self.live_status.write().activity = Activity::Verifying;
                verify_passes += 1;
                needs_visual_verify = false;
                // Captures leave our own windows out on Windows, but not on a Mac.
                if cfg!(target_os = "macos") && let Some(ref c) = self.executor.cursor {
                    c.hide();
                }
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                if let Some((img, note, detail)) =
                    capture_visual_verify_frame(&self.executor.numbers, verify_passes, MAX_VISUAL_VERIFY_PASSES)
                {
                    verification_frame = true;
                    auto_shot_note = format!("{}\n", note);
                    pending_images.push(img);
                    self.set_status_text(format!(
                        "Step {} · Visual verify ({}/{})",
                        step, verify_passes, MAX_VISUAL_VERIFY_PASSES
                    ));
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            TraceEventKind::StatusUpdate,
                            format!("Visual Verify (360p · {}/{})", verify_passes, MAX_VISUAL_VERIFY_PASSES),
                            detail,
                        ),
                    );
                }
            }
            if pending_images.is_empty() {
                if let Some(ref snap) = last_snap {
                    let is_self = buadive_uia::is_self_process(&snap.window.process_name);
                    if !is_self && needs_canvas_vision(snap, &input.text, round) {
                        let is_paint_draw = snap.window.process_name.eq_ignore_ascii_case("mspaint.exe")
                            && drawing_request(&input.text);
                        let is_chess = is_chess_snap(snap);
                        let res = if is_paint_draw || is_chess {
                            buadive_cursor::ScreenResolution::P360
                        } else {
                            buadive_cursor::ScreenResolution::P240
                        };
                        // On Chess.com / Lichess, crop directly to the 8x8 square board so pieces
                        // are 2x sharper at half the JPEG size (~12KB 360x360) for lightning-fast moves!
                        let scope = if is_chess {
                            chess_board_rect(snap)
                                .map(|br| buadive_cursor::ScreenshotScope::Region {
                                    left: br.left,
                                    top: br.top,
                                    width: br.width(),
                                    height: br.height(),
                                })
                                .unwrap_or(buadive_cursor::ScreenshotScope::Window)
                        } else {
                            buadive_cursor::ScreenshotScope::Window
                        };
                        if let Ok(shot) = buadive_cursor::capture_screenshot(res, scope, &[]) {
                            self.executor.numbers.set_picture(&shot);
                            if is_paint_draw {
                                paper = shot.blank_paper();
                            }
                            auto_shot_note = format!(
                                "[AUTO-VISION {} FRAME ({}x{}, {}KB)]: Screen origin=({},{}), original size={}x{}. To click something seen only here: \"px\":[ix,iy]. Only for draw_strokes: x = {} + ix*{}/{}, y = {} + iy*{}/{}.\n",
                                res.label(),
                                shot.img_width,
                                shot.img_height,
                                (shot.size_bytes + 512) / 1024,
                                shot.orig_left,
                                shot.orig_top,
                                shot.orig_width,
                                shot.orig_height,
                                shot.orig_left,
                                shot.orig_width,
                                shot.img_width.max(1),
                                shot.orig_top,
                                shot.orig_height,
                                shot.img_height.max(1),
                            );
                            pending_images.push(ChatImage {
                                mime_type: shot.mime_type,
                                base64_data: shot.base64_data,
                            });
                        }
                    }
                }
            }

            if let Some([l,t,r,b]) = paper {
                auto_shot_note.push_str(&format!("Blank Paint canvas: SCREEN pixels x={l}..{r}, y={t}..{b}. Center artwork at ({},{}). Leave a margin on all sides.\n", (l+r)/2, (t+b)/2));
            }
            if let Some(ref snap) = last_snap {
                if snap.window.process_name.eq_ignore_ascii_case("mspaint.exe") {
                    if let Some(palette) = paint_palette_hint(snap) {
                        auto_shot_note.push_str(&palette);
                    }
                }
                if let Some(chess_hint) = chess_board_hint(snap) {
                    auto_shot_note.push_str(&chess_hint);
                }
                if let Some(blender_hint) = blender_workspace_hint(snap) {
                    auto_shot_note.push_str(&blender_hint);
                }
                if let Some(excal_hint) = excalidraw_canvas_hint(snap) {
                    auto_shot_note.push_str(&excal_hint);
                }
            }

            // Build compact prompt for this step
            let mut turn_prompt = String::with_capacity(2048);
            // The recent actions may already be in this request, then [DONE] is left out.
            let mut actions_sent = !recent_actions.is_empty() && recovery_note.starts_with("[RESUMED TASK]");
            if let Some(packet) = handoff_packet.take() {
                actions_sent |= !recent_actions.is_empty();
                turn_prompt.push_str(&packet);
                turn_prompt.push('\n');
            }
            if round == 1 {
                turn_prompt.push_str(&format!("USER GOAL: {}\n", input.text));
            } else {
                turn_prompt.push_str(&format!("GOAL: {}\n", input.text));
                if !last_action_report.is_empty() {
                    turn_prompt.push_str(&format!("LAST RESULT:\n{}\n", last_action_report));
                }
            }
            // These conversations survive an interruption, so they already hold the notes and the earlier answers.
            let already_told = !needs_session
                && (matches!(cfg.provider, buadive_core::ProviderKind::Claude) || cfg.provider.is_byok());
            if pinned_hwnd.is_none() && (round == 1 || needs_session) && !already_told {
                let mem_ctx = self.executor.memory.compact_prompt_context(1400);
                if !mem_ctx.is_empty() {
                    turn_prompt.push_str(&mem_ctx);
                }
            }
            if input.is_final
                && let Some((what, to)) = crate::local::drag_names(&input.text)
                && let Some(snap) = last_snap.as_ref()
            {
                // The short list often leaves out the place to drop on, and the AI then measures pictures for it.
                let mut places = String::new();
                for name in [what, to] {
                    let query = self.executor.uia.query_controls(snap.window.hwnd, Vec::new(), Some(name.clone()), 8);
                    let Ok(Ok(found)) = tokio::time::timeout(Duration::from_millis(900), query).await else { continue };
                    for n in found.iter().filter(|n| n.name.to_lowercase().contains(&name)) {
                        let r = &n.rect;
                        places.push_str(&format!("{} \"{}\" x={}..{} y={}..{}\n", n.role,
                            n.name.chars().take(70).collect::<String>(), r.left, r.right, r.top, r.bottom));
                    }
                }
                if !places.is_empty() {
                    turn_prompt.push_str(&format!("[DRAG] Screen positions found for this drag:\n{places}Drag now from the middle of the item. For a column such as a day, use the middle of the column's x and keep the item's own y, unless a time is given. Several places can share a name: pick the one in the same grid as the item, not a small side calendar. No screenshot first.\n"));
                }
            }
            let window = last_snap.as_ref().map_or("", |s| s.window.title.as_str());
            if needs_session {
                told_guides.clear();
            }
            turn_prompt.push_str(&crate::prompt::guides(&input.text, window, cfg.shows_answers_on_screen(), &mut told_guides));
            if input.text.to_lowercase().contains("krillion")
                || last_snap.as_ref().is_some_and(|s| s.window.title.to_lowercase().contains("krillion"))
            {
                turn_prompt.push_str(&format!("{}\n", crate::prompt::KRILLION));
            }
            if crate::local::location_query(&input.text).is_some() {
                turn_prompt.push_str("[LOCATE] Point out the requested file, control or text on the screen. If it is in the UI list, use note with its id now, without a screenshot. Only if it is not listed, take one screenshot and circle it with draw. Do not open or activate the target unless asked. If ambiguous, ask which one. Never claim to have highlighted an unseen target.\n");
            }
            if !pending.is_empty() {
                turn_prompt.push_str("[TASK STACK] Work only on the active goal. Earlier tasks are paused. Return done for this goal only and the runtime will resume them.\n");
            }
            if round == 1 && already_told {
                turn_prompt.push_str(&newest_block(&prior_history, &recent_actions));
            } else if (round == 1 || needs_session) && switched_model.is_none() {
                // Promote any completed background pre-compaction even if rollover was triggered
                // by a task transition or cross-turn continuation!
                if needs_session {
                    if let Some(ready) = precompact_slot.write().take() {
                        compacted_memory = Some(ready);
                    }
                }
                let session_mem = format_session_memory_block(
                    compacted_memory.as_ref(),
                    &prior_history,
                    total_history_turns,
                    &recent_actions,
                    total_actions_count,
                    needs_session || continuous_mode,
                );
                actions_sent |= !recent_actions.is_empty() && (needs_session || continuous_mode);
                if !session_mem.is_empty() {
                    turn_prompt.push_str(&session_mem);
                }
                turn_prompt.push_str(&newest_thing(&prior_history));
                if recovery_note.is_empty() || recovery_note.starts_with("[MOUSE]") {
                    turn_prompt.push_str(&crate::about::facts());
                }
            }
            if let Some(prev) = continuation.filter(|prev| prev.success && input.extends(&prev.latest_input)) {
                turn_prompt.push_str(&format!(
                    "Already executed during this sentence: {}. Continue from the current screen without repeating it.\n",
                    prev.summary
                ));
            }
            if !input.is_final {
                turn_prompt.push_str("[LIVE PARTIAL SPEECH — USER IS STILL SPEAKING MID-SENTENCE]: They often ask for several things in one breath. Do not wait for the rest: plan every part that is clear by now (open, click, play, stop, start a new draft), in order. CRITICAL: NEVER type the user's spoken filler, narration, or meta-speech (e.g. 'You know what...', 'this is what I'm talking about', 'bro') into any search bar or text box! NEVER launch random apps or Google-search incomplete fragments! On a canvas (Paint/Excalidraw/Blender), batch tool select + color + draw together. Only the last few words may be unfinished: plan nothing for those. A new email, chat or page can be opened before you know what goes in it. Do not send, pay, delete or press Enter on a message yet: go on with the next part and do that when they stop speaking. close_tabs needs \"for\": the exact words that asked for it. Do NOT call done until speech finishes.\n");
            }
            if continuous_mode {
                turn_prompt.push_str("[CONTINUOUS MODE — RUN FOREVER UNTIL USER SAYS STOP]: Do NOT call done! Keep the conversation/task going continuously. After sending a message or completing a turn, call wait({\"ms\":15000,\"until_change\":true}) so CV passively watches for the next reply/update (0 wasted turns, instant cancel when user says 'stop'), then respond again.\n");
            }
            turn_prompt.push_str(task_record.note_for_new_words());
            let task_block = task_record.prompt_block(!actions_sent);
            if !task_block.is_empty() {
                turn_prompt.push_str(&task_block);
            }
            if pinned_hwnd.is_none() {
                let (block, image) = crate::ideas::facts(&self.executor.uia, &cfg, &input, &mut told_ideas).await;
                turn_prompt.push_str(&block);
                pending_images.extend(image);
                if !block.is_empty() && recovery_note.starts_with("[MOUSE]") {
                    recovery_note.clear();
                }
            }
            if let Some(lens_block) = active_lens_prompt.take() {
                turn_prompt.push_str(&lens_block);
            }
            if !steer_notes.is_empty() {
                turn_prompt.push_str(&steer_notes.join("\n"));
                turn_prompt.push('\n');
            }
            if !recovery_note.is_empty() {
                if recovery_note.starts_with('[') {
                    turn_prompt.push_str(&recovery_note);
                    turn_prompt.push('\n');
                } else {
                    turn_prompt.push_str(&format!("[RECOVERY]: {}\n", recovery_note));
                }
                recovery_note.clear();
            }
            if !auto_shot_note.is_empty() {
                turn_prompt.push_str(&auto_shot_note);
            }
            if let Some(ref snap) = last_snap {
                if let Some(notes_ctx) =
                    app_notes.context_for_app(&snap.window.process_name, &snap.window.title)
                {
                    turn_prompt.push_str(&notes_ctx);
                    turn_prompt.push('\n');
                }
                if buadive_cursor::ignores_our_input(snap.window.hwnd) {
                    turn_prompt.push_str("[ADMIN WINDOW] Windows ignores your clicks and keys in this window. Do what you can elsewhere, else tell the user what to press there with \"need\":\"screen\".\n");
                }
                turn_prompt.push_str("\nCURRENT SCREEN UIA DOM:\n");
                turn_prompt.push_str(&snap.to_compact_prompt(90));
            }
            turn_prompt.push_str("\nReply with ONE JSON object for the next action (or {\"done\":\"<verified summary>\"} only after the action actually succeeded):");

            let cli_cold_turn = !providers.is_cli_warm(&cfg.provider).await;
            let cli_boot_turn_label = cli_cold_turn
                .then(|| ProviderEngine::cli_startup_label(&cfg.provider))
                .flatten();
            {
                let mut st = self.live_status.write();
                // A canvas preview gives the planner context. Only a post-action check is verification.
                st.activity = if std::mem::take(&mut verification_frame) {
                    Activity::Verifying
                } else if cli_boot_turn_label.is_some() {
                    Activity::StartingCli
                } else {
                    Activity::Thinking
                };
                st.action_flash = None;
                st.thinking_text = if st.activity == Activity::Verifying {
                    "Checking that it worked".into()
                } else if st.activity == Activity::Thinking {
                    // Without a known verb the notch says "Thinking".
                    crate::reply::doing(&input.text)
                } else {
                    String::new()
                };
                st.status_text = if let Some(lbl) = cli_boot_turn_label {
                    lbl.to_string()
                } else {
                    format!("Step {step} · {:?}", st.activity)
                };
            }

            let paint_plan = matches!(cfg.provider, buadive_core::ProviderKind::Codex)
                && last_snap.as_ref().is_some_and(|s| s.window.process_name.eq_ignore_ascii_case("mspaint.exe"))
                && drawing_request(&input.text);
            let reviewing_paint = paint_plan && verify_passes > 0 && !pending_images.is_empty();
            if reviewing_paint {
                turn_prompt = format!("Review only. Goal: {}\nExecuted: {}\n{}\nReturn one JSON object. Do not repeat the drawing.",
                    input.text, last_action_report, auto_shot_note.lines().next().unwrap_or(""));
            }
            // Honor the user's chosen reasoning effort directly (no silent Low -> Medium slowdown!).
            let turn_effort = cfg.reasoning_effort;
            let native_form = cfg.provider == buadive_core::ProviderKind::Antigravity
                && pending_images.is_empty() && last_snap.as_ref().is_some_and(|snap| {
                    let goal = input.text.to_ascii_lowercase();
                    !snap.nodes.iter().any(|n| n.role == "doc")
                        && snap.nodes.iter().any(|n| matches!(n.role.as_str(), "edit"|"chk"|"combo"))
                        && ["type ", "click ", "toggle ", "select "].iter().any(|v|goal.contains(v))
                        && !["open ", "launch ", "switch ", "draw ", "paste ", "file ", "search "]
                            .iter().any(|v|goal.contains(v))
                });
            let (turn_model_ref, is_escalated_turn) =
                escalation.select_turn_model(&cfg.model, &rescue_model);
            let turn_model = turn_model_ref.to_string();
            if is_escalated_turn {
                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(
                        step,
                        TraceEventKind::StatusUpdate,
                        format!("Escalated 1 turn → {turn_model}"),
                        format!(
                            "Stuck streak detected; running one recovery turn on {} before returning to {}.",
                            turn_model, cfg.model
                        ),
                    ),
                );
            }
            saw_visual_on_last_turn = !pending_images.is_empty();
            let req = TurnRequest {
                system_prompt: if native_form {
                    crate::prompt::controls_prompt().to_string()
                } else if reviewing_paint {
                    crate::prompt::PAINT_REVIEW.to_string()
                } else if paint_plan {
                    crate::prompt::PAINT_PLAN.to_string()
                } else {
                    // The same words as the spare conversation was started with, or all of them are sent again.
                    build_turn_system_prompt(&cfg, &turn_model, turn_effort)
                },
                prompt: turn_prompt,
                images: std::mem::take(&mut pending_images),
                model: turn_model,
                effort: turn_effort,
                new_session: needs_session || is_escalated_turn,
            };

            needs_session = is_escalated_turn;
            used_provider = true;
            provider_turns_in_session += 1;
            model_calls_count += 1;
            let turn_plan_rev = exec_gate.next_plan_revision();
            crate::opening::heard(&input.text, true);
            let stream_enabled = cfg.streaming_execution
                && ProviderEngine::capabilities(&cfg.provider).supports_streaming_actions;
            let (delta_tx, mut delta_rx) = mpsc::unbounded_channel::<TurnDelta>();
            let status_arc = Arc::clone(&self.live_status);
            let traces_stream = self.traces.clone();
            let run_id_stream = run_id.clone();
            let stream_started = started;
            status_arc.write().draft_text.clear();
            // Only stream answers that will not be held back for more speech or a game still in play.
            let stream_answer = (cfg.shows_answers_on_screen() || cfg.voice.speak_answers) && input.is_final && !continuous_mode
                && !last_snap.as_ref().is_some_and(|s| should_reject_premature_chess_done(s, &input.text));
            let (stream_act_tx, mut stream_act_rx) = mpsc::unbounded_channel::<buadive_providers::StreamedAction>();
            let stream_watcher = tokio::spawn(async move {
                let mut json = String::new();
                let mut answer = String::new();
                let mut parser = StreamingActionParser::new();
                let mut first_out = false;
                let mut first_cmd = false;
                while let Some(d) = delta_rx.recv().await {
                    if status_arc.read().activity == Activity::StartingCli {
                        status_arc.write().activity = Activity::Thinking;
                    }
                    if let TurnDelta::Text(t) = d {
                        if !first_out && !t.trim().is_empty() {
                            first_out = true;
                            let ms = stream_started.elapsed().as_millis() as u64;
                            traces_stream.update_metrics(&run_id_stream, |m| {
                                m.first_output_ms.get_or_insert(ms);
                            });
                        }
                        if stream_answer && answer.len() <= 16_384 {
                            answer.push_str(&t);
                            if let Some(text) = partial_answer(&answer) {
                                status_arc.write().draft_text = crate::lesson::draft(&text);
                            }
                        }
                        if json.len() <= 4096 {
                            json.push_str(&t);
                            if let Some(plan) = public_plan(&json) {
                                status_arc.write().thinking_text = plan;
                            }
                        }
                        if stream_enabled && !parser.has_failed() {
                            for ev in parser.push_chunk(&t) {
                                match ev {
                                    StreamParseEvent::Thought(th) => {
                                        status_arc.write().thinking_text = th;
                                    }
                                    StreamParseEvent::Action(act) => {
                                        if !first_cmd {
                                            first_cmd = true;
                                            let ms = stream_started.elapsed().as_millis() as u64;
                                            traces_stream.update_metrics(&run_id_stream, |m| {
                                                m.first_valid_command_ms.get_or_insert(ms);
                                            });
                                        }
                                        let _ = stream_act_tx.send(act);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            });

            // Race model turn against live user-steer interrupt, cancel, and validated streamed actions!
            let turn_started_final = input.is_final;
            let turn_started_words = input.word_count;
            let planned_for = input.clone();
            let mut plan_revised = false;
            let turn_is_verify = self.live_status.read().activity == Activity::Verifying;
            let turn_future = providers
                .send_turn(&cfg.provider, cfg.api(), &req, Some(delta_tx));
            tokio::pin!(turn_future);

            // The quick brain is asked at the same time. If it is sure first, its press replaces this plan.
            // It sees no pictures, so what the user circled or shows is not for it.
            let quick_ask = (pinned_hwnd.is_none() && req.images.is_empty() && last_action_report.is_empty() && !continuous_mode
                && task_record.steps().1 < 2 && !input.text.contains(CORRECTION_MARK) && providers.quick.is_on(&cfg))
                .then(|| crate::quick::ask(&input, last_snap.as_ref()?)).flatten();
            let mut quick_waiting = quick_ask.is_some();
            let quick_pick = async {
                match &quick_ask {
                    Some(ask) => providers.quick.pick(&cfg, ask).await,
                    None => (None, String::new()),
                }
            };
            tokio::pin!(quick_pick);
            let mut quick_press: Option<crate::local::LocalLaunch> = None;

            let mut interrupted_by_steer: Option<SteerEvent> = None;
            let mut restarted_for_steer = false;
            let mut dom_changed_mid_turn = false;
            let mut streamed_batch_reports: Vec<String> = Vec::new();
            let mut last_opened: Option<String> = None;
            let mut streamed_so_far = 0u64;
            let mut all_proven = true;
            // The screen this plan is made on. Its numbers mean nothing on a later screen.
            let plan_snap = last_snap.clone();
            // Steps run in order: once one has to wait for the whole plan, so do the ones after it.
            let mut stream_open = true;
            let mut stream_failed = false;
            let mut stream_error: Option<(PlannedStep, String)> = None;
            let mut streamed_steps: Vec<crate::proof::Step> = Vec::new();
            let mut stream_guard = crate::plan_guard::WindowPinnedStreamGuard::new(
                last_snap.as_ref().map_or(0, |s| s.window.hwnd),
            );
            let provider_started = Instant::now();
            let slow_turn = tokio::time::sleep(std::time::Duration::from_secs(6));
            tokio::pin!(slow_turn);
            let mut slow_shown = false;
            let turn_res = loop {
                if self.hub.is_cancelled() {
                    let cancel_t0 = Instant::now();
                    let _ = emergency_release_all_inputs();
                    exec_gate.on_cancel();
                    let bg_p = providers.clone();
                    let bg_k = cfg.provider.clone();
                    tokio::spawn(async move {
                        bg_p.cancel_inflight(&bg_k).await;
                    });
                    let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                    self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                    break None;
                }
                tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => {
                        let cancel_t0 = Instant::now();
                        let _ = emergency_release_all_inputs();
                        exec_gate.on_cancel();
                        let bg_p = providers.clone();
                        let bg_k = cfg.provider.clone();
                        tokio::spawn(async move {
                            bg_p.cancel_inflight(&bg_k).await;
                        });
                        let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                        self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                        break None;
                    }
                    res = &mut turn_future => break Some(res),
                    Some(s_act) = stream_act_rx.recv(), if stream_enabled && pinned_hwnd.is_none() => {
                        streamed_so_far += 1;
                        let mut s_act = s_act;
                        crate::ahead::settle_target(&mut s_act.step, plan_snap.as_ref(), last_snap.as_ref());
                        crate::research::instead(&mut s_act.step, &input.text, researched(&task_record));
                        let still_in_front = || foreground_hwnd() == last_snap.as_ref().map(|s| s.window.hwnd);
                        let early = !last_snap.as_ref().is_some_and(is_canvas_app_snap)
                            && crate::ahead::may_start_early(
                                &s_act.step, last_snap.as_ref(), !streamed_batch_reports.is_empty(), planned_for.is_final)
                            && (s_act.step.tool == "click" || still_in_front())
                            && !needs_whole_sentence(
                                &planned_for, &input.text, std::slice::from_ref(&s_act.step), last_snap.as_ref());
                        // The final plan counts its steps from 1. With other numbers a step could run twice.
                        if !stream_open
                            || s_act.seq != streamed_so_far
                            || s_act.is_consequential
                            || !(early || matches!(
                                s_act.step.tool.as_str(), "open_url" | "open_app" | "switch_tab" | "list_apps"))
                            || stream_guard.should_hold_stream_step(&s_act.step)
                        {
                            stream_open = false;
                            continue;
                        }
                        // Safe early streaming dispatch (DIVE2.md §3): executes validated complete
                        // safe navigation/discovery actions as tokens stream in, deduplicated by
                        // (run_id, plan_rev, seq) so the final full response NEVER replays them!
                        let skey = ActionKey {
                            run_id: run_id.clone(),
                            plan_revision: turn_plan_rev,
                            seq: s_act.seq,
                        };
                        let verdict = exec_gate.check_and_commit(&DispatchCheck {
                            key: skey,
                            action_cancel_generation: cancel_epoch,
                            current_cancel_generation: self.hub.cancel_epoch(),
                            action_dom_generation: exec_gate.dom_generation(),
                            provider_ready: true,
                            tool: &s_act.step.tool,
                            args: &s_act.step.args,
                            bound_window: None,
                            current_window: None,
                            consequential_authorized: false,
                        });
                        if verdict != GateVerdict::Allow {
                            stream_open = false;
                            continue;
                        }
                        // The user has the mouse. The rest of the plan waits for them below.
                        if pinned_hwnd.is_none() && cfg.wait_for_my_hands && takes_the_desktop(&s_act.step) && hands.are_busy() {
                            stream_open = false;
                            continue;
                        }
                        // Opening the same thing twice in a row is a slip. It counts as done.
                        let opens = matches!(s_act.step.tool.as_str(), "open_url" | "open_app" | "switch_tab")
                            .then(|| format!("{}:{}", s_act.step.tool, s_act.step.args));
                        if opens.is_some() && opens == last_opened {
                            streamed_batch_reports.push(format!("- {}: already done by the step before it", s_act.step.tool));
                            continue;
                        }
                        last_opened = opens;
                        {
                            stream_guard.note_dispatched(&s_act.step);
                            streamed_actions_count += 1;
                            if !first_dispatch_recorded {
                                first_dispatch_recorded = true;
                                let d_ms = started.elapsed().as_millis() as u64;
                                self.traces.update_metrics(&run_id, |m| m.first_dispatch_ms = Some(d_ms));
                            }
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::StreamAction,
                                    format!("Streamed #{} · {}", s_act.seq, s_act.step.tool),
                                    "",
                                )
                                .with_tool(&s_act.step.tool, crate::replay::with_item(s_act.step.args.clone(), last_snap.as_ref())),
                            );
                            let run = self.executor.execute_observed(
                                &s_act.step.tool,
                                &s_act.step.args,
                                last_snap.as_ref(),
                                &cfg,
                                Look::Arrived,
                                Some(self.hub.clone()),
                            );
                            let ran = tokio::select! {
                                biased;
                                _ = self.hub.cancelled() => {
                                    let _ = emergency_release_all_inputs();
                                    continue;
                                }
                                ran = run => ran,
                            };
                            if let Err(err) = &ran {
                                stream_open = false;
                                stream_failed = true;
                                stream_error = Some((s_act.step.clone(), format!("{err:#}")));
                                streamed_batch_reports.push(format!(
                                    "- {} ERROR: {err:#}. The steps after it were not run.", s_act.step.tool));
                            }
                            if let Ok(exec) = ran {
                                exec_total_ms += exec.duration_ms;
                                // "It" is something newer now.
                                if is_mutating_desktop_tool(&exec.tool) && !matches!(exec.tool.as_str(), "note" | "annotate_screen" | "highlight") {
                                    crate::about::forget_shown();
                                }
                                if is_mutating_desktop_tool(&exec.tool) {
                                    model_executed_actions += 1;
                                }
                                if !first_effect_recorded {
                                    first_effect_recorded = true;
                                    let e_ms = started.elapsed().as_millis() as u64;
                                    self.traces.update_metrics(&run_id, |m| m.first_effect_ms = Some(e_ms));
                                }
                                all_proven &= exec.proven || !is_mutating_desktop_tool(&exec.tool);
                                page_still_opening = exec.still_opening;
                                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                                    &exec.summary, "").with_duration(exec.duration_ms));
                                streamed_batch_reports.push(format!("- {}: {}", exec.tool, exec.output));
                                if takes_the_desktop(&s_act.step) { hands.rest(); }
                                streamed_steps.push(proof_step(&s_act.step, &exec, last_snap.as_ref()));
                                task_record.record_effect(step, &exec.tool, &exec.summary, VerificationState::Executed);
                                plan_log.worked(&planned_for.text, &exec.tool);
                                if let Some(s) = exec.new_snapshot {
                                    self.record_snapshot_visit(&s);
                                    exec_gate.note_dom_refreshed();
                                    stream_guard.on_fresh_observation(s.window.hwnd);
                                    last_snap = Some(s);
                                }
                            }
                        }
                    }
                    (id, who) = &mut quick_pick, if quick_waiting => {
                        quick_waiting = false;
                        // Too late, or no longer what the user said or sees.
                        let still_fits = streamed_so_far == 0 && interrupted_by_steer.is_none() && !dom_changed_mid_turn
                            && foreground_hwnd() == plan_snap.as_ref().map(|s| s.window.hwnd)
                            && !(cfg.wait_for_my_hands && hands.are_busy());
                        let picked = id.is_some();
                        quick_press = id.filter(|_| still_fits)
                            .and_then(|id| crate::quick::press(&id, plan_snap.as_ref()?));
                        let why = match (&quick_press, picked) {
                            (None, true) if !still_fits => ", but the screen or the words had changed",
                            (None, true) => ", but that one needs care, so the main AI does it",
                            _ => "",
                        };
                        self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::LocalDecision,
                            "Quick brain", format!("{who}{why}")).with_duration(provider_started.elapsed().as_millis() as u64));
                        if quick_press.is_some() {
                            providers.quick.pressed();
                            let _ = tokio::time::timeout(Duration::from_millis(300),
                                providers.cancel_inflight(&cfg.provider)).await;
                            break None;
                        }
                    }
                    _ = &mut slow_turn, if !slow_shown => {
                        slow_shown = true;
                        let net = if cfg.network_health_monitoring {
                            providers.network_monitor().probe(false).await
                        } else {
                            providers.network_monitor().snapshot()
                        };
                        let slow_msg = diagnose_slow_turn(
                            provider_started.elapsed().as_millis() as u64,
                            &model_label,
                            &net,
                        );
                        let mut status = self.live_status.write();
                        status.network_badge = net.notch_badge();
                        status.network_prompt = net.user_prompt();
                        status.status_text = slow_msg.clone();
                        status.thinking_text = slow_msg;
                    }
                    ev_res = steer_rx.recv() => {
                        if self.hub.is_cancelled() {
                            let _ = tokio::time::timeout(
                                std::time::Duration::from_millis(800),
                                providers.cancel_inflight(&cfg.provider),
                            )
                            .await;
                            break None;
                        }
                        if let Ok(ev) = ev_res {
                            if ev.is_user_intent() {
                                if self.set_aside(&input, &task_record, &ev) { continue; }
                                let correction = is_explicit_correction(&ev.text);
                                let same_session = ev.session.is_some() && ev.session == input.session;
                                if let Some(change) = agenda::route(&input, &ev) {
                                    transition = Some(change);
                                    let _ = tokio::time::timeout(std::time::Duration::from_millis(800),
                                        providers.cancel_inflight(&cfg.provider)).await;
                                    break None;
                                }
                                question_goes_on |= agenda::goes_on_asking(&input, &ev);
                                plan_revised |= question_goes_on || agenda::revises_plan(&planned_for, &ev);
                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                interrupted_by_steer = Some(input.clone());
                                // Streamed actions already ran, so keep this turn and its reports.
                                let restart_for_revision = plan_revised && streamed_batch_reports.is_empty();
                                let obsolete_tiny_partial = !turn_started_final
                                    && turn_started_words <= 5
                                    && ev.is_final
                                    && input.word_count >= turn_started_words + 4;
                                // If the updated utterance now matches an instant <20ms local fast-path
                                // (e.g. "But can you open LinkedIn" / "Cool so can you go to chess.com")
                                // before Turn 1 has executed anything, preempt the slow LLM call immediately!
                                let preempt_for_local = pinned_hwnd.is_none()
                                    && if last_action_report.is_empty() {
                                        instant_launch(&input, &self.executor.apps).is_some()
                                    } else {
                                        // "Open Notepad" ran while they spoke, "and maximize it" came after it.
                                        input.is_final && !ran_locally.is_empty() && model_executed_actions == 0
                                            && !input.text.contains(CORRECTION_MARK)
                                            && !crate::local::rest_of_chain(
                                                &input.text, &ran_locally, Some(&self.executor.apps)).is_empty()
                                    };
                                if correction || restart_for_revision || obsolete_tiny_partial || preempt_for_local || (!ev.extends(&input) && !same_session) {
                                    // Explicit reversal/correction, local fast-path preemption, or tiny <6w
                                    // partial superseded by full utterance: cancel obsolete turn immediately!
                                    let _ = tokio::time::timeout(
                                        std::time::Duration::from_millis(800),
                                        providers.cancel_inflight(&cfg.provider),
                                    )
                                    .await;
                                    restarted_for_steer = true;
                                    break None;
                                }
                                // Continuous speech or multi-clause follow-up in the same mic session:
                                // let the current plan finish and execute progressive steps immediately!
                                continue;
                            } else if ev.source == SteerSource::DomChange {
                                dom_changed_mid_turn = true;
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(step, TraceEventKind::DomChangeSteer, "DOM Changed (mid-turn)", &ev.text),
                                );
                            }
                        }
                    }
                }
            };
            stream_watcher.abort();
            // Whatever happens to the rest of this plan, the AI must know what already ran.
            if !streamed_batch_reports.is_empty() {
                last_action_report = streamed_batch_reports.join("\n");
            }
            if transition.is_some() { continue; }

            if let Some(press) = quick_press.filter(|_| !self.hub.is_cancelled()) {
                chain.push_back(press);
                chain_for = input.text.clone();
                continue;
            }

            if restarted_for_steer && !self.hub.is_cancelled() {
                if let Some(st_ev) = interrupted_by_steer.take() {
                    recovery_note = format!(
                        "User updated goal mid-flight to: \"{}\". Act immediately on this updated goal.",
                        st_ev.text
                    );
                }
                continue;
            }

            if self.hub.is_cancelled() {
                final_summary = "Cancelled by user.".into();
                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(step, TraceEventKind::RunCancelled, "Run Cancelled", &final_summary),
                );
                break;
            }

            let resp = match turn_res {
                Some(Ok(mut r)) => {
                    r.elapsed_ms = provider_started.elapsed().as_millis() as u64;
                    if turn_is_verify {
                        verify_total_ms += r.elapsed_ms;
                    }
                    offline_attempts = 0;
                    // Clear stale network warning once a real provider turn succeeds cleanly
                    {
                        let mut st = self.live_status.write();
                        st.network_badge = None;
                        st.network_prompt = None;
                    }
                    r
                }
                Some(Err(e)) => {
                    let error = format!("{e:#}");
                    let net = if cfg.network_health_monitoring {
                        providers.network_monitor().probe(true).await
                    } else {
                        providers.network_monitor().snapshot()
                    };
                    let (diag, msg) = diagnose_provider_error(
                        &error,
                        &model_label,
                        cfg.provider.display_name(),
                        &net,
                    );
                    if matches!(
                        diag,
                        FailureDiagnosis::QuotaExceeded
                            | FailureDiagnosis::AuthRequired
                            | FailureDiagnosis::InvalidModel
                    ) {
                        providers.invalidate_readiness(&cfg.provider);
                    }
                    // Plan this turn again. Steps that already ran are reported, never repeated.
                    if cfg.network_health_monitoring && worth_retrying(&diag, offline_attempts) {
                        if !streamed_batch_reports.is_empty() {
                            last_action_report = streamed_batch_reports.join("\n");
                            recovery_note = "[CONNECTION DROPPED] The steps in LAST RESULT already ran. Do not repeat them. Continue with what is left.".into();
                        }
                        offline_attempts += 1;
                        providers.invalidate_readiness(&cfg.provider);
                        model_ready = false;
                        self.retry_offline(offline_attempts, &run_id, step).await;
                        if pinned_hwnd.is_none() { last_snap = None; }
                        round -= 1;
                        continue 'planning;
                    }
                    provider_blocked = matches!(diag, FailureDiagnosis::QuotaExceeded);
                    {
                        let mut st = self.live_status.write();
                        st.network_badge = net.notch_badge();
                        st.network_prompt = net.user_prompt();
                    }
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(step, TraceEventKind::Error, "Provider Error", &msg)
                            .with_duration(provider_started.elapsed().as_millis() as u64),
                    );
                    final_summary = msg;
                    break;
                }
                None => break,
            };

            if let Some(used) = resp.tokens {
                self.traces.update_metrics(&run_id, |m| {
                    m.tokens_new += used.new;
                    m.tokens_cached += used.cached;
                    m.tokens_out += used.out;
                });
            }
            if !resp.thoughts.trim().is_empty() {

                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(
                        step,
                        TraceEventKind::ModelThought,
                        format!("Model Reasoning ({}ms)", resp.elapsed_ms),
                        resp.thoughts.trim(),
                    )
                    .with_duration(resp.elapsed_ms),
                );
            }

            let decision = match extract_decision(&resp.raw_text) {
                Ok(d) => {
                    model_ready = true;
                    providers.mark_ready(
                        &cfg.provider,
                        cfg.api(),
                        &cfg.model,
                        cfg.reasoning_effort,
                        resp.elapsed_ms,
                    );
                    parse_failures = 0;
                    d
                }
                Err(e) => {
                    // ACP can return a quota warning as a successful text completion.
                    if let Some(msg) = provider_limit(&resp.raw_text, cfg.provider.display_name()) {
                        provider_blocked = true;
                        providers.invalidate_readiness(&cfg.provider);
                        self.traces.push_event(&run_id, TraceEvent::new(
                            step, TraceEventKind::Error, "Provider limit", &msg,
                        ).with_duration(resp.elapsed_ms));
                        final_summary = msg;
                        break;
                    }
                    parse_failures += 1;
                    escalation.record_stuck(&rescue_model);
                    if parse_failures >= 2 {
                        final_summary = format!("{} returned two unreadable plans. Try again or switch models.", cfg.provider.display_name());
                        self.traces.push_event(&run_id, TraceEvent::new(
                            step, TraceEventKind::Error, "Invalid model response", &final_summary,
                        ).with_duration(resp.elapsed_ms));
                        break;
                    }
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            TraceEventKind::Error,
                            "Parse Recovery",
                            format!("{e}\nRaw output:\n{}", resp.raw_text),
                        )
                        .with_duration(resp.elapsed_ms),
                    );
                    recovery_note =
                        "Your last response was not valid JSON. Reply ONLY with {\"tool\":\"...\",\"args\":{...}} or {\"done\":\"...\"}."
                            .into();
                    continue;
                }
            };

            let checklist = extract_checklist(&resp.raw_text);
            let ticked = task_record.apply_checklist(checklist.todo, &checklist.finished);
            // Judged by what was there before the steps of this answer.
            let ticked = proof.claim(&mut task_record, &checklist.facts, ticked, plan_snap.as_ref());
            for step in streamed_steps.drain(..) {
                proof.observe(step);
            }
            self.live_status.write().show_parts(&task_record);

            // A CLI may mistake the absence of an in-process canvas for a missing
            // renderer. Recover once, without repeating any already executed action.
            if paint_plan && verify_passes == 0 && !reminded_renderer
                && matches!(&decision, AgentDecision::Done { summary, .. } if missing_draw_tool(summary)) {
                reminded_renderer = true;
                recovery_note = "Return JSON coordinates for the external Rust renderer. The renderer accepts draw_strokes directly. No local tool invocation is needed.".into();
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                    "Requesting drawing geometry", &recovery_note));
                continue;
            }
            match decision {
                AgentDecision::Done { thought, summary, quiet, need } => {
                    if let Some(th) = thought {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::ModelThought, "Plan Thought", th),
                        );
                    }
                    // Reject empty/ellipsis placeholder done responses (e.g. model echoing "...")
                    // so they NEVER pollute session history or skip requested actions!
                    if is_placeholder_done(&summary) {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::StatusUpdate,
                                "Rejected placeholder done",
                                format!("Raw: {}", resp.raw_text.chars().take(240).collect::<String>()),
                            ),
                        );
                        recovery_note = format!(
                            "Invalid placeholder summary '{}'. You MUST execute the remaining tool actions for goal \"{}\" (e.g. snippet, switch_tab, click, type_text) and only return a real verified summary once ALL parts of the goal are finished.",
                            summary.trim(),
                            input.text
                        );
                        continue;
                    }
                    // Reject premature "checkmate/won" claims on Chess.com/Lichess when the live
                    // DOM still shows an active game (no Rematch / Checkmate / Game Over popup)!
                    if !is_clarification_or_incomplete(&summary)
                        && last_snap
                            .as_ref()
                            .is_some_and(|s| should_reject_premature_chess_done(s, &input.text))
                    {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::StatusUpdate,
                                "Rejected premature chess done",
                                &summary,
                            ),
                        );
                        recovery_note = "[GAME NOT OVER]: The Chess game is STILL ACTIVE (no Rematch / Checkmate / Game Over popup in DOM yet)! Do NOT claim checkmate early — inspect the live board image & move list and play your next move IMMEDIATELY!".into();
                        continue;
                    }
                    // If a new user voice/text steer arrived during this turn, don't finish early!
                    if let Some(st_ev) = interrupted_by_steer.take() {
                        recovery_note = format!(
                            "User just added more instruction mid-flight: \"{}\". Continue fulfilling the updated goal.",
                            st_ev.text
                        );
                        continue;
                    }
                    if need == Need::Screen {
                        match go_on_without(&mut task_record, &summary, true, &mut left_at, proof.steps) {
                            Some(note) => recovery_note = note,
                            None => waiting = Some(summary),
                        }
                        continue;
                    }
                    // If the user is STILL mid-sentence (!is_final), wait briefly for the rest of
                    // their sentence before concluding so mid-sentence execution never cuts off!
                    if !input.is_final {
                        if let Some(ev) = rest_of_sentence(&self.hub, &input, steer_rx, Duration::from_millis(900)).await {
                            if !self.set_aside(&input, &task_record, &ev) {
                                if let Some(change) = agenda::route(&input, &ev) {
                                    transition = Some(change);
                                    continue 'planning;
                                }
                                self.apply_steer_event(
                                    &run_id,
                                    step,
                                    &ev,
                                    &mut input,
                                    &mut committed_prefix,
                                    &mut steer_notes,
                                    &mut task_record,
                                );
                                recovery_note = format!(
                                    "User finished speaking: \"{}\". Continue fulfilling the full goal.",
                                    input.text
                                );
                                continue;
                            }
                        }
                    }
                    // In continuous "until I say stop" mode, keep monitoring passively instead of
                    // ending early (unless the model genuinely needs clarification from the user!).
                    if continuous_mode
                        && !self.hub.is_cancelled()
                        && !is_clarification_or_incomplete(&summary)
                    {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::StatusUpdate,
                                "Continuous mode active · watching for next reply",
                                &summary,
                            ),
                        );
                        {
                            let mut st = self.live_status.write();
                            st.publish_reply(&summary);
                            st.begin_tool("watch_dom", &serde_json::Value::Null);
                        }
                        let args = serde_json::json!({"ms": 15000, "until_change": true});
                        let watched = tokio::select! {
                            biased;
                            _ = self.hub.cancelled() => continue,
                            Some(ev) = next_user_intent(steer_rx) => {
                                transition = agenda::route(&input, &ev);
                                if transition.is_none() {
                                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                }
                                continue;
                            }
                            result = self.executor.execute_observed("wait", &args, last_snap.as_ref(), &cfg,
                                true, Some(self.hub.clone())) => result,
                        };
                        if let Ok(exec) = watched {
                            last_action_report = exec.output;
                            if let Some(s) = exec.new_snapshot {
                                last_snap = Some(s);
                            }
                            if exec.aborted_by_user || self.hub.is_cancelled() {
                                final_summary = "Stopped by user.".into();
                                break;
                            }
                        }
                        recovery_note = "Continuous mode is still active until the user says stop. Check the latest messages/screen and continue replying or call wait({\"ms\":15000,\"until_change\":true}) if still waiting.".into();
                        continue;
                    }
                    if !self.hub.is_cancelled()
                        && need == Need::Nothing
                        && let Some(hold) = done_guard.holds_back(&mut task_record, &mut proof, &mut left_at, &summary, last_snap.as_ref(), model_executed_actions)
                    {
                        match hold {
                            Hold::Again(note) => recovery_note = note,
                            Hold::Ask(ask) => waiting = Some(ask),
                        }
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::LocalDecision, "Rejected done with open items", &recovery_note),
                        );
                        continue;
                    }
                    if needs_visual_verify
                        && verify_passes < MAX_VISUAL_VERIFY_PASSES
                        && !self.hub.is_cancelled()
                        && !is_clarification_or_incomplete(&summary)
                    {
                        self.live_status.write().activity = Activity::Verifying;
                        verify_passes += 1;
                        needs_visual_verify = false;
                        // Captures leave our own windows out on Windows, but not on a Mac.
                        if cfg!(target_os = "macos") && let Some(ref c) = self.executor.cursor {
                            c.hide();
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                        if let Some((img, note, detail)) =
                            capture_visual_verify_frame(&self.executor.numbers, verify_passes, MAX_VISUAL_VERIFY_PASSES)
                        {
                            pending_images.clear();
                            pending_images.push(img);
                            verification_frame = true;
                            recovery_note = note;
                            self.set_status_text(format!(
                                "Step {} · Visual verify ({}/{})",
                                step, verify_passes, MAX_VISUAL_VERIFY_PASSES
                            ));
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::StatusUpdate,
                                    format!(
                                        "Visual Verify (360p · {}/{})",
                                        verify_passes, MAX_VISUAL_VERIFY_PASSES
                                    ),
                                    detail,
                                ),
                            );
                            continue;
                        }
                    }
                    if model_executed_actions == 0
                        && need == Need::Nothing
                        && unexecuted_done_rejects == 0
                        && !self.hub.is_cancelled()
                        && should_reject_unexecuted_done(&input.text, &summary)
                        && researched(&task_record) == 0
                    {
                        unexecuted_done_rejects += 1;
                        recovery_note = "You have NOT executed any UI actions yet (0 clicks/scrolls/pastes/edits ran). NEVER claim actions were completed without calling the tools first — emit the actual tool calls for the user's goal now!".into();
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::LocalDecision,
                                "Rejected 0-action hallucinated done",
                                &recovery_note,
                            ),
                        );
                        continue;
                    }
                    // Anti-false-"not on screen" check: before letting the model claim a requested
                    // document/file/control is missing when it only saw truncated UIA text, grab ONE
                    // fast ~35ms 360p Set-of-Mark screenshot + deep 160-node UIA scan to verify visually!
                    if missing_visual_checks == 0
                        && !saw_visual_on_last_turn
                        && pinned_hwnd.is_none()
                        && !self.hub.is_cancelled()
                        && should_visually_verify_missing_claim(&summary)
                        && researched(&task_record) == 0
                    {
                        missing_visual_checks += 1;
                        if let Ok(deep) = self.executor.uia.snapshot_foreground(160).await {
                            last_snap = Some(deep);
                        }
                        let cands = last_snap
                            .as_ref()
                            .map(crate::numbers::build_som_candidates)
                            .unwrap_or_default();
                        if let Ok((shot, applied)) = buadive_cursor::capture_screenshot_with_som(
                            buadive_cursor::ScreenResolution::P360,
                            buadive_cursor::ScreenshotScope::Window,
                            &[],
                            &cands,
                        ) {
                            self.executor.numbers.set_picture(&shot);
                            let legend = if !applied.is_empty() {
                                if let Some(ref s) = last_snap {
                                    self.executor.numbers.set(s.window.hwnd, applied.clone());
                                }
                                format!(" {}", buadive_cursor::format_som_legend(&applied))
                            } else {
                                String::new()
                            };
                            pending_images.clear();
                            pending_images.push(ChatImage {
                                mime_type: shot.mime_type,
                                base64_data: shot.base64_data,
                            });
                            recovery_note = format!(
                                "[VISUAL CHECK BEFORE CLAIMING MISSING]: You claimed a requested document or control was not on screen without checking the live pixels. Inspect this 360p screenshot ({}x{}, origin=({},{}), orig={}x{}) and the refreshed 160-node DOM{}. If the item IS visible on screen, click/download it now using its UIA id, Set-of-Mark number, or its place in this picture as \"px\":[ix,iy]!",
                                shot.img_width,
                                shot.img_height,
                                shot.orig_left,
                                shot.orig_top,
                                shot.orig_width,
                                shot.orig_height,
                                legend
                            );
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::LocalDecision,
                                    "Visual check before accepting 'not on screen'",
                                    format!("Attached 360p SoM screenshot ({}KB) + 160-node deep UIA refresh", (shot.size_bytes + 512) / 1024),
                                ),
                            );
                            continue;
                        }
                    }
                    final_success = need == Need::Nothing && !is_clarification_or_incomplete(&summary);
                    final_quiet = quiet && need == Need::Nothing && task_record.open_items().is_empty() && task_record.is_all_sure();
                    final_summary = if need == Need::Nothing { with_open_items(summary, &task_record) } else { summary };
                    if final_success && !pending.is_empty() {
                        transition = Some(Change::Finished);
                        continue;
                    }
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            if final_success {
                                TraceEventKind::RunCompleted
                            } else {
                                TraceEventKind::StatusUpdate
                            },
                            if final_success { "Done" } else { "Needs Input" },
                            &final_summary,
                        )
                        .with_duration(started.elapsed().as_millis() as u64),
                    );
                    break;
                }

                AgentDecision::Steps { thought, steps }
                    if steps.is_empty() || (!planned_for.is_final && only_looks(&steps)) =>
                {
                    self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                        "No action yet", thought.unwrap_or_default()).with_duration(resp.elapsed_ms));
                    if planned_for.is_final {
                        plan_log.planned_nothing(&planned_for.text);
                    } else {
                        answered = answered.max(agenda::finished_requests(&planned_for.text).len());
                    }
                    if !continuous_mode && input.is_final && plan_log.is_finished(&input.text, &task_record) {
                        final_success = true;
                        final_quiet = true;
                        final_summary = if plan_log.pointed_out() { "Here it is." } else { "Done." }.into();
                        if !pending.is_empty() {
                            transition = Some(Change::Finished);
                            continue;
                        }
                        self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::RunCompleted, "Done", &final_summary)
                            .with_duration(started.elapsed().as_millis() as u64));
                        break;
                    }
                    // More words of the same talk would get the same answer. Asked again once they name another
                    // thing to do, complete this one, or the sentence ends.
                    let asked_so_far = agenda::actions_named(&planned_for.text);
                    let was_cut_off = agenda::ends_in_action(&planned_for.text);
                    while !input.is_final && transition.is_none() {
                        let Some(ev) = rest_of_sentence(&self.hub, &input, steer_rx, Duration::from_millis(1500)).await else { break };
                        if self.set_aside(&input, &task_record, &ev) { continue; }
                        transition = agenda::route(&input, &ev);
                        if transition.is_none() {
                            let before = input.text.clone();
                            self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                            if input.text != before
                                && (was_cut_off || asked_so_far.is_none() || is_explicit_correction(&ev.text)
                                    || agenda::actions_named(&input.text) > asked_so_far)
                            {
                                break;
                            }
                        }
                    }
                    if input.is_final {
                        recovery_note = "Your last plan had no steps and the user has finished speaking. Act on the full goal now, or ask what they mean with {\"done\":\"...\"}.".into();
                    }
                    continue;
                }

                AgentDecision::Steps { thought, mut steps } => {
                    // Judged on the screen the plan was made for. What already ran while the AI was writing counts.
                    let already = streamed_batch_reports.len().min(steps.len());
                    let mut ready = steps_ready(&planned_for, &input.text, &steps, plan_snap.as_ref()).max(already);
                    if ready < steps.len() {
                        // A short pause is not the end of a sentence: "tell Mary I'm..."
                        let mut ended = input.is_final || self.hub.has_ended(&input);
                        if !ended && !does_something(&steps[..ready]) && input.text == planned_for.text {
                            let rest = rest_of_sentence(&self.hub, &input, steer_rx, Duration::from_millis(1200)).await;
                            ended = rest.is_none();
                            if let Some(ev) = rest {
                                transition = agenda::route(&input, &ev);
                                if transition.is_some() {
                                    continue;
                                }
                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                task_record.note_goal(&input);
                                ready = steps_ready(&planned_for, &input.text, &steps, plan_snap.as_ref()).max(already);
                                ended = input.is_final || self.hub.has_ended(&input);
                            }
                        }
                        if ready < steps.len() && !(ended && same_words(&input.text, &planned_for.text)) {
                            // A part ticked off in this answer may be one that is held.
                            task_record.reopen(&ticked);
                            let tools = |steps: &[PlannedStep]| steps.iter().map(|s| s.tool.as_str()).collect::<Vec<_>>().join(", ");
                            let goes_on = does_something(&steps[..ready]);
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::LocalDecision,
                                if goes_on { "Did the part that was ready" } else { "Waited for the whole sentence" },
                                format!("ready: {} | held: {}", tools(&steps[..ready]), tools(&steps[ready..]))));
                            if !goes_on {
                                answered = answered.max(agenda::finished_requests(&planned_for.text).len());
                                recovery_note = "Your last plan was made before the user finished speaking and did not run. Plan again for the full goal.".into();
                                continue;
                            }
                            // The rest is planned again with the words that came since.
                            steps.truncate(ready);
                            recovery_note = "The user went on speaking, so only the steps in LAST RESULT ran. Plan what is left of the full goal.".into();
                        }
                    }
                    // "Open YouTube and..." needs no second look before the next part is clear.
                    if !planned_for.is_final {
                        let asked = agenda::finished_requests(&planned_for.text);
                        if agenda::only_opens(&asked) {
                            answered = answered.max(asked.len());
                        }
                    }
                    // One step for a whole list becomes the steps for each entry.
                    if steps.iter().any(|s| s.tool == "repeat") {
                        match crate::repeat::expand(std::mem::take(&mut steps)) {
                            Ok(all) => steps = all,
                            Err(e) => {
                                task_record.reopen(&ticked);
                                last_action_report = streamed_batch_reports.join("\n");
                                recovery_note = format!("Your repeat step did not run: {e}");
                                continue;
                            }
                        }
                    }
                    steps = crate::lesson::tidy(steps);
                    let looked_up = researched(&task_record);
                    steps.iter_mut().for_each(|s| crate::research::instead(s, &input.text, looked_up));
                    if ends_at_research(&mut steps) {
                        // Nothing after it can know what it found, least of all the answer.
                        task_record.reopen(&ticked);
                    }
                    // The rest was planned for a screen that never came.
                    if stream_failed {
                        task_record.reopen(&ticked);
                        plan_log.failed(&planned_for.text);
                        last_action_report = streamed_batch_reports.join("\n");
                        if let Some((step, why)) = stream_error.take() {
                            match tries.failed(&mut task_record, &what_failed(&step), &why, &step.args.to_string()) {
                                Next::Report => {}
                                Next::Note(note) => recovery_note = note,
                                Next::End => {
                                    final_summary = crate::parts::closing("", &task_record);
                                    break;
                                }
                            }
                        }
                        continue;
                    }
                    if reviewing_paint {
                        let small_stroke_fix = steps.len() == 1
                            && steps[0].tool == "draw_strokes"
                            && crate::executor::parse_draw_strokes_args(&steps[0].args)
                                .is_ok_and(|lines| {
                                    lines.len() <= 5
                                        && lines.iter().map(Vec::len).sum::<usize>() <= 48
                                });
                        let fill_color_fix = !steps.is_empty()
                            && steps.len() <= 24
                            && steps
                                .iter()
                                .all(|s| matches!(s.tool.as_str(), "click" | "snippet" | "done"));
                        let post_export = !steps.is_empty()
                            && steps.len() <= 6
                            && steps.iter().all(|s| {
                                matches!(
                                    s.tool.as_str(),
                                    "snippet" | "hotkey" | "switch_tab" | "window_control" | "done"
                                )
                            });
                        if !post_export
                            && ((!small_stroke_fix && !fill_color_fix)
                                || verify_passes >= MAX_VISUAL_VERIFY_PASSES)
                        {
                            final_summary = "Drawing made. Verification requested another redraw, so I stopped to preserve the canvas.".into();
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                                "Prevented repeated drawing", &final_summary));
                            break;
                        }
                    }
                    if let Some(th) = thought {
                        self.live_status.write().thinking_text = th.clone();
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::ModelThought, "Plan Thought", th)
                                .with_duration(resp.elapsed_ms),
                        );
                    }

                    let mut batch_reports = streamed_batch_reports;
                    let mut aborted = false;

                    // Pre-resolve IDs against the snapshot this batch was planned on so mid-batch
                    // DOM insertions (like Calculator's Expression label) never cause ID shifts!
                    // Execute the ENTIRE planned step sequence through to completion without any
                    // arbitrary step cap (like a coding agent completing the full edit, then verifying once).
                    let pre_batch_snap = last_snap.clone();
                    let batch_steps = if pre_batch_snap.as_ref().and_then(excalidraw_canvas_hint).is_some()
                        && !steps.iter().any(|s| matches!(s.tool.as_str(),"switch_tab"|"open_url"|"focus_window"|"open_app")) {
                        crate::shapes::native(steps, &input.text)
                    } else {steps};
                    let batch_len = batch_steps.len();
                    // Don't transform outlines independently of subsequent bucket fills.
                    if batch_steps.iter().skip_while(|s| s.tool != "draw_strokes").skip(1)
                        .any(|s| matches!(s.tool.as_str(), "click" | "drag" | "draw_strokes")) {
                        paper = None;
                    }
                    let in_static_canvas = pre_batch_snap
                        .as_ref()
                        .is_some_and(|s| is_canvas_app_snap(s));
                    let in_chess_game = pre_batch_snap
                        .as_ref()
                        .is_some_and(is_chess_snap);
                    let batch_has_draw_strokes = batch_steps.iter().any(|s| s.tool == "draw_strokes");
                    let batch_needs_verify = !in_chess_game
                        && is_visual_creation_batch(&batch_steps, in_static_canvas, &input.text)
                        && verify_passes < MAX_VISUAL_VERIFY_PASSES;
                    let step_needs_observe: Vec<bool> = (0..batch_len)
                        .map(|i| {
                            if i + 1 == batch_len {
                                true
                            } else {
                                let next = &batch_steps[i + 1];
                                if next.tool == "done" && input.is_final {
                                    // Batch terminates immediately on the next step — never waste
                                    // 450–1950ms on a CV + UIA snapshot that gets discarded!
                                    return false;
                                }
                                let curr_is_plain_sleep = batch_steps[i].tool == "wait"
                                    && !crate::executor::has_semantic_dom_watch(&batch_steps[i].args)
                                    && !batch_steps[i]
                                        .args
                                        .get("until_change")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false);
                                let curr_navigates = !curr_is_plain_sleep
                                    && matches!(
                                        batch_steps[i].tool.as_str(),
                                        "open_url"
                                            | "switch_tab"
                                            | "open_app"
                                            | "open_path"
                                            | "window_control"
                                            | "focus_window"
                                            | "wait"
                                            | "watch_dom"
                                            | "inspect"
                                    );
                                // Inside Paint/Excalidraw/Figma/Blender, toolbar buttons stay fixed
                                // across clicks/draws — execute the entire drawing + fill batch in
                                // ONE fluid sweep and observe/verify ONCE at the end!
                                if in_static_canvas
                                    && !curr_navigates
                                    && !matches!(next.tool.as_str(), "screenshot" | "snippet")
                                {
                                    return false;
                                }
                                if !crate::plan_guard::StepExpectation::from_step(&batch_steps[i])
                                    .is_empty()
                                {
                                    return true;
                                }
                                if crate::plan_guard::is_download_or_popup_trigger(
                                    &batch_steps[i],
                                    pre_batch_snap.as_ref(),
                                ) {
                                    // Never skip post-action observation on download icons, dropdowns,
                                    // or raw browser (x,y) clicks — a Downloads flyout or layout shift
                                    // can cover or move the next click immediately!
                                    return true;
                                }
                                if crate::plan_guard::can_quick_click_next(
                                    &batch_steps[i],
                                    next,
                                    pre_batch_snap.as_ref(),
                                ) {
                                    return false;
                                }
                                let next_needs_dom = next.args.get("id").is_some()
                                    || next.args.get("one_of").is_some()
                                    || next.args.get("name").is_some()
                                    || matches!(next.tool.as_str(), "screenshot" | "snippet");
                                next_needs_dom || curr_navigates
                            }
                        })
                        .collect();

                    // Pause background DOM event snapshots while tools execute so they NEVER queue
                    // ahead of `uia.invoke`/`uia.focus`/`snapshot_foreground` on Chromium's STA thread!
                    if let Some(ref flag) = self.dom_watch_flag {
                        flag.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                    // Do NOT wrap the whole batch in BatchCursorScope: each atomic click (<2ms),
                    // scroll (<0.1ms), and Blender hotkey (~25ms) saves & restores the user's
                    // physical cursor immediately so the user keeps full independent cursor control!
                    let one_part = task_record.steps().1 <= 1;
                    let look_before_done = needs_a_look(&batch_steps, task_record.steps().1);
                    let risky = batch_steps.iter().any(cannot_be_undone);
                    let mut later_steps: std::collections::VecDeque<PlannedStep> = batch_steps.iter().skip(1).cloned().collect();
                    if page_still_opening {
                        let next = batch_steps.iter().enumerate().find(|(at, _)| !exec_gate.already_executed(&ActionKey {
                            run_id: run_id.clone(),
                            plan_revision: turn_plan_rev,
                            seq: (at + 1) as u64,
                        }));
                        // A named control is waited for below. Anything else needs the finished page.
                        if !next.is_some_and(|(_, step)| step.tool == "done") {
                            page_still_opening = false;
                            if !next.is_some_and(|(_, step)| crate::ahead::names_its_target(step)) {
                                tokio::select! {
                                    _ = self.hub.cancelled() => {}
                                    _ = self.executor.settle_page(&mut last_snap) => {}
                                }
                            }
                        }
                    }
                    // A lesson showed everything already, so its last words need only the notch.
                    let mut taught = false;
                    for (idx, mut planned) in batch_steps.into_iter().enumerate() {
                        let next_step = later_steps.pop_front();
                        // Never replay an action that already executed incrementally during streaming!
                        let step_seq = (idx + 1) as u64;
                        let step_key = ActionKey {
                            run_id: run_id.clone(),
                            plan_revision: turn_plan_rev,
                            seq: step_seq,
                        };
                        if exec_gate.already_executed(&step_key) {
                            continue;
                        }
                        let paused = pinned_hwnd.is_none() && cfg.wait_for_my_hands && takes_the_desktop(&planned)
                            && self.wait_for_the_users_hands(&mut hands, &input, steer_rx).await;
                        if paused && !self.hub.is_cancelled() {
                            let now = self.executor.uia.snapshot_foreground(90).await.ok();
                            let same = last_snap.as_ref().zip(now.as_ref()).is_some_and(|(old, now)| !moved_on(old, now));
                            last_snap = now;
                            exec_gate.note_dom_refreshed();
                            if !same {
                                task_record.reopen(&ticked);
                                recovery_note = format!(
                                    "The user used the mouse or keyboard in between, and the screen is different now. The last {} planned steps were not run. Look at it and go on from there, without undoing what they did.",
                                    batch_len - idx
                                );
                                break;
                            }
                        }
                        crate::ahead::settle_target(&mut planned, plan_snap.as_ref(), last_snap.as_ref());
                        if planned.tool != "done" {
                            let cur_win = last_snap.as_ref().map(|s| WindowBinding {
                                hwnd: s.window.hwnd,
                                process_name: s.window.process_name.clone(),
                                title: s.window.title.clone(),
                            });
                            let bound_win = task_record
                                .bound_target
                                .as_ref()
                                .filter(|t| t.valid)
                                .map(|t| t.to_window_binding());
                            let verdict = exec_gate.check_and_commit(&DispatchCheck {
                                key: step_key,
                                action_cancel_generation: cancel_epoch,
                                current_cancel_generation: self.hub.cancel_epoch(),
                                action_dom_generation: exec_gate.dom_generation(),
                                provider_ready: model_ready,
                                tool: &planned.tool,
                                args: &planned.args,
                                bound_window: bound_win.as_ref(),
                                current_window: cur_win.as_ref(),
                                consequential_authorized: task_record
                                    .draft
                                    .as_ref()
                                    .map_or(true, |d| !d.held_by_user),
                            });
                            match verdict {
                                GateVerdict::Allow => {
                                    if pinned_hwnd.is_none()
                                        && buadive_providers::needs_a_yes(&planned.tool, &planned.args, !cfg.confirm_dialog_enabled)
                                    {
                                        if let Some(ref handler) = self.confirm_handler {
                                            let h = Arc::clone(handler);
                                            // The steps before this one may have changed what will be sent.
                                            let now = crate::ask::look(&self.executor.uia).await
                                                .filter(|n| last_snap.as_ref().is_none_or(|l| l.window.hwnd == n.window.hwnd));
                                            let ask = crate::ask::Ask::new(&planned.tool, &planned.args, last_snap.as_ref(), now.as_ref());
                                            let consent = tokio::task::spawn_blocking(move || h(&ask))
                                            .await
                                            .unwrap_or(Consent::No);
                                            hands.rest();
                                            if consent == Consent::Talking {
                                                task_record.reopen(&ticked);
                                                recovery_note = format!(
                                                    "\"{}\" was not done yet, only because the user was still talking. Take in their new words first. It is not refused: plan it again when everything is right.",
                                                    crate::executor::action_caption(&planned.tool, &planned.args)
                                                );
                                                break;
                                            }
                                            if consent == Consent::No {
                                                // They said no to this part, not to the others.
                                                task_record.reopen(&ticked);
                                                let hint = format!("{} {}", crate::executor::action_caption(&planned.tool, &planned.args), planned.args);
                                                if let Some(note) = task_record.go_on_without(&hint, "you said no", false) {
                                                    recovery_note = format!("The user said no to \"{}\". Never ask for it again. {note}",
                                                        crate::executor::action_caption(&planned.tool, &planned.args));
                                                    break;
                                                }
                                                verification_state = VerificationState::Blocked;
                                                final_success = false;
                                                final_summary = "I did not do it.".into();
                                                self.traces.push_event(
                                                    &run_id,
                                                    TraceEvent::new(
                                                        step,
                                                        TraceEventKind::LocalDecision,
                                                        "Confirm dialog denied",
                                                        &final_summary,
                                                    ),
                                                );
                                                aborted = true;
                                                break;
                                            }
                                        }
                                    }
                                }
                                GateVerdict::RejectStaleGeneration { .. } => {
                                    aborted = true;
                                    break;
                                }
                                GateVerdict::RejectDuplicate(_) => continue,
                                GateVerdict::HoldNavigationBarrier { reason }
                                | GateVerdict::HoldAuthorizationRequired { reason }
                                | GateVerdict::HoldUncertainDelivery { reason } => {
                                    recovery_note = reason;
                                    break;
                                }
                                GateVerdict::RejectWindowChanged { expected, actual } => {
                                    recovery_note = format!(
                                        "Active window changed from '{}' to '{}'; inspect current screen before acting.",
                                        expected, actual
                                    );
                                    break;
                                }
                                GateVerdict::HoldReadinessUnknown => {
                                    aborted = true;
                                    break;
                                }
                            }
                        }
                        let mut hard_redirect = false;
                        while let Ok(ev) = steer_rx.try_recv() {
                            if ev.is_user_intent() {
                                if paused && agenda::is_continue(&ev.text) { continue; }
                                if self.set_aside(&input, &task_record, &ev) { continue; }
                                if is_explicit_correction(&ev.text) {
                                    hard_redirect = true;
                                }
                                if let Some(change) = agenda::route(&input, &ev) {
                                    transition = Some(change);
                                    continue 'planning;
                                }
                                question_goes_on |= agenda::goes_on_asking(&input, &ev);
                                plan_revised |= question_goes_on || agenda::revises_plan(&planned_for, &ev);
                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                interrupted_by_steer = Some(input.clone());
                            }
                        }
                        if hard_redirect {
                            break;
                        }
                        if plan_revised {
                            recovery_note = format!(
                                "The user changed the request, so the last {} planned steps were not run. Updated goal: \"{}\". Plan again from the current screen, without repeating finished steps.",
                                batch_len - idx, input.text
                            );
                            // Queued steps may have skipped observation, so look again before planning.
                            if pinned_hwnd.is_none() { last_snap = None; }
                            break;
                        }
                        if interrupted_by_steer.is_some() || !input.is_final {
                            // Never type unstable half-heard ASR text mid-sentence into diagram boxes
                            // or compositors! Wait briefly for speech to finalize before typing labels.
                            if !input.is_final
                                && planned.tool == "type_text"
                                && last_snap.as_ref().is_some_and(is_canvas_app_snap)
                            {
                                if let Ok(Ok(ev)) = tokio::time::timeout(
                                    std::time::Duration::from_millis(450),
                                    steer_rx.recv(),
                                )
                                .await
                                {
                                    if ev.is_user_intent() && !self.set_aside(&input, &task_record, &ev) {
                                        if let Some(change) = agenda::route(&input, &ev) {
                                            transition = Some(change);
                                            continue 'planning;
                                        }
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                    }
                                }
                                recovery_note = format!(
                                    "Wait until speech finishes before typing canvas text labels so half-heard words aren't typed. Latest cumulative goal: \"{}\".",
                                    input.text
                                );
                                break;
                            }
                            if planned.tool == "done" {
                                recovery_note = format!(
                                    "The user is still speaking. Cumulative goal so far: \"{}\". Do NOT call done yet; act on the latest chunk or continue.",
                                    input.text
                                );
                                break;
                            }
                            if planned.tool == "wait" {
                                if let Ok(Ok(ev)) = tokio::time::timeout(
                                    std::time::Duration::from_millis(140),
                                    steer_rx.recv(),
                                )
                                .await
                                {
                                    if ev.is_user_intent() && !self.set_aside(&input, &task_record, &ev) {
                                        if let Some(change) = agenda::route(&input, &ev) {
                                            transition = Some(change);
                                            continue 'planning;
                                        }
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                    }
                                }
                                recovery_note = format!(
                                    "Do NOT use wait while the user is speaking! Act immediately on what they've said so far (focus/click/screenshot 144p/type completed clause): \"{}\"",
                                    input.text
                                );
                                break;
                            }
                        }
                        // If the DOM already changed mid-turn, convert ONLY a standalone (`idx == 0`)
                        // non-semantic `wait` into instant `inspect {}`. NEVER convert a chained
                        // post-action `wait` (`idx > 0`, e.g. `type_text -> wait_for`) or any
                        // semantic `wait_for`/`wait_gone`/`watch_*` trigger!
                        if should_convert_mid_turn_wait(dom_changed_mid_turn, idx, &planned) {
                            planned.tool = "inspect".into();
                            planned.args = serde_json::json!({});
                            dom_changed_mid_turn = false;
                        }
                        if self.hub.is_cancelled() {
                            aborted = true;
                            break;
                        }
                        if planned.tool == "done" {
                            if continuous_mode && !self.hub.is_cancelled() {
                                recovery_note = "Continuous mode is active until the user says stop — do NOT call done; call wait({\"ms\":15000,\"until_change\":true}) to watch for the next reply!".into();
                                break;
                            }
                            if last_snap
                                .as_ref()
                                .is_some_and(|s| should_reject_premature_chess_done(s, &input.text))
                            {
                                recovery_note = "[GAME NOT OVER]: The Chess game is STILL ACTIVE (no Rematch / Checkmate / Game Over popup in DOM yet)! Inspect the live board and play your next move IMMEDIATELY!".into();
                                break;
                            }
                            let claimed = planned.args.get("summary").and_then(|v| v.as_str()).unwrap_or("");
                            let need = Need::of(&planned.args);
                            if need == Need::Screen && !claimed.trim().is_empty() {
                                match go_on_without(&mut task_record, claimed, true, &mut left_at, proof.steps) {
                                    Some(note) => recovery_note = note,
                                    None => waiting = Some(claimed.to_string()),
                                }
                                break;
                            }
                            // Sending, or typing that may have gone elsewhere, was planned blind. Look first.
                            // When the PC saw every step work, there is nothing left to look for.
                            let seen_to_work = one_part && all_proven && !risky;
                            if look_before_done && !seen_to_work
                                || batch_reports.iter().any(|r| r.contains(crate::executor::NO_TEXT_BOX)
                                    || r.contains(crate::executor::SAME_AS_BEFORE))
                            {
                                // What the last step did was not read yet.
                                if pinned_hwnd.is_none() && proof.is_blind() { last_snap = None; }
                                recovery_note = "Not done yet: look at the screen now. Is it really in the right place, and sent if they asked for that? If not, put it right. Then finish.".into();
                                break;
                            }
                            if !self.hub.is_cancelled()
                                && need == Need::Nothing
                                && let Some(hold) = done_guard.holds_back(&mut task_record, &mut proof, &mut left_at, claimed, last_snap.as_ref(), model_executed_actions)
                            {
                                match hold {
                                    Hold::Again(note) => recovery_note = note,
                                    Hold::Ask(ask) => waiting = Some(ask),
                                }
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(step, TraceEventKind::LocalDecision, "Rejected done with open items", &recovery_note),
                                );
                                break;
                            }
                            if needs_visual_verify
                                && verify_passes < MAX_VISUAL_VERIFY_PASSES
                                && !self.hub.is_cancelled()
                            {
                                self.live_status.write().activity = Activity::Verifying;
                                verify_passes += 1;
                                needs_visual_verify = false;
                                // Captures leave our own windows out on Windows, but not on a Mac.
                                if cfg!(target_os = "macos") && let Some(ref c) = self.executor.cursor {
                                    c.hide();
                                }
                                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                                if let Some((img, note, detail)) = capture_visual_verify_frame(
                                    &self.executor.numbers,
                                    verify_passes,
                                    MAX_VISUAL_VERIFY_PASSES,
                                ) {
                                    pending_images.clear();
                                    pending_images.push(img);
                                    verification_frame = true;
                                    recovery_note = note;
                                    self.set_status_text(format!(
                                        "Step {} · Visual verify ({}/{})",
                                        step, verify_passes, MAX_VISUAL_VERIFY_PASSES
                                    ));
                                    self.traces.push_event(
                                        &run_id,
                                        TraceEvent::new(
                                            step,
                                            TraceEventKind::StatusUpdate,
                                            format!(
                                                "Visual Verify (360p · {}/{})",
                                                verify_passes, MAX_VISUAL_VERIFY_PASSES
                                            ),
                                            detail,
                                        ),
                                    );
                                    break;
                                }
                            }
                            final_summary = planned
                                .args
                                .get("summary")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Completed.")
                                .to_string();
                            // Reject hallucinated 0-action `done` on cheap low-reasoning models when
                            // the user explicitly asked for interactive UI actions (click/scroll/type/
                            // draw/paste/copy) and the model has executed ZERO desktop actions yet.
                            if model_executed_actions == 0
                                && need == Need::Nothing
                                && unexecuted_done_rejects == 0
                                && !self.hub.is_cancelled()
                                && should_reject_unexecuted_done(&input.text, &final_summary)
                            {
                                unexecuted_done_rejects += 1;
                                recovery_note = "You have NOT executed any UI actions yet (0 clicks/scrolls/edits ran). NEVER claim actions were completed without calling the tools first — emit the actual tool calls for the user's goal now!".into();
                                break;
                            }
                            // If a canvas visual review admits an uncolored/unfinished part while we still
                            // have polish budget left, reject premature `done` and finish it cleanly!
                            let admits_unfinished = {
                                let low = final_summary.to_ascii_lowercase();
                                ["remains uncolored", "still uncolored", "uncolored", "not yet colored", "still unfilled", "half finished", "still missing"]
                                    .iter()
                                    .any(|p| low.contains(p))
                            };
                            if admits_unfinished
                                && last_snap.as_ref().is_some_and(is_canvas_app_snap)
                                && verify_passes < MAX_VISUAL_VERIFY_PASSES
                                && !self.hub.is_cancelled()
                            {
                                recovery_note = format!(
                                    "You reported an unfinished part ('{}'). Finish coloring/fixing that remaining part in ONE clean batch now before calling done!",
                                    final_summary
                                );
                                break;
                            }
                            final_success = need == Need::Nothing && !is_clarification_or_incomplete(&final_summary);
                            final_quiet = (taught || planned.args.get("quiet").and_then(|v| v.as_bool()) == Some(true))
                                && task_record.open_items().is_empty() && task_record.is_all_sure();
                            if need == Need::Nothing && !is_placeholder_done(&final_summary) {
                                final_summary = with_open_items(final_summary, &task_record);
                            }
                            if final_success && !pending.is_empty() && !is_placeholder_done(&final_summary) {
                                transition = Some(Change::Finished);
                                continue 'planning;
                            }
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(step, TraceEventKind::RunCompleted, if final_success { "Done" } else { "Needs Input" }, &final_summary),
                            );
                            aborted = true;
                            break;
                        }

                        // A watch may resolve to different buttons on the final round.
                        // Bind only after the watch, never to an ID from before submission.
                        if planned.tool == "click" {
                            if let Some(names) = planned.args.get("one_of").and_then(|v| v.as_str()) {
                                let target = last_snap.as_ref().filter(|snap| {
                                    pre_batch_snap.as_ref().is_some_and(|pre| pre.window.hwnd == snap.window.hwnd)
                                }).and_then(|snap| crate::executor::enabled_button(snap, names));
                                let Some(node) = target else {
                                    batch_reports.push(format!("No unique enabled button for {names}. Inspect the current UI."));
                                    break;
                                };
                                planned.args = serde_json::json!({"id":node.id, "name":node.name});
                            }
                        }

                        if planned.tool == "draw_strokes" {
                            if let Some(bounds) = paper {
                                crate::executor::fit_paper(&mut planned.args, bounds);
                            }
                        }
                        // Loop guard check (allow repeated passive `wait`/`watch_dom` monitors in continuous mode)
                        let is_passive_watch = continuous_mode
                            && matches!(planned.tool.as_str(), "wait" | "watch_dom")
                            && (planned.args.get("until_change").and_then(|v| v.as_bool()).unwrap_or(false)
                                || planned.args.get("watch_text").is_some()
                                || planned.args.get("wait_for").is_some()
                                || planned.args.get("wait_gone").is_some()
                                || planned.args.get("watch_id").is_some()
                                || planned.args.get("watch_name").is_some());
                        let sig = format!("{}:{}", planned.tool, planned.args);
                        if sig == last_tool_sig && !is_passive_watch {
                            repeat_count += 1;
                            if repeat_count >= 2 {
                                escalation.record_stuck(&rescue_model);
                                recovery_note = format!(
                                    "Repeated '{}' with no progress. Try a different element, hotkey, coordinate click, or screenshot(resolution=\"480p\").",
                                    planned.tool
                                );
                            }
                        } else if !is_passive_watch {
                            last_tool_sig = sig;
                            repeat_count = 0;
                        }

                        // Recording and the camera run only when the user's own words ask for them.
                        let mut consent = None;
                        if crate::eyes::needs_consent(&planned.tool) {
                            match crate::eyes::check(&planned.tool, &task_record) {
                                Ok(given) => consent = Some(given),
                                Err(question) => {
                                    task_record.reopen(&ticked);
                                    if let Some(question) = question {
                                        task_record.asked = Some((planned.tool.clone(), task_record.source_utterances.len()));
                                        final_success = false;
                                        final_quiet = false;
                                        final_summary = question.into();
                                        self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                                            "Needs Input", question));
                                        aborted = true;
                                    } else {
                                        batch_reports.push(format!(
                                            "- {} ERROR: refused, because the user did not ask for it. Go on without it.", planned.tool));
                                    }
                                    break;
                                }
                            }
                        }

                        self.set_status_text(if consent.is_some() {
                            crate::executor::action_label(&planned.tool).to_owned()
                        } else {
                            format!("Step {} · {}", step, planned.tool)
                        });
                        {
                            let mut st = self.live_status.write();
                            st.begin_tool(&planned.tool, &planned.args);
                        }
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::ToolCall,
                                format!("Tool: {}", planned.tool),
                                "",
                            )
                            .with_tool(&planned.tool, crate::replay::with_item(traced_args(&planned), last_snap.as_ref())),
                        );

                        // Pinned test actions must not follow a foreground switch, including
                        // one that happened while the provider was still planning.
                        if let Some(hwnd) = pinned_hwnd {
                            if buadive_cursor::foreground_window_rect().map(|w|w.0) != Some(hwnd) {
                                let _ = self.executor.focus_hwnd(hwnd);
                                if buadive_cursor::foreground_window_rect().map(|w|w.0) != Some(hwnd) {
                                    final_summary = "Sandbox lost focus. Stopped before sending input.".into();
                                    aborted = true;
                                    break;
                                }
                            }
                        }
                        let observe_after = step_needs_observe[idx];
                        let look = match &next_step {
                            _ if !observe_after => Look::No,
                            Some(next) if crate::ahead::names_its_target(next) => Look::Arrived,
                            _ => Look::Settled,
                        };
                        let is_watch_tool = matches!(planned.tool.as_str(), "wait" | "watch_dom")
                            || crate::lesson::way(&planned.tool, &planned.args).is_some();
                        if crate::lesson::way(&planned.tool, &planned.args) == Some(crate::lesson::Way::Lesson) {
                            let (providers, cfg) = (providers.clone(), cfg.clone());
                            tokio::spawn(async move { providers.quick.warm_ear(&cfg).await });
                        }
                        let awaited = if idx > 0 {
                            crate::ahead::waits_for(&planned, plan_snap.as_ref(), last_snap.as_ref())
                        } else {
                            None
                        };
                        // Looking again gives everything new numbers. Left empty if new words cut the wait
                        // short, so that the screen is read again.
                        let mut shown = if awaited.is_some() { last_snap.take() } else { None };
                        let mut waited_ms = 0;
                        let exec_res = {
                            let exec_fut = async {
                                let hub = self.hub.clone();
                                if let Some(name) = &awaited {
                                    let wait_started = Instant::now();
                                    let there = self.executor.wait_for_control(name, &mut shown, pinned_hwnd).await;
                                    waited_ms = wait_started.elapsed().as_millis() as u64;
                                    there?;
                                }
                                let last_snap = if awaited.is_some() { &shown } else { &last_snap };
                                if crate::lesson::way(&planned.tool, &planned.args).is_some() {
                                    return self.executor.teach(&planned.args, last_snap.as_ref(), &cfg, hub, &self.live_status).await;
                                }
                                match consent {
                                    Some(given) => self.executor.execute_asked(
                                        &planned.tool, &planned.args, last_snap.as_ref(), &cfg, hub, given).await,
                                    None => self.executor.execute_observed(
                                        &planned.tool, &planned.args, last_snap.as_ref(), &cfg, look, Some(hub)).await,
                                }
                            };
                            tokio::pin!(exec_fut);
                            loop {
                                tokio::select! {
                                    biased;
                                    _ = self.hub.cancelled() => {
                                        let cancel_t0 = Instant::now();
                                        let _ = emergency_release_all_inputs();
                                        exec_gate.on_cancel();
                                        let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                                        self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                                        aborted = true;
                                        final_summary = "Cancelled by user.".into();
                                        break None;
                                    }
                                    Some(ev) = next_user_intent(steer_rx) => {
                                        if crate::lesson::listens() {
                                            if !ev.is_final {
                                                // "Next" alone is clear sooner than the start of a question.
                                                let known = crate::lesson::word(&ev.text).is_some();
                                                self.send_when_over(&ev, if known { Duration::from_millis(600) } else { SENTENCE_END });
                                                continue;
                                            }
                                            if crate::lesson::heard(&ev) { continue; }
                                        }
                                        if self.set_aside(&input, &task_record, &ev) { continue; }
                                        if is_watch_tool {
                                            transition = agenda::route(&input, &ev);
                                            if transition.is_none() {
                                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                                if let Some(ref flag) = self.dom_watch_flag {
                                                    flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
                                                }
                                                let left = crate::about::facts();
                                                if crate::lesson::listens() && !left.is_empty() {
                                                    recovery_note = format!(
                                                        "{left}They just said: \"{}\". If it is a question, answer it in one short sentence as the \"why\" of the first step, and send the steps that are left again as a lesson. If they want something else, do that.",
                                                        ev.text
                                                    );
                                                }
                                            }
                                            continue 'planning;
                                        }
                                        if let Some(change) = agenda::route(&input, &ev) {
                                            let _ = emergency_release_all_inputs();
                                            transition = Some(change);
                                            continue 'planning;
                                        }
                                        if is_explicit_correction(&ev.text) {
                                            let _ = emergency_release_all_inputs();
                                            self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                            recovery_note = format!(
                                                "User redirected mid-action to: \"{}\". Act immediately on this updated goal.",
                                                input.text
                                            );
                                            continue 'planning;
                                        }
                                        // Additive mid-sentence continuation while an action runs: record it
                                        // without dropping the in-flight tool, then stop after this step if needed.
                                        question_goes_on |= agenda::goes_on_asking(&input, &ev);
                                        plan_revised |= question_goes_on || agenda::revises_plan(&planned_for, &ev);
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes, &mut task_record);
                                        interrupted_by_steer = Some(input.clone());
                                    }
                                    r = &mut exec_fut => break Some(r),
                                }
                            }
                        };
                        if awaited.is_some() {
                            last_snap = shown;
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::LocalDecision,
                                "Waited for a planned control", "").with_duration(waited_ms));
                        }
                        let Some(exec_res) = exec_res else {
                            break;
                        };
                        match exec_res {
                            Ok(exec) => {
                                exec_total_ms += exec.duration_ms;
                                // "It" is something newer now.
                                if is_mutating_desktop_tool(&exec.tool) && !matches!(exec.tool.as_str(), "note" | "annotate_screen" | "highlight") {
                                    crate::about::forget_shown();
                                }
                                if is_mutating_desktop_tool(&exec.tool) {
                                    model_executed_actions += 1;
                                }
                                if !first_dispatch_recorded {
                                    first_dispatch_recorded = true;
                                    let d_ms = started.elapsed().as_millis() as u64;
                                    self.traces.update_metrics(&run_id, |m| m.first_dispatch_ms = Some(d_ms));
                                }
                                if !first_effect_recorded {
                                    first_effect_recorded = true;
                                    let e_ms = started.elapsed().as_millis() as u64;
                                    self.traces.update_metrics(&run_id, |m| m.first_effect_ms = Some(e_ms));
                                }
                                task_record.record_effect(
                                    step,
                                    &exec.tool,
                                    &exec.summary,
                                    VerificationState::Executed,
                                );
                                plan_log.worked(&planned_for.text, exec.tool.as_str());
                                // Track exact canvas shape geometry & labels across turns (100% general
                                // across Excalidraw, Figma, Paint, Slides, Miro, etc.)!
                                if last_snap.as_ref().is_some_and(is_canvas_app_snap) {
                                    match exec.tool.as_str() {
                                        "click" => {
                                            if let Some(n) = planned.args.get("name").and_then(|v| v.as_str()) {
                                                let nl = n.to_ascii_lowercase();
                                                if matches!(
                                                    nl.as_str(),
                                                    "rectangle" | "diamond" | "ellipse" | "oval" | "circle"
                                                        | "arrow" | "line" | "draw" | "text" | "sticky note"
                                                ) {
                                                    active_canvas_tool = n.to_string();
                                                }
                                            }
                                            if let (Some(x), Some(y)) = (
                                                planned.args.get("x").and_then(|v| v.as_i64()),
                                                planned.args.get("y").and_then(|v| v.as_i64()),
                                            ) {
                                                last_canvas_click_xy = Some((x as i32, y as i32));
                                            }
                                        }
                                        "drag" => {
                                            if let (Some(fx), Some(fy), Some(tx), Some(ty)) = (
                                                planned.args.get("from_x").and_then(|v| v.as_i64()),
                                                planned.args.get("from_y").and_then(|v| v.as_i64()),
                                                planned.args.get("to_x").and_then(|v| v.as_i64()),
                                                planned.args.get("to_y").and_then(|v| v.as_i64()),
                                            ) {
                                                task_record.record_canvas_drag(
                                                    &active_canvas_tool,
                                                    fx as i32,
                                                    fy as i32,
                                                    tx as i32,
                                                    ty as i32,
                                                );
                                            }
                                        }
                                        "type_text" => {
                                            if let Some(txt) = planned.args.get("text").and_then(|v| v.as_str()) {
                                                task_record.attach_canvas_label(last_canvas_click_xy, txt);
                                            }
                                        }
                                        "hotkey" => {
                                            let k = planned
                                                .args
                                                .get("keys")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("")
                                                .to_ascii_lowercase();
                                            if matches!(k.as_str(), "ctrl+a" | "cmd+a") {
                                                last_hotkey_was_select_all = true;
                                            } else if matches!(k.as_str(), "delete" | "backspace")
                                                && last_hotkey_was_select_all
                                            {
                                                task_record.clear_canvas_shapes();
                                                last_hotkey_was_select_all = false;
                                            } else {
                                                last_hotkey_was_select_all = false;
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                if let Some(ref img) = exec.attached_image {
                                    screenshot_bytes_total += img.base64_data.len() as u64;
                                }
                                if let Some(ref snap) = exec.new_snapshot {
                                    exec_gate.note_dom_refreshed();
                                    self.verifier.note_scene_mutated(snap.window.hwnd, exec.duration_ms);
                                }
                                if !observe_after {
                                    // Brief 30ms inter-step settle so Chromium/Docs processes focus or hotkeys
                                    // without paying 300-450ms for an unused intermediate UIA DOM scan.
                                    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                                }
                                {
                                    let mut st = self.live_status.write();
                                    let entry = exec.summary.clone();
                                    st.status_text = exec.summary.clone();
                                    st.tool_text = entry.clone();
                                    st.tool_history.push(entry);
                                    if st.tool_history.len() > 10 {
                                        st.tool_history.remove(0);
                                    }
                                }
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(
                                        step,
                                        TraceEventKind::ToolResult,
                                        exec.summary.clone(),
                                        if exec.tool == "research" { "" } else { exec.output.as_str() },
                                    )
                                    .with_duration(exec.duration_ms),
                                );
                                // In a lesson the user's own clicks are part of it, and no reason to wait.
                                if takes_the_desktop(&planned) || crate::lesson::way(&planned.tool, &planned.args).is_some() { hands.rest(); }
                                proof.observe(proof_step(&planned, &exec, last_snap.as_ref()));
                                let changed = exec.new_snapshot.as_ref().zip(last_snap.as_ref())
                                    .is_some_and(|(new, old)| new.diff_from(old).is_some());
                                progress.observe(&planned, changed);
                                if changed {
                                    escalation.record_progress();
                                }
                                let is_filter_or_dropdown_change = changed
                                    && (matches!(planned.tool.as_str(), "select" | "expand")
                                        || (planned.tool == "click"
                                            && last_snap
                                                .as_ref()
                                                .and_then(|s| {
                                                    s.find_node(
                                                        planned.args.get("id").and_then(|v| v.as_str()),
                                                        planned.args.get("name").and_then(|v| v.as_str()),
                                                    )
                                                })
                                                .is_some_and(|n| {
                                                    matches!(n.role.as_str(), "combo" | "menu" | "item" | "tab")
                                                })));
                                if is_filter_or_dropdown_change {
                                    batch_reports.push(
                                        "- [LAYOUT CHANGED]: Dropdown/filter changed — do NOT reuse old (x,y) click coordinates from earlier turns; re-read fresh UIA IDs/positions (or take a 360p screenshot) for shifted icons!".into(),
                                    );
                                }
                                all_proven &= exec.proven || !is_mutating_desktop_tool(&exec.tool);
                                batch_reports.push(format!("- {}: {}", exec.tool, exec.output));
                                recent_actions.push(format!("{}: {}", exec.summary, exec.output.chars().take(120).collect::<String>()));
                                total_actions_count += 1;
                                if recent_actions.len() > 10 {
                                    recent_actions.remove(0);
                                }

                                if let Some(way) = crate::lesson::way(&exec.tool, &planned.args) {
                                    // The user has clicked since, so nothing is where it was.
                                    if pinned_hwnd.is_none() { last_snap = None; }
                                    lesson_lost = 0;
                                    if way == crate::lesson::Way::Choose || !exec.proven {
                                        // What comes next depends on the choice.
                                        plan_log.failed(&planned_for.text);
                                        break;
                                    }
                                    taught = true;
                                }
                                if let Some(img) = exec.attached_image {
                                    pending_images.push(img);
                                    if needs_visual_verify
                                        && matches!(planned.tool.as_str(), "screenshot" | "snippet")
                                    {
                                        needs_visual_verify = false;
                                        verification_frame = true;
                                        self.live_status.write().activity = Activity::Verifying;
                                        verify_passes += 1;
                                        if recovery_note.is_empty() {
                                            recovery_note = format!(
                                                "[VISUAL VERIFY CHECKPOINT (PASS {}/{})]: Closely inspect the screenshot you just captured for unfilled gaps, seams, asymmetry, or missing details. Fix ALL visible defects in ONE polish batch now, or reply with {{\"done\":\"<verified summary>\"}} only if it visually looks clean and complete!",
                                                verify_passes, MAX_VISUAL_VERIFY_PASSES
                                            );
                                        }
                                    }
                                } else if batch_needs_verify
                                    && (!batch_has_draw_strokes
                                        || matches!(planned.tool.as_str(), "draw_strokes" | "drag"))
                                    && !matches!(
                                        planned.tool.as_str(),
                                        "screenshot"
                                            | "snippet"
                                            | "inspect"
                                            | "wait"
                                            | "app_control"
                                            | "memory_save"
                                            | "memory_read"
                                            | "memory_search"
                                    )
                                {
                                    needs_visual_verify = true;
                                }
                                let observed = match (pinned_hwnd, exec.new_snapshot) {
                                    (Some(hwnd), Some(ref snap)) if snap.window.hwnd != hwnd => {
                                        match self.executor.uia.snapshot_window(hwnd, 90).await {
                                            Ok(pinned) => Some(pinned),
                                            Err(_) => {
                                                final_summary = "Sandbox window no longer available.".into();
                                                aborted = true;
                                                break;
                                            }
                                        }
                                    }
                                    (_, fresh) => fresh,
                                };
                                if let Some(new_snap) = observed {
                                    self.record_snapshot_visit(&new_snap);
                                    let post_verdict = crate::plan_guard::verify_step_postcondition(
                                        &planned,
                                        last_snap.as_ref(),
                                        &new_snap,
                                        idx + 1 == batch_len,
                                    );
                                    if idx + 1 == batch_len {
                                        if let Some(ref prev) = last_snap {
                                            if let Some(diff) = new_snap.diff_from(prev) {
                                                self.traces.push_event(
                                                    &run_id,
                                                    TraceEvent::new(
                                                        step,
                                                        TraceEventKind::DomSnapshot,
                                                        format!("Post-action DOM Diff ({} nodes)", new_snap.nodes.len()),
                                                        diff,
                                                    )
                                                    .with_duration(new_snap.captured_ms),
                                                );
                                            }
                                        }
                                    }
                                    let expected = crate::plan_guard::StepExpectation::from_step(&planned).is_empty()
                                        && !crate::plan_guard::has_browser_downloads_popup(&new_snap)
                                        && crate::ahead::opened_the_next(next_step.as_ref(), &new_snap);
                                    last_snap = Some(new_snap);
                                    if let crate::plan_guard::PlanStepVerdict::Halt { reason } = post_verdict && !expected {
                                        self.traces.push_event(
                                            &run_id,
                                            TraceEvent::new(
                                                step,
                                                TraceEventKind::StatusUpdate,
                                                "Step Postcondition Halt",
                                                &reason,
                                            ),
                                        );
                                        task_record.reopen(&ticked);
                                        recovery_note = format!(
                                            "Halted remaining batch steps after '{}': {}. Inspect the current UI and continue cleanly.",
                                            planned.tool, reason
                                        );
                                        break;
                                    }
                                }
                                if exec.aborted_by_user {
                                    aborted = true;
                                    final_summary = "Paused/cancelled by user override.".into();
                                    break;
                                }
                            }
                            Err(err) => {
                                if !err.to_string().contains(crate::executor::ADMIN_WINDOW) {
                                    escalation.record_stuck(&rescue_model);
                                }
                                self.live_status.write().action_flash = None;
                                plan_log.failed(&planned_for.text);
                                task_record.reopen(&ticked);
                                let emsg = format!("Error in {}: {err:#}", planned.tool);
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(step, TraceEventKind::Error, "Tool Error", &emsg),
                                );
                                batch_reports.push(format!("- {} ERROR: {err:#}", planned.tool));
                                if takes_the_desktop(&planned) { hands.rest(); }
                                if crate::lesson::way(&planned.tool, &planned.args).is_some() {
                                    if pinned_hwnd.is_none() { last_snap = None; }
                                    // The AI may look again, but not for ever.
                                    lesson_lost += 1;
                                    if lesson_lost > 2 {
                                        final_summary = "I can't mark that on this screen. Say “continue” and I look again.".into();
                                        final_success = false;
                                        aborted = true;
                                    }
                                    break;
                                }
                                // Only the user can go on here, and asking the AI would not change that.
                                if emsg.contains(crate::executor::ADMIN_WINDOW) {
                                    let title = last_snap.as_ref().map_or("", |s| s.window.title.trim());
                                    waiting = Some(ask_to_press(title, planned.args.get("name").and_then(|v| v.as_str())));
                                    break;
                                }
                                if verify_passes > 0 && last_snap.as_ref().is_some_and(is_canvas_app_snap) {
                                    // Don't burn a visual verification pass on a coordinate/tool error —
                                    // retry the polish fix cleanly!
                                    needs_visual_verify = true;
                                    verify_passes = verify_passes.saturating_sub(1);
                                }
                                match tries.failed(&mut task_record, &what_failed(&planned), &format!("{err:#}"), &planned.args.to_string()) {
                                    Next::Report => {}
                                    Next::Note(note) => recovery_note = note,
                                    Next::End => {
                                        final_summary = crate::parts::closing("", &task_record);
                                        aborted = true;
                                    }
                                }
                                break;
                            }
                        }
                    }

                    if let Some(ref flag) = self.dom_watch_flag {
                        flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
                    }
                    if !batch_reports.is_empty() {
                        last_action_report = batch_reports.join("\n");
                    }
                    if aborted {
                        break;
                    }
                }
            }
        }

        if self.hub.is_cancelled() && final_summary.is_empty() {
            final_summary = "Cancelled by user.".into();
        }
        if final_summary.is_empty() {
            final_summary = with_open_items(format!("Reached max steps ({}).", cfg.max_steps), &task_record);
        }

        let (text, sources) = crate::lesson::split_sources(&final_summary);
        buadive_cursor::set_sources(crate::lesson::source_places(&sources, last_snap.as_ref()));
        final_summary = text;

        // The action cue fades independently, even for tasks shorter than one frame.
        if let Some(ref flag) = self.dom_watch_flag {
            flag.store(false, std::sync::atomic::Ordering::SeqCst);
        }

        let total_ms = started.elapsed().as_millis() as u64;
        if final_success && verification_state == VerificationState::Executed {
            verification_state = VerificationState::Verified;
        }
        let gstats = exec_gate.stats();
        self.traces.update_metrics(&run_id, |m| {
            m.execution_ms = Some(exec_total_ms);
            if verify_total_ms > 0 {
                m.verification_ms = Some(verify_total_ms);
            }
            m.model_calls += model_calls_count;
            m.local_actions += local_actions_count;
            m.streamed_actions += streamed_actions_count;
            m.screenshot_bytes += screenshot_bytes_total;
            m.stale_rejected += gstats.stale_rejected;
            m.duplicate_rejected += gstats.duplicate_rejected;
            m.started_before_speech_end |= started_before_speech_end;
            m.verification_state = verification_state;
        });
        self.traces.finish_run(&run_id, final_success, &final_summary);
        if let Some((name, _)) = repairs.filter(|(_, said)| final_success && *said == input.text && really_done(&final_summary, &task_record))
            && let Some(task) = self.traces.runs().iter().find(|r| r.run_id == run_id).and_then(|r| buadive_core::activity::tasks_of(r).pop()) {
            buadive_core::shortcuts::repair(&name, task.steps);
        }
        let about = crate::about::find(&final_summary, last_snap.as_ref(), started);
        if !self.hub.is_cancelled() { marks.answered(&final_summary, final_success); }
        {
            let mut st = self.live_status.write();
            st.running = false;
            st.offline_retry = None;
            st.activity = Activity::Idle;
            if !final_success { st.action_flash = None; }
            st.publish_reply(&final_summary);
            let stopped = matches!(final_summary.as_str(), "Cancelled by user." | "Stopped by user.");
            st.output_quiet = stopped || (final_success && final_quiet && !mentions_problem(&final_summary));
            if !stopped { st.question = crate::reply::question_labels(&final_summary); }
            st.succeeded = final_success && !stopped && really_done(&final_summary, &task_record);
            st.about = about;
            st.undo = st.succeeded && crate::undo::offer();
            st.status_text = if final_success {
                format!("Done ({}ms): {}", total_ms, final_summary)
            } else {
                final_summary.clone()
            };
        }

        // Persist a compact turn record to session-log.md for 1M+ token recall via memory_search!
        if !input.text.trim().is_empty() && !final_summary.trim().is_empty() && !self.hub.is_cancelled() {
            self.executor.memory.append_session_turn(&input.text, &final_summary);
        }

        // Publish only after both status and total duration are committed, so a
        // local task shorter than a UI frame cannot leave the UI showing Running.
        self.traces.push_event(&run_id, TraceEvent::new(offset + steps_taken,
            TraceEventKind::StatusUpdate, "Ready", "").with_duration(total_ms));

        if provider_blocked {
            used_provider = false;
        }
        if used_provider && should_prewarm_standby_session(provider_turns_in_session, PRECOMPACT_TRIGGER_TURN) {
            // Pre-warm the NEXT standby ACP session only when approaching context rollover,
            // so consecutive follow-up commands reuse the active session instead of spawning
            // an unused session after every command (Issue #25).
            let bg_providers = providers.clone();
            let bg_provider = cfg.provider.clone();
            let bg_model = cfg.model.clone();
            let bg_effort = cfg.reasoning_effort;
            let bg_prompt = build_turn_system_prompt(&cfg, &bg_model, bg_effort);
            tokio::spawn(async move {
                let _ = bg_providers
                    .warm_up_session(bg_provider, &bg_model, bg_effort, &bg_prompt)
                    .await;
            });
        }

        // Promote any background pre-compaction that completed before the run ended so the NEXT
        // utterance in this continuous session inherits it immediately!
        if let Some(ready) = precompact_slot.write().take() {
            compacted_memory = Some(ready);
        }

        let mut history = prior_history;
        if !input.text.trim().is_empty()
            && !final_summary.trim().is_empty()
            && !is_placeholder_done(&final_summary)
        {
            *self.named.lock() = named_things(&final_summary);
            if let Some(snap) = &last_snap {
                self.sync_names(snap);
            }
            history.push(SessionTurn {
                goal: input.text.clone(),
                summary: final_summary.clone(),
            });
            total_history_turns += 1;
            if history.len() > 14 {
                let drop_n = history.len() - 14;
                history.drain(0..drop_n);
            }
        }

        Ok(AgentRunOutcome {
            latest_input: input,
            run_id,
            used_provider,
            provider_turns_in_session,
            model_signature,
            model_label,
            history,
            total_history_turns,
            compacted: compacted_memory,
            recent_actions,
            success: final_success,
            summary: final_summary,
            steps_taken,
            cancel_epoch,
            pending_tasks: if self.hub.is_cancelled() { Vec::new() } else { pending },
            stopped: self.hub.is_cancelled(),
            task_record: Some(task_record),
            total_ms,
        })
    }

    fn record_snapshot_visit(&self, snap: &UiSnapshot) {
        if buadive_uia::is_self_window(&snap.window) || snap.window.title.trim().is_empty() {
            return;
        }
        let doc_url = snap
            .nodes
            .iter()
            .find(|n| n.role == "doc")
            .and_then(|n| n.value.as_deref())
            .filter(|v| v.contains("://"));
        let active_tab = snap
            .browser_tabs
            .iter()
            .find(|t| t.is_selected)
            .map(|t| t.title.as_str())
            .unwrap_or("");
        self.executor.memory.record_visit(
            doc_url,
            active_tab,
            &snap.window.title,
            &snap.window.process_name,
        );
        self.sync_names(snap);
    }

    /// Names that the user is likely to say now, for speech that was misheard.
    fn sync_names(&self, snap: &UiSnapshot) {
        if let Some(ref sync) = self.context_sync {
            let mut labels = self.named.lock().clone();
            for w in snap.open_windows.iter().take(10) {
                if !w.title.trim().is_empty() {
                    labels.push(w.title.clone());
                }
                let proc_clean = w
                    .process_name
                    .strip_suffix(".exe")
                    .or_else(|| w.process_name.strip_suffix(".EXE"))
                    .unwrap_or(&w.process_name);
                if !proc_clean.is_empty() {
                    labels.push(proc_clean.to_string());
                }
            }
            for t in snap.browser_tabs.iter().take(12) {
                if !t.title.trim().is_empty() {
                    labels.push(t.title.clone());
                }
            }
            for n in snap.nodes.iter().take(24) {
                if !n.name.trim().is_empty() {
                    labels.push(n.name.clone());
                }
            }
            sync(&snap.window.title, labels);
        }
    }

    /// Speech that must not reach the running job (yet). The start of a possible new job waits for its
    /// ending. The microphone sends no ending when it equals the last words it already sent, so after
    /// a silence those words are sent again as the whole sentence.
    fn set_aside(&self, input: &SteerEvent, task: &TaskRecord, ev: &SteerEvent) -> bool {
        // Only the copy made below is a partial and final. The real ending may have come first.
        if ev.source == SteerSource::VoicePartial && ev.is_final && task.heard_ending(ev) {
            return true;
        }
        let lesson = crate::lesson::doing();
        if agenda::may_be_overheard(input, ev, lesson.is_some()) {
            let doing = lesson.unwrap_or_else(|| tail(&input.text, 300));
            if !self.is_for_us(ev, doing, String::new()) {
                return true;
            }
        }
        if !agenda::waits_for_ending(input, ev) {
            return false;
        }
        self.send_when_over(ev, SENTENCE_END);
        true
    }

    /// While nothing runs, whether these words wait until it is known that they are meant for the app. They
    /// come again by themselves then. Words that ask for something are never held up.
    pub fn holds(&self, ev: &SteerEvent, cfg: &AppConfig, last: Option<&AgentRunOutcome>) -> bool {
        let spoken = matches!(ev.source, SteerSource::VoicePartial | SteerSource::VoiceFinal);
        // After a question of ours the next words are the answer.
        if !spoken || last.is_some_and(|l| !l.success && !l.stopped) || !agenda::asks_nothing(&ev.text) {
            return false;
        }
        *self.settings.lock() = Some(cfg.clone());
        let doing = last.map_or("Nothing yet.".into(), |l| format!("Nothing now. The last job was: {}", tail(&l.latest_input.text, 200)));
        !self.is_for_us(ev, doing, last.map_or(String::new(), |l| tail(&l.summary, 200)))
    }

    /// These words count as meant for the app, whatever they are.
    fn is_ours(&self, ev: &SteerEvent) {
        let mut judged = self.ear.lock();
        // Words without a sentence number can only stand for themselves.
        let words = ev.utterance.is_none().then(|| agenda::spoken_words(&ev.text).join(" "));
        judged.push(Judged { session: ev.session, utterance: ev.utterance, words, ours: Some(true) });
        let old = judged.len().saturating_sub(40);
        judged.drain(..old);
    }

    /// What is known about these words. If nothing is, the small AI is asked beside the work, and words that
    /// are meant for the app are sent again.
    fn is_for_us(&self, ev: &SteerEvent, doing: String, said_last: String) -> bool {
        if buadive_core::shortcuts::named(&ev.text).is_some() {
            return true;
        }
        let words = agenda::spoken_words(&ev.text).join(" ");
        let known = self.ear.lock().iter().rev().find(|j| j.is_about(ev, &words)).map(|j| j.ours);
        if let Some(ours) = known {
            return ours == Some(true);
        }
        if !ev.is_final {
            self.send_when_over(ev, SENTENCE_END);
            return false;
        }
        let Some(cfg) = self.settings.lock().clone() else { return true };
        self.is_ours(ev);
        if let Some(new) = self.ear.lock().last_mut() {
            (new.words, new.ours) = (Some(words.clone()), None);
        }
        let (ear, hub, providers, ev) = (Arc::clone(&self.ear), self.hub.clone(), self.providers.for_account(cfg.account_id(&cfg.provider)), ev.clone());
        let (epoch, lesson) = (hub.cancel_epoch(), crate::lesson::listens());
        tokio::spawn(async move {
            let heard = buadive_providers::Heard { doing, said_last, words: ev.text.clone() };
            // Without an answer a job takes the words in, as they may be needed. A lesson goes on, unless they ask something.
            let ours = providers.meant_for_us(&cfg, &heard).await.unwrap_or_else(|| !lesson || !agenda::asks_nothing(&ev.text));
            if let Some(it) = ear.lock().iter_mut().rev().find(|j| j.is_about(&ev, &words)) {
                it.ours = Some(ours);
            }
            if ours && hub.cancel_epoch() == epoch {
                hub.send(ev);
            }
        });
        false
    }

    /// Sends these words again as a whole sentence, if no others come.
    fn send_when_over(&self, ev: &SteerEvent, silence: Duration) {
        let mut whole = ev.clone();
        whole.is_final = true;
        let hub = self.hub.clone();
        let epoch = hub.cancel_epoch();
        let mut later = hub.subscribe();
        tokio::spawn(async move {
            let silent = tokio::time::timeout(silence, next_user_intent(&mut later)).await.is_err();
            if silent && hub.cancel_epoch() == epoch {
                hub.send(whole);
            }
        });
    }

    /// Waits for the user to speak, or to do their part on the screen. Watching asks no AI.
    async fn users_turn(
        &self, rx: &mut tokio::sync::broadcast::Receiver<SteerEvent>, seen: Option<UiSnapshot>, watch: bool,
    ) -> UsersTurn {
        const MOST: Duration = Duration::from_secs(300);
        let end = Instant::now() + MOST;
        let mut seen = seen;
        let mut last: Option<UiSnapshot> = None;
        loop {
            tokio::select! {
                biased;
                _ = self.hub.cancelled() => return UsersTurn::Nothing,
                ev = next_user_intent(rx) => return ev.map_or(UsersTurn::Nothing, UsersTurn::Said),
                _ = tokio::time::sleep(Duration::from_millis(900)) => {}
            }
            if Instant::now() >= end {
                return UsersTurn::Nothing;
            }
            if !watch {
                continue;
            }
            let Ok(now) = self.executor.uia.snapshot_foreground(90).await else { continue };
            if buadive_uia::is_self_window(&now.window) {
                continue;
            }
            let Some(before) = &seen else {
                seen = Some(now);
                continue;
            };
            // A page that is still loading changes again, so it must look the same twice.
            let settled = last.as_ref().is_some_and(|l| !moved_on(l, &now));
            if settled && moved_on(before, &now) {
                return UsersTurn::ScreenChanged(Box::new(now));
            }
            last = Some(now);
        }
    }

    /// While the user moves the mouse or types, the job stands still. Returns whether it had to.
    async fn wait_for_the_users_hands(
        &self, hands: &mut buadive_cursor::Hands, input: &SteerEvent, rx: &tokio::sync::broadcast::Receiver<SteerEvent>,
    ) -> bool {
        if !hands.are_busy() {
            return false;
        }
        let before = {
            let mut st = self.live_status.write();
            let thinking = std::mem::replace(&mut st.thinking_text, "Your turn. I go on when you stop".into());
            (thinking, std::mem::replace(&mut st.activity, Activity::Watching))
        };
        let mut heard = rx.resubscribe();
        while !hands.are_still() {
            tokio::select! {
                biased;
                _ = self.hub.cancelled() => break,
                ev = next_user_intent(&mut heard) => {
                    // Whoever called this hears the same words again.
                    let Some(ev) = ev else { break };
                    if agenda::is_continue(&ev.text) || agenda::route(input, &ev).is_some() || is_explicit_correction(&ev.text) {
                        break;
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(120)) => {}
            }
        }
        hands.rest();
        let mut st = self.live_status.write();
        (st.thinking_text, st.activity) = before;
        true
    }

    /// The name of what was just opened, once its window is in front. Looks for at most 1.5 seconds.
    async fn seen_in_front(&self, name: &str) -> Option<String> {
        let end = Instant::now() + Duration::from_millis(1500);
        loop {
            let windows = self.executor.uia.list_windows().await.unwrap_or_default();
            let front = windows.iter().find(|w| w.is_foreground && !buadive_uia::is_self_window(w));
            let seen = front.and_then(|w| crate::reply::name_in_window(name, &w.title, &w.process_name));
            if seen.is_some() || Instant::now() >= end {
                return seen;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }

    fn apply_steer_event(
        &self,
        run_id: &str,
        step: usize,
        ev: &SteerEvent,
        input: &mut SteerEvent,
        committed_prefix: &mut String,
        notes: &mut Vec<String>,
        task: &mut TaskRecord,
    ) {
        match ev.source {
            SteerSource::VoicePartial
            | SteerSource::VoiceFinal
            | SteerSource::TextPartial
            | SteerSource::TextFinal => {
                if self.set_aside(input, task, ev) {
                    return;
                }
                if !apply_cumulative_voice_update(input, committed_prefix, ev) {
                    task.forget_words(ev);
                    return;
                }
                if agenda::is_discard(&ev.text) {
                    task.start_job(ev);
                    buadive_cursor::clear_marks();
                } else {
                    task.remember_words(ev);
                }
                self.traces.update_goal(run_id, &input.text);
                {
                    let mut st = self.live_status.write();
                    st.goal = input.text.clone();
                    st.question.clear();
                }
                let label = if ev.is_final {
                    "Final Utterance Steer"
                } else {
                    "Live 3-Word Steer"
                };
                self.traces.push_event(
                    run_id,
                    TraceEvent::new(
                        step,
                        TraceEventKind::WordSteer,
                        format!("{} ({} words)", label, input.word_count),
                        format!(
                            "Full: \"{}\"{}",
                            input.text,
                            ev.delta
                                .as_deref()
                                .map(|d| format!(" | New: \"{}\"", d))
                                .unwrap_or_default()
                        ),
                    ),
                );
                notes.push(format!("[LIVE USER STEER]: Full cumulative goal is now: \"{}\"", input.text));
            }
            SteerSource::DomChange => {
                self.traces.push_event(
                    run_id,
                    TraceEvent::new(step, TraceEventKind::DomChangeSteer, "Live UIA DOM Change", &ev.text),
                );
                notes.push(format!("[DOM CHANGED]:\n{}", ev.text));
            }
            SteerSource::SystemRecovery => {
                notes.push(format!("[SYSTEM]: {}", ev.text));
            }
        }
    }
}

/// What was decided about one sentence.
struct Judged {
    session: Option<u64>,
    utterance: Option<u64>,
    /// Without words it counts for the whole sentence, however it goes on.
    words: Option<String>,
    /// `None` while the small AI is being asked.
    ours: Option<bool>,
}

impl Judged {
    fn is_about(&self, ev: &SteerEvent, words: &str) -> bool {
        self.session == ev.session && self.utterance == ev.utterance && self.words.as_ref().is_none_or(|w| w == words)
    }
}

/// The last `most` letters.
fn tail(text: &str, most: usize) -> String {
    text.chars().skip(text.chars().count().saturating_sub(most)).collect()
}

pub(crate) async fn next_user_intent(rx: &mut tokio::sync::broadcast::Receiver<SteerEvent>) -> Option<SteerEvent> {
    loop {
        match rx.recv().await {
            Ok(ev) if ev.is_user_intent() => return Some(ev),
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            _ => {}
        }
    }
}

/// The next words of the user, or none once they stopped speaking or `most` has passed.
async fn rest_of_sentence(
    hub: &buadive_core::SteeringHub,
    input: &SteerEvent,
    rx: &mut tokio::sync::broadcast::Receiver<SteerEvent>,
    most: Duration,
) -> Option<SteerEvent> {
    let until = tokio::time::Instant::now() + most;
    while !hub.has_ended(input) && !hub.is_cancelled() && tokio::time::Instant::now() < until {
        if let Ok(ev) = tokio::time::timeout(Duration::from_millis(40), next_user_intent(rx)).await {
            return ev;
        }
    }
    None
}

#[tokio::test]
async fn waiting_for_the_rest_ends_with_the_sentence() {
    let hub = buadive_core::SteeringHub::new();
    let mut rx = hub.subscribe();
    let input = SteerEvent::voice_partial("click that", "click that", 2).in_session(1).in_utterance(1);
    hub.mark_ended(1);
    let start = std::time::Instant::now();
    assert!(rest_of_sentence(&hub, &input, &mut rx, Duration::from_secs(5)).await.is_none());
    assert!(start.elapsed() < Duration::from_secs(1));
    let next = input.clone().in_utterance(2);
    hub.send(next.clone());
    assert_eq!(rest_of_sentence(&hub, &next, &mut rx, Duration::from_secs(5)).await.unwrap().text, "click that");
}

/// Stands between the earlier words and a correction, so the planner knows which part wins.
const CORRECTION_MARK: &str = "Correction (newer words win):";

/// How long a sentence that is clearly not finished waits for its ending.
const UNFINISHED_HOLD: Duration = Duration::from_millis(2500);

/// Silence after which a sentence that may start another job counts as finished.
const SENTENCE_END: Duration = Duration::from_millis(1500);

/// The request that "continue" carries on with.
fn goal_to_continue(last_goal: &str) -> Option<String> {
    let goal = last_goal.trim();
    (!goal.is_empty() && !agenda::is_continue(goal)).then(|| goal.to_string())
}

fn continue_note(task: &TaskRecord) -> String {
    let open = task.open_items();
    let left = if open.is_empty() { String::new() } else { format!(" Still open: {}.", open.join(", ")) };
    format!(
        "[CONTINUE] The user wants the last job carried on.{left} Never repeat finished steps. Do everything that is left, to the end. If nothing is left, say so."
    )
}

/// Whether the screen shows something else: another window or page, or the password box is gone. A
/// clock, a counter or typed characters do not count.
fn moved_on(before: &UiSnapshot, now: &UiSnapshot) -> bool {
    let title = |s: &UiSnapshot| s.window.title.chars().filter(|c| c.is_alphabetic()).collect::<String>();
    let secret = |s: &UiSnapshot| s.nodes.iter().any(|n| n.is_protected);
    if before.window.hwnd != now.window.hwnd || title(before) != title(now) || (secret(before) && !secret(now)) {
        return true;
    }
    let names = |s: &UiSnapshot| -> std::collections::HashSet<String> {
        s.nodes.iter().map(|n| n.name.trim().to_lowercase()).filter(|n| !n.is_empty()).collect()
    };
    let (a, b) = (names(before), names(now));
    let fewest = a.len().min(b.len());
    fewest >= 6 && a.intersection(&b).count() * 5 < fewest * 2
}

/// A plan with several actions, or one that cannot be undone, does not know yet that it worked. A
/// single simple action stays fast: its own result says enough.
fn needs_a_look(steps: &[PlannedStep], parts: usize) -> bool {
    let acts = |s: &&PlannedStep| {
        is_mutating_desktop_tool(&s.tool)
            && !matches!(s.tool.as_str(), "screenshot" | "snippet" | "watch_dom" | "note" | "draw" | "annotate_screen" | "highlight"
                | "clear_annotations" | "memory_save" | "recycle_files" | "tell_when" | "stop_watching" | "carry" | "do_rest")
    };
    let acting = steps.iter().filter(acts).count();
    acting > 0 && (parts > 1 || acting > 2)
        || steps.iter().any(cannot_be_undone)
}

/// Sends, pays or deletes, by the first word of the button, also in Swahili and a few other languages.
/// Only for looking at the result: "Submit" on every page of a form is fine to press.
pub(crate) fn cannot_be_undone(step: &PlannedStep) -> bool {
    const FIRST_WORDS: &[&str] = &["send", "submit", "post", "publish", "pay", "checkout", "buy", "order", "delete", "remove",
        "tuma", "lipa", "futa", "nunua", "chapisha", "enviar", "pagar", "eliminar", "envoyer", "payer", "supprimer", "senden",
        "bezahlen", "löschen"];
    // The bin command checks its own result.
    if step.tool == "recycle_files" {
        return false;
    }
    let name = step.args.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    buadive_providers::is_consequential_step(&step.tool, &step.args)
        || step.tool == "click" && words.len() <= 3 && words.first().is_some_and(|w| FIRST_WORDS.contains(w))
}

fn foreground_hwnd() -> Option<isize> {
    buadive_cursor::foreground_window_rect().map(|w| w.0)
}

#[test]
fn the_users_part_is_noticed_and_small_changes_are_not() {
    let page = |title: &str, names: &[&str], secret: bool| {
        let mut s = UiSnapshot::default();
        s.window.hwnd = 5;
        s.window.title = title.into();
        s.nodes = names.iter().map(|n| buadive_uia::UiNode { name: n.to_string(), ..Default::default() }).collect();
        s.nodes[0].is_protected = secret;
        s
    };
    let login = ["Password", "Log in", "Forgot password", "Email", "Help", "Language", "Terms"];
    let home = ["Dashboard", "Buy", "Contacts", "Reports", "Settings", "Log out", "Help"];
    let before = page("(1) Site", &login, true);
    assert!(!moved_on(&before, &page("(2) Site", &login, true)));
    assert!(moved_on(&before, &page("Site", &login, false)));
    assert!(moved_on(&before, &page("Site home", &login, true)));
    assert!(moved_on(&page("Site", &login, false), &page("Site", &home, false)));
}

#[test]
fn jobs_with_several_steps_are_looked_at_before_done() {
    let step = |tool: &str, args: serde_json::Value| PlannedStep { tool: tool.into(), args };
    let click = |name: &str| step("click", serde_json::json!({"name": name}));
    let typed = step("type_text", serde_json::json!({"text": "hi"}));
    let done = step("done", serde_json::json!({}));
    // The name of the button and its language do not matter.
    assert!(needs_a_look(&[click("Maoni"), typed.clone(), click("Tuma"), done.clone()], 0));
    assert!(needs_a_look(&[click("Tuma"), done.clone()], 2));
    assert!(needs_a_look(&[click("Send"), done.clone()], 0));
    assert!(needs_a_look(&[click("Tuma"), done.clone()], 0));
    assert!(!needs_a_look(&[click("Payment history"), done.clone()], 0));
    assert!(!needs_a_look(&[click("Play"), done.clone()], 0));
    assert!(!needs_a_look(&[step("note", serde_json::json!({})), done], 3));
}

/// Refuses "done" while parts of the job are open, so one sentence gets the whole job done.
#[derive(Debug, Default)]
struct DoneGuard {
    in_a_row: usize,
    total: usize,
    actions_then: usize,
}

impl DoneGuard {
    /// The note for the next turn, or `None` when the answer may end the job. `actions` counts the
    /// actions run so far: without a new one, the third "done" in a row is accepted.
    fn refuse(&mut self, task: &TaskRecord, summary: &str, actions: usize) -> Option<String> {
        const MAX_IN_A_ROW: usize = 2;
        const MAX_TOTAL: usize = 24;
        let open = task.open_items();
        if open.is_empty() || asks_or_blocked(summary) {
            return None;
        }
        if actions > self.actions_then {
            self.in_a_row = 0;
        }
        if self.in_a_row >= MAX_IN_A_ROW || self.total >= MAX_TOTAL {
            return None;
        }
        self.in_a_row += 1;
        self.total += 1;
        self.actions_then = actions;
        Some(format!(
            "Still open: {}. Do them now. If one is blocked, say which and why. If one is done already, add its number to \"finished\".",
            open.join(", ")
        ))
    }
}

/// Why the job does not end yet.
enum Hold {
    /// What the AI has to know.
    Again(String),
    /// Everything else is done, and now the user has to do this.
    Ask(String),
}

impl DoneGuard {
    fn holds_back(&mut self, task: &mut TaskRecord, proof: &mut Proof, left_at: &mut Option<usize>, summary: &str,
        snap: Option<&UiSnapshot>, actions: usize) -> Option<Hold> {
        let note = proof.settle(task, snap);
        let asks = summary.contains('?');
        if let Some(note) = note.filter(|_| !asks) {
            return Some(Hold::Again(note));
        }
        if !asks && reports_blocker(summary) && let Some(note) = go_on_without(task, summary, false, left_at, proof.steps) {
            return Some(Hold::Again(note));
        }
        if let Some(note) = self.refuse(task, summary, actions) {
            return Some(Hold::Again(note));
        }
        if asks { None } else { task.back_to_the_user().map(Hold::Ask) }
    }
}

/// Leaves a part that cannot go on for the end. Not twice without a step in between: then nothing else goes on either.
fn go_on_without(task: &mut TaskRecord, why: &str, for_user: bool, left_at: &mut Option<usize>, steps: usize) -> Option<String> {
    if *left_at == Some(steps) {
        return None;
    }
    let note = task.go_on_without(why, why, for_user)?;
    *left_at = Some(steps);
    Some(note)
}

fn traced_args(step: &PlannedStep) -> serde_json::Value {
    if step.tool == "research" { serde_json::Value::Null } else { step.args.clone() }
}

/// What the web did not have is not on the screen either, and looking something up is work done.
fn researched(task: &TaskRecord) -> usize {
    task.completed_effects.iter().filter(|e| e.tool == "research").count()
}

/// Cuts the plan after the research, so that the AI reads it before it goes on. True if steps were cut.
fn ends_at_research(steps: &mut Vec<PlannedStep>) -> bool {
    let Some(first) = steps.iter().position(|s| s.tool == "research") else { return false };
    let end = first + steps[first..].iter().take_while(|s| s.tool == "research").count();
    let cut = end < steps.len();
    steps.truncate(end);
    cut
}

#[test]
fn nothing_is_answered_before_the_research_is_read() {
    let step = |tool: &str| PlannedStep { tool: tool.into(), args: serde_json::json!({}) };
    let mut steps = vec![step("research"), step("done")];
    assert!(ends_at_research(&mut steps));
    assert_eq!(steps.len(), 1);
    let mut steps = vec![step("click"), step("done")];
    assert!(!ends_at_research(&mut steps));
    assert_eq!(steps.len(), 2);
}

/// Whether this step needs the mouse or the keyboard, or takes the window in front away from the user.
fn takes_the_desktop(step: &PlannedStep) -> bool {
    matches!(step.tool.as_str(), "click" | "type_text" | "hotkey" | "scroll" | "drag" | "drag_drop" | "hold_key" | "relative_move"
        | "draw_strokes" | "toggle" | "select" | "expand" | "open_url" | "open_app" | "open_path" | "switch_tab" | "close_tabs"
        | "window_control" | "focus_window")
        || step.args.get("paste").and_then(|v| v.as_bool()) == Some(true)
}

/// The same for the same mistake.
fn what_failed(step: &PlannedStep) -> String {
    let on = ["name", "text", "url", "target", "app", "path", "keys", "id"].iter().find_map(|k| step.args.get(*k));
    format!("{} {}", step.tool, on.unwrap_or(&step.args))
}

fn proof_step(step: &PlannedStep, exec: &crate::executor::ExecutedAction, before: Option<&UiSnapshot>) -> crate::proof::Step {
    crate::proof::Step {
        tool: exec.tool.clone(),
        args: step.args.clone(),
        output: exec.output.clone(),
        proven: exec.proven,
        sends: cannot_be_undone(step),
        picture: exec.attached_image.is_some(),
        before: before.cloned(),
        after: exec.new_snapshot.clone(),
    }
}

/// The user has to answer, or something truly stands in the way.
fn asks_or_blocked(summary: &str) -> bool {
    summary.contains('?') || is_clarification_or_incomplete(summary) || reports_blocker(summary)
}

/// Whether a reply that was accepted as done also stands for a real success.
fn really_done(summary: &str, task: &TaskRecord) -> bool {
    task.open_items().is_empty() && task.is_all_sure() && !asks_or_blocked(summary)
}

/// A job that ends with open parts says so.
fn with_open_items(summary: String, task: &TaskRecord) -> String {
    let open = task.open_items();
    if task.has_more_to_tell() && !summary.contains('?') {
        return crate::parts::closing(&summary, task);
    }
    if open.is_empty() || asks_or_blocked(&summary) {
        return summary;
    }
    format!("{} Not done: {}.", summary.trim(), open.join(", "))
}

/// How many steps, from the first, may run although the user is still speaking. What was planned from half
/// a sentence is often wrong ("read the la..." was heard as "read the link"), so a step waits until the
/// user has gone on from the words it was planned for. The app sees that itself, the AI need not mark it.
/// `latest` is all that was said by now, which is often much more than when the AI started to think.
fn steps_ready(planned_for: &SteerEvent, latest: &str, steps: &[PlannedStep], snap: Option<&UiSnapshot>) -> usize {
    if planned_for.is_final {
        return steps.len();
    }
    // "Click ..." names its own target, and a drawing picks its tools first.
    let clicks_now = crate::local::asks_to_press(&planned_for.text) || steps.iter().any(|s| s.tool == "draw_strokes");
    let (since, reworded) = said_since(&planned_for.text, latest);
    // Words heard differently since can only have been the reason for the last step.
    let last = if reworded { steps.iter().rposition(|s| does_something(std::slice::from_ref(s))) } else { None };
    // The AI knew what followed these words, such as "...except this one", when it planned the step.
    let knew_the_rest = |step: &PlannedStep| {
        is_for_a_finished_part(step, &shorter_by(&planned_for.text, 2)) && is_for_a_finished_part(step, latest)
    };
    let said = planned_for.text.to_lowercase();
    let node = |step: &PlannedStep| {
        let arg = |key| step.args.get(key).and_then(|v| v.as_str());
        snap.and_then(|s| s.find_node(arg("id"), arg("name")))
    };
    let named = |step: &PlannedStep| {
        let name = node(step).map(|n| n.name.as_str()).or(step.args.get("name").and_then(|v| v.as_str()));
        let first: Vec<String> = name.unwrap_or("").to_lowercase()
            .split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(2).map(String::from).collect();
        !first.is_empty() && first.iter().all(|w| said.split(|c: char| !c.is_alphanumeric()).any(|s| s == w))
    };
    let sends = |step: &PlannedStep| {
        buadive_providers::is_consequential_step(&step.tool, &step.args)
            || node(step).is_some_and(|n| buadive_providers::is_consequential_step("click", &serde_json::json!({"name": n.name})))
    };
    let ready = |at: usize, step: &PlannedStep| last != Some(at) && match step.tool.as_str() {
        "click" | "toggle" | "select" | "expand" => {
            !sends(step) && (clicks_now || since >= 2 || named(step) || is_for_a_finished_part(step, latest))
        }
        // More words may still belong to the text.
        "type_text" => {
            // Enter in a search box only searches. Anywhere else it can send what is not finished.
            let enter = step.args.get("press_enter").and_then(|v| v.as_bool()) == Some(true);
            // Without a target it goes where the cursor was, unless an earlier step moved that.
            let place = node(step).or_else(|| snap.filter(|_| {
                !does_something(&steps[..at]) && step.args.get("id").is_none() && step.args.get("name").is_none()
            }).and_then(|s| s.nodes.iter().find(|n| n.has_focus)));
            (!enter || place.is_some_and(|n| n.role == "combo")) && !sends(step)
                && (since >= 5 || is_for_a_finished_part(step, latest))
        }
        "hotkey" | "press" | "press_key" | "keypress" | "key" => {
            let keys = crate::executor::extract_hotkey_string(&step.args).to_lowercase();
            !sends(step) && !keys.split('+').any(|k| matches!(k.trim(), "enter" | "return"))
        }
        // "...except this one" may follow.
        "close_tabs" | "repeat" => knew_the_rest(step),
        "drag_drop" => since >= 5,
        "recycle_files" | "do_rest" => false,
        _ => true,
    };
    (0..steps.len()).find(|&at| !ready(at, &steps[at])).unwrap_or(steps.len())
}

fn needs_whole_sentence(planned_for: &SteerEvent, latest: &str, steps: &[PlannedStep], snap: Option<&UiSnapshot>) -> bool {
    steps_ready(planned_for, latest, steps, snap) < steps.len()
}

/// Whether any of the steps changes something, not just looks or waits.
fn does_something(steps: &[PlannedStep]) -> bool {
    steps.iter().any(|s| !matches!(s.tool.as_str(), "wait" | "inspect" | "screenshot" | "done"))
}

/// How many words came after those the plan was made for, and whether the last one or two of those were
/// heard differently since ("go to g" became "go to Gmail and..."). Zero if more than that changed, or if
/// the user corrected themselves: the plan may be for something that was never meant.
fn said_since(planned_for: &str, latest: &str) -> (usize, bool) {
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase().split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty() && !matches!(*w, "uh" | "um" | "mm" | "er")).map(String::from).collect()
    };
    if latest.matches(CORRECTION_MARK).count() > planned_for.matches(CORRECTION_MARK).count() {
        return (0, false);
    }
    let (before, now) = (words(planned_for), words(latest));
    let same = before.iter().zip(&now).take_while(|(a, b)| a == b).count();
    let more = now.len().saturating_sub(before.len());
    match before.len() - same {
        0 => (more, false),
        1 | 2 if same >= 3 && more >= 3 => (more, true),
        _ => (0, false),
    }
}

/// The text without its last words.
fn shorter_by(text: &str, words: usize) -> String {
    let all: Vec<&str> = text.split_whitespace().collect();
    all[..all.len().saturating_sub(words)].join(" ")
}

#[test]
fn a_long_request_is_done_part_by_part_while_the_user_speaks() {
    let half = |text| SteerEvent::voice_partial(text, text, 3);
    let step = |tool: &str, args: serde_json::Value| PlannedStep { tool: tool.into(), args };
    let mail = [
        step("click", serde_json::json!({"name": "Compose"})),
        step("type_text", serde_json::json!({"name": "To", "text": "Mary"})),
    ];
    let ready = |planned, latest, steps: &[PlannedStep]| steps_ready(&half(planned), latest, steps, None);
    let planned = "Now open Gmail, uh, draft a new";
    // The AI did not mark the step with the user's words, as it often does not.
    assert_eq!(ready(planned, "Now open Gmail. draft a new email to Mary", &mail), 1, "the name may go on");
    assert_eq!(ready(planned, "Now open Gmail. draft a new email to Mary and then go to", &mail), 2);
    assert_eq!(ready(planned, planned, &mail), 0, "nothing was said since");
    assert_eq!(ready("read the link", "read the latest news from today", &mail), 0, "it was heard wrongly");
    let send = [step("click", serde_json::json!({"name": "Send"}))];
    assert_eq!(ready(planned, "Now open Gmail. draft a new email to Mary and then go to", &send), 0);
    for keys in [serde_json::json!({"keys": "enter"}), serde_json::json!({"key": "Return"}), serde_json::json!({"keys": ["ctrl", "enter"]})] {
        assert_eq!(ready(planned, "Now open Gmail. draft a new email to Mary and then go to", &[step("hotkey", keys)]), 0);
    }
    // The last word was heard differently since. Only the last step can come from it.
    let (planned, latest) = ("open Gmail and draft a new e", "open Gmail and draft a new email to Mary and go");
    assert_eq!(ready(planned, latest, &mail), 1);
    assert_eq!(ready(planned, latest, &mail[..1]), 0);
    let corrected = format!("{planned} {CORRECTION_MARK} no, open Notes and write there");
    assert_eq!(ready(planned, &corrected, &mail), 0);
    // "Go to ..." lets clicks start at once, but never what sends.
    let chat = [
        step("click", serde_json::json!({"name": "Mary"})),
        step("type_text", serde_json::json!({"text": "I'm", "press_enter": true})),
    ];
    assert_eq!(ready("go to WhatsApp and tell Mary I'm", "go to WhatsApp and tell Mary I'm", &chat), 1);

    let mut snap = UiSnapshot::default();
    for (id, role) in [("e1", "combo"), ("e2", "edit")] {
        snap.nodes.push(buadive_uia::UiNode { id: id.into(), role: role.into(), name: id.into(), is_enabled: true, ..Default::default() });
    }
    let typed = |id: &str| [step("type_text", serde_json::json!({"id": id, "text": "Sheep", "press_enter": true}))];
    let (planned, latest) = ("play the song Sheep", "play the song Sheep then stop it and open Chrome");
    assert_eq!(steps_ready(&half(planned), latest, &typed("e1"), Some(&snap)), 1, "a search");
    assert_eq!(steps_ready(&half(planned), latest, &typed("e2"), Some(&snap)), 0, "perhaps a message");
    let here = [step("type_text", serde_json::json!({"text": "Sheep", "press_enter": true}))];
    assert_eq!(steps_ready(&half(planned), latest, &here, Some(&snap)), 0, "nobody knows where");
    snap.nodes[0].has_focus = true;
    assert_eq!(steps_ready(&half(planned), latest, &here, Some(&snap)), 1);
    let moved = [step("click", serde_json::json!({"id": "e2"})), here[0].clone()];
    assert_eq!(steps_ready(&half(planned), latest, &moved, Some(&snap)), 1, "the click moved the cursor");
}

/// The step carries out words the user has already gone on from, so nothing they say next completes them.
/// The AI quotes those words and they are looked up here, in any language.
fn is_for_a_finished_part(step: &PlannedStep, said: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
    };
    let part = words(step.args.get("for").and_then(|v| v.as_str()).unwrap_or(""));
    let said = words(said);
    part.len() >= 2
        && !buadive_providers::is_consequential_step(&step.tool, &step.args)
        && said.windows(part.len()).rposition(|w| w == part).is_some_and(|at| said.len() >= at + part.len() + 2)
}

#[test]
fn a_finished_request_is_done_while_the_user_goes_on() {
    let half = |text| SteerEvent::voice_partial(text, text, 3);
    let click = |name: &str, part: &str| {
        vec![PlannedStep { tool: "click".into(), args: serde_json::json!({"name": name, "for": part}) }]
    };
    let pause = click("Pause", "stop this song");
    assert!(!needs_whole_sentence(&half("Okay, can you stop this song and go to"), "Okay, can you stop this song and go to", &pause, None));
    assert!(needs_whole_sentence(&half("Okay, can you stop this song"), "Okay, can you stop this song", &pause, None), "more may follow");
    // The user went on while the AI was thinking.
    assert!(!needs_whole_sentence(&half("Okay, can you stop this song"), "Okay, can you stop this song and open", &pause, None));
    let step = |tool: &str, args: serde_json::Value| vec![PlannedStep { tool: tool.into(), args }];
    let tabs = step("close_tabs", serde_json::json!({"match": "youtube", "for": "close the youtube tabs"}));
    assert!(needs_whole_sentence(&half("close the youtube tabs"), "close the youtube tabs", &tabs, None), "except may follow");
    let except = "close the youtube tabs but please keep the one with the music playing";
    assert!(needs_whole_sentence(&half("close the youtube tabs"), except, &tabs, None), "the AI did not know that yet");
    let more = "close the youtube tabs and then open Gmail and";
    assert!(!needs_whole_sentence(&half(more), more, &tabs, None));
    let typed = |enter: bool| step("type_text", serde_json::json!({"text": "Milk", "press_enter": enter, "for": "write milk"}));
    assert!(!needs_whole_sentence(&half("write milk"), "write milk then go to", &typed(false), None));
    assert!(needs_whole_sentence(&half("write milk"), "write milk then go to", &typed(true), None), "Enter may send");
    assert!(needs_whole_sentence(&half("read the link and then"), "read the link and then", &click("Ten tips", "open the tips"), None), "never said");
    assert!(needs_whole_sentence(&half("okay finish this mail and go to"), "okay finish this mail and go to", &click("Send", "finish this mail"), None));
    let simama = click("Pause", "simamisha wimbo huu");
    assert!(!needs_whole_sentence(&half("simamisha wimbo huu halafu nenda"), "simamisha wimbo huu halafu nenda", &simama, None));
}

#[test]
fn a_click_starts_early_only_on_something_already_named() {
    let step = |tool: &str, args: serde_json::Value| vec![PlannedStep { tool: tool.into(), args }];
    let half = |text| SteerEvent::voice_partial(text, text, 3);
    let click = |name: &str| step("click", serde_json::json!({"name": name}));
    assert!(!needs_whole_sentence(&half("open my liked songs and"), "open my liked songs and", &click("Liked Songs"), None));
    assert!(!needs_whole_sentence(&half("click that one"), "click that one", &click("Anything"), None));
    assert!(needs_whole_sentence(&half("now I need you to read the link"), "now I need you to read the link", &click("Ten tips for winter"), None));
    assert!(needs_whole_sentence(&half("write that the"), "write that the", &step("type_text", serde_json::json!({"text": "a"})), None));
    assert!(!needs_whole_sentence(&half("read the latest"), "read the latest", &step("open_url", serde_json::json!({})), None));
    assert!(!needs_whole_sentence(&SteerEvent::voice_final("read the link", 3), "read the link", &click("Ten tips"), None));
}

/// A plan that only reads the controls again. The next request brings them along anyway, so while the
/// user speaks it is only a lost turn.
fn ask_to_press(title: &str, button: Option<&str>) -> String {
    let window = if title.is_empty() { "This window".to_string() } else { format!("\"{title}\"") };
    let press = button.map(str::trim).filter(|b| !b.is_empty()).map_or("Do this step yourself".to_string(), |b| format!("Press **{b}** yourself"));
    format!("{window} runs as administrator, so Windows only lets you press its buttons. {press}, then I'll go on.")
}

fn only_looks(steps: &[PlannedStep]) -> bool {
    steps.iter().all(|s| s.tool == "inspect" && s.args.get("text").and_then(|v| v.as_bool()) != Some(true))
}

#[test]
fn looking_again_is_no_action() {
    let step = |tool: &str, args: serde_json::Value| PlannedStep { tool: tool.into(), args };
    let look = || step("inspect", serde_json::json!({}));
    assert!(only_looks(&[look()]));
    assert!(!only_looks(&[look(), step("click", serde_json::json!({"id": "e1"}))]));
    assert!(!only_looks(&[step("inspect", serde_json::json!({"text": true}))]));
}

/// The ending of a sentence often only adds a full stop or a capital letter.
fn same_words(a: &str, b: &str) -> bool {
    let words = |s: &str| {
        s.to_lowercase().split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
            .filter(|w| !w.is_empty()).collect::<Vec<_>>()
    };
    words(a) == words(b)
}

/// Whether to wait for the rest of the sentence before acting. While the user is still speaking
/// only a missing object is worth it. After the pause every unfinished ending waits, once.
fn should_hold(input: &SteerEvent, held_for: &str, launch_ready: bool) -> bool {
    if !matches!(input.source, SteerSource::VoiceFinal | SteerSource::VoicePartial) {
        return false;
    }
    if !input.is_final {
        // Someone who is still only telling a story has nothing to do for the AI yet.
        return agenda::missing_object(&input.text)
            || (!launch_ready && input.text != held_for && agenda::actions_named(&input.text) == Some(0));
    }
    input.text != held_for
        && (agenda::missing_object(&input.text) || (!launch_ready && agenda::unfinished_request(&input.text)))
}

/// Whether the AI could do nothing yet with what was said so far. `answered` parts of it are done, or gave
/// no plan. Finished speech and typed text always go at once.
fn asks_too_early(input: &SteerEvent, answered: usize) -> bool {
    input.source == SteerSource::VoicePartial
        && !input.is_final
        && agenda::finished_requests(&input.text).len() <= answered
}

#[test]
fn half_a_sentence_is_sent_only_with_a_new_finished_part() {
    let part = |text: &str| SteerEvent::voice_partial(text, text, 3);
    for text in ["open", "what does this", "explain to me this", "umm so", "tell Ana that I am"] {
        assert!(asks_too_early(&part(text), 0), "{text}");
        assert!(!asks_too_early(&SteerEvent::voice_final(text, 3), 0), "{text}");
        assert!(!asks_too_early(&SteerEvent::voice_final(text, 3), 5), "{text}");
        let mut ended = part(text);
        ended.is_final = true;
        assert!(!asks_too_early(&ended, 5), "{text}");
    }
    assert!(!asks_too_early(&part("open youtube and"), 0));
    assert!(asks_too_early(&part("open youtube and play"), 1), "nothing new to do");
    assert!(!asks_too_early(&part("open youtube and play despacito"), 1), "the second part is finished");
    assert!(!asks_too_early(&SteerEvent::text_partial("open", "open", 1), 0));
}

/// `early_launch` matches the start of the text, which is the outdated part after a correction.
fn instant_launch(input: &SteerEvent, apps: &buadive_cursor::AppCatalog) -> Option<crate::local::LocalLaunch> {
    if input.text.contains(CORRECTION_MARK) {
        return None;
    }
    crate::local::early_launch(input, Some(apps))
}

/// Adds new speech to the goal. Returns false when it was only noise and the goal kept its words.
fn apply_cumulative_voice_update(
    input: &mut SteerEvent,
    committed_prefix: &mut String,
    ev: &SteerEvent,
) -> bool {
    let same_session = ev.session.is_some() && ev.session == input.session;
    let same_utterance = same_session && ev.utterance.is_some() && ev.utterance == input.utterance;
    if same_utterance {
        // The first guess of the recognizer may have been added already. Take it out again.
        if !committed_prefix.is_empty() && agenda::is_noise(committed_prefix, ev) {
            input.text = committed_prefix.clone();
            input.word_count = input.text.split_whitespace().count();
            input.is_final |= ev.is_final;
            return false;
        }
    } else if agenda::is_noise(&input.text, ev) {
        input.is_final |= ev.is_final;
        return false;
    }
    if agenda::is_discard(&ev.text) {
        committed_prefix.clear();
        *input = ev.clone();
        return true;
    }
    if same_utterance {
        let effective_text = crate::agenda::strip_mid_sentence_reversal(&ev.text)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| ev.text.clone());
        *input = merged_input(committed_prefix, &effective_text, ev);
    } else if ev.extends(input) {
        committed_prefix.clear();
        *input = ev.clone();
    } else {
        // New refinement (possibly typed after speaking): freeze earlier clauses in `committed_prefix`
        // so subsequent partials of this new utterance NEVER overwrite clause #1!
        *committed_prefix = input.text.clone();
        *input = merged_input(committed_prefix, &ev.text, ev);
    }
    true
}

fn merged_input(earlier: &str, addition: &str, ev: &SteerEvent) -> SteerEvent {
    let mut next = ev.clone();
    if agenda::is_correction(addition) && !earlier.trim().is_empty() {
        let earlier = earlier.trim();
        let stop = if earlier.ends_with(['.', '!', '?']) { "" } else { "." };
        next.text = format!("{earlier}{stop} {CORRECTION_MARK} {}", addition.trim());
        // "Actually ..." is heard as a hold. With its content known it is ordinary speech.
        next.signal = buadive_core::SteerSignal::Speech;
    } else {
        next.text = merge_voice_clauses(earlier, addition);
    }
    next.word_count = next.text.split_whitespace().count();
    next
}

/// Speech that makes the action in progress wrong, so it is dropped at once.
fn is_explicit_correction(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    [
        "actually ",
        "instead ",
        "never mind",
        "nevermind",
        "scratch that",
        "forget that",
        "wait no",
        "no, ",
        "no ",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
        || lower.trim_end_matches(['.', '!', '?', ',']).ends_with(" instead")
        || agenda::is_bare_hold(text)
}

fn merge_voice_clauses(existing: &str, addition: &str) -> String {
    let a = existing.trim();
    let b = addition.trim();
    if a.is_empty() {
        return b.to_string();
    }
    if b.is_empty() {
        return a.to_string();
    }
    let a_low = a.to_ascii_lowercase();
    let b_low = b.to_ascii_lowercase();
    if a_low.ends_with(&b_low) {
        return a.to_string();
    }
    if b_low.starts_with(&a_low) {
        return b.to_string();
    }
    if agenda::unfinished_request(a) {
        return format!("{} {}", a.trim_end_matches(['.', '!', '?', ',']), b);
    }
    if a.ends_with(['.', '!', '?']) {
        format!("{} {}", a, b)
    } else {
        format!("{}. {}", a, b)
    }
}

fn is_continuous_until_stop_goal(goal: &str) -> bool {
    let g = goal.to_ascii_lowercase();
    [
        "until i say stop",
        "until i stop",
        "until stopped",
        "until i tell you to stop",
        "hold a convo",
        "hold a conversation",
        "keep a convo",
        "keep a conversation",
        "keep chatting",
        "keep talking to",
        "keep texting",
        "keep replying",
        "keep playing",
        "keep diving",
        "endless mode",
        "forever until",
        "nonstop until",
        "don't stop until",
        "dont stop until",
        "keep going until",
        "monitor until",
    ]
    .iter()
    .any(|p| g.contains(p))
}

fn is_visual_creation_step(tool: &str, in_canvas_app: bool) -> bool {
    tool == "draw_strokes" || (in_canvas_app && tool == "drag")
}

fn is_visual_creation_batch(
    steps: &[PlannedStep],
    in_canvas_app: bool,
    goal: &str,
) -> bool {
    if steps.iter().any(|s| s.tool == "draw_strokes") {
        return true;
    }
    if !in_canvas_app {
        return false;
    }
    let g = goal.to_ascii_lowercase();
    // Side-by-side pasting / comparing screenshots isn't freehand drawing — don't interrupt mid-paste!
    if (g.contains("paste") || g.contains("screenshot") || g.contains("side by side"))
        && !steps.iter().any(|s| s.tool == "draw_strokes")
    {
        return false;
    }
    if steps.iter().any(|s| is_visual_creation_step(&s.tool, in_canvas_app)) {
        return true;
    }
    let creation_goal = [
        "draw", "paint", "sketch", "color", "colour", "fill", "design", "illustrat",
        "diagram", "model", "sculpt", "build", "make a ", "create a ", "add a ",
        "3d ", "house", "scene", "mesh", "donut", "torus", "cube", "shape",
    ]
    .iter()
    .any(|k| g.contains(k));
    if !creation_goal {
        return false;
    }
    let mutating_canvas_steps = steps
        .iter()
        .filter(|s| {
            matches!(
                s.tool.as_str(),
                "click" | "drag" | "draw_strokes" | "hotkey" | "type_text"
            )
        })
        .count();
    mutating_canvas_steps >= 2
}

fn capture_visual_verify_frame(
    seen: &crate::numbers::NumberOverlayStore,
    pass: usize,
    max_passes: usize,
) -> Option<(ChatImage, String, String)> {
    let shot = buadive_cursor::capture_screenshot(
        buadive_cursor::ScreenResolution::P360,
        buadive_cursor::ScreenshotScope::Window,
        &[],
    )
    .ok()?;
    seen.set_picture(&shot);
    let kb = (shot.size_bytes + 512) / 1024;
    let max_x = shot.orig_left + shot.orig_width as i32;
    let max_y = shot.orig_top + shot.orig_height as i32;
    let note = format!(
        "[VISUAL VERIFY CHECKPOINT (PASS {}/{}) — 360p FRAME ({}x{}, {}KB)]: Screen origin=({},{}), original size={}x{}, VALID WINDOW BOUNDS x={}..{}, y={}..{}. Convert image pixel (ix,iy) to screen coords: x = {} + ix*{}/{}, y = {} + iy*{}/{} (MUST stay strictly within x={}..{}, y={}..{}!).\nClosely inspect the ACTUAL pixels in this fresh 360p screenshot! Check for:\n1) Wrong colors, unfilled white regions/window panes, white slivers/seams, or leaked bucket fills\n2) Missing details, crooked lines, occluded shapes behind opaque fills, or wrong labels\n3) Any unfinished part of the user's request (including 3D camera rotation/angle/framing in Blender)\nIf you spot ANY visible defect, fix ALL defects in ONE clean polish batch now using exact coordinates strictly inside x={}..{}, y={}..{}. ONLY reply with {{\"done\":\"<verified summary>\"}} once every requested detail and color visually matches!",
        pass,
        max_passes,
        shot.img_width,
        shot.img_height,
        kb,
        shot.orig_left,
        shot.orig_top,
        shot.orig_width,
        shot.orig_height,
        shot.orig_left,
        max_x,
        shot.orig_top,
        max_y,
        shot.orig_left,
        shot.orig_width,
        shot.img_width.max(1),
        shot.orig_top,
        shot.orig_height,
        shot.img_height.max(1),
        shot.orig_left,
        max_x,
        shot.orig_top,
        max_y,
        shot.orig_left,
        max_x,
        shot.orig_top,
        max_y,
    );
    let detail = format!(
        "Captured 360p verify frame ({}x{}, {}KB) — pass {}/{}",
        shot.img_width, shot.img_height, kb, pass, max_passes
    );
    Some((
        ChatImage {
            mime_type: shot.mime_type,
            base64_data: shot.base64_data,
        },
        note,
        detail,
    ))
}

/// Computes exact screen coordinates of all 20 standard Windows 11 MS Paint palette swatches
/// directly from `Color 1`, `Color 2`, and `Edit colors` UIA rects (works at any DPI / position).
fn paint_palette_hint(snap: &UiSnapshot) -> Option<String> {
    let c1 = snap
        .nodes
        .iter()
        .find(|n| n.name.starts_with("Color 1"))?;
    let c2 = snap
        .nodes
        .iter()
        .find(|n| n.name.starts_with("Color 2"))?;
    let edit = snap
        .nodes
        .iter()
        .find(|n| n.name.eq_ignore_ascii_case("Edit colors"))?;

    let c1x = c1.center().0 as f64;
    let edit_x = edit.center().0 as f64;
    let span = edit_x - c1x;
    if span < 120.0 {
        return None;
    }
    let y2 = edit.center().1;
    let c_dy = (c2.center().1 - c1.center().1).max(20) as f64;
    let y1 = y2 - (c_dy * 0.56).round() as i32;

    const ROW1: [&str; 10] = [
        "Black", "Gray", "DarkRed", "Red", "Orange", "Yellow", "Green", "Turquoise", "Indigo",
        "Purple",
    ];
    const ROW2: [&str; 10] = [
        "White", "LightGray", "Brown", "Rose", "Gold", "Cream", "Lime", "SkyBlue", "BlueGray",
        "Lavender",
    ];

    let mut r1 = Vec::with_capacity(10);
    let mut r2 = Vec::with_capacity(10);
    for i in 0..10 {
        let x = (c1x + span * (0.116 + 0.748 * (i as f64 / 9.0))).round() as i32;
        r1.push(format!("{}({},{})", ROW1[i], x, y1));
        r2.push(format!("{}({},{})", ROW2[i], x, y2));
    }
    Some(format!(
        "EXACT MS PAINT COLOR SWATCH COORDS (click Fill first, then click swatch coord, then click interior of closed region):\n- Row1: {}\n- Row2: {}\n",
        r1.join(" "),
        r2.join(" ")
    ))
}

/// Builds a compact digest input for the background sidecar pre-compactor.
/// Returns `None` when there is too little uncovered state (< 3 turns+actions) so short
/// tasks pay $0 extra tokens and zero sidecar calls.
fn build_precompaction_input(
    existing: Option<&CompactedMemory>,
    prior_history: &[SessionTurn],
    total_history_turns: usize,
    recent_actions: &[String],
    total_actions_count: usize,
    active_goal: &str,
) -> Option<String> {
    let covered_turns = existing.map_or(0, |c| c.covered_turns);
    let covered_actions = existing.map_or(0, |c| c.covered_actions);
    let uncovered_turns_n = total_history_turns.saturating_sub(covered_turns);
    let uncovered_actions_n = total_actions_count.saturating_sub(covered_actions);

    if uncovered_turns_n + uncovered_actions_n < 3 {
        return None;
    }

    let mut out = String::with_capacity(1200);
    if let Some(prev) = existing {
        if !prev.summary.trim().is_empty() {
            out.push_str("PRIOR COMPACTED SUMMARY:\n");
            out.push_str(prev.summary.trim());
            out.push_str("\n\n");
        }
    }

    let take_turns = uncovered_turns_n.min(prior_history.len());
    if take_turns > 0 {
        out.push_str("NEW COMPLETED TURNS:\n");
        let start = prior_history.len() - take_turns;
        for (i, h) in prior_history[start..].iter().enumerate() {
            out.push_str(&format!(
                "{}. User: \"{}\" -> {}\n",
                covered_turns + i + 1,
                h.goal,
                h.summary
            ));
        }
        out.push('\n');
    }

    let take_actions = uncovered_actions_n.min(recent_actions.len());
    if take_actions > 0 {
        out.push_str("RECENT EXECUTED ACTIONS:\n");
        let start = recent_actions.len() - take_actions;
        for act in &recent_actions[start..] {
            out.push_str(&format!("- {}\n", act));
        }
        out.push('\n');
    }

    if !active_goal.trim().is_empty() {
        out.push_str(&format!("CURRENT ACTIVE GOAL: {}\n", active_goal.trim()));
    }
    Some(out)
}

/// The names an answer put in bold: what "it" most likely means in the next request.
fn named_things(answer: &str) -> Vec<String> {
    answer.split("**").skip(1).step_by(2)
        .map(|name| name.trim().trim_end_matches([':', '.', ',']).to_string())
        .filter(|name| !name.is_empty() && name.chars().count() <= 40)
        .take(4)
        .collect()
}

fn newest_thing(history: &[SessionTurn]) -> String {
    let named = history.last().map(|turn| named_things(&turn.summary)).unwrap_or_default();
    if named.is_empty() { String::new() } else { format!("[NEWEST THING NAMED]: {}\n", named.join(", ")) }
}

/// What just happened, for a conversation that already holds the rest. Instant commands ran without the
/// AI, so it may not know them.
fn newest_block(history: &[SessionTurn], actions: &[String]) -> String {
    let clip = |text: &str, most: usize| -> String {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.chars().count() > most { line.chars().take(most).chain(['…']).collect() } else { line }
    };
    if history.is_empty() && actions.is_empty() {
        return String::new();
    }
    let mut out = String::from("[JUST NOW] (\"it\", \"that\", \"this\" and \"there\" mean the newest thing here: act on it, do not ask which):\n");
    for turn in &history[history.len().saturating_sub(3)..] {
        out.push_str(&format!("User: \"{}\" -> {}\n", clip(&turn.goal, 120), clip(&turn.summary, 200)));
    }
    if !actions.is_empty() {
        let last: Vec<String> = actions[actions.len().saturating_sub(2)..].iter().map(|a| clip(a, 90)).collect();
        out.push_str(&format!("Last steps: {}\n", last.join("; ")));
    }
    out + &newest_thing(history)
}

#[test]
fn it_means_the_thing_that_was_just_named() {
    let turn = |goal: &str, summary: &str| SessionTurn { goal: goal.into(), summary: summary.into() };
    let history = [turn("open maps", "Opened Maps."), turn("one", "1"), turn("two", "2"),
        turn("what does it do", &format!("If you mean **Early Bird**: {}", "it lets you try new features ".repeat(30)))];
    let block = newest_block(&history, &["Clicked A: ok".into(), "Drew 1 thing: ok".into()]);
    assert!(block.contains("[NEWEST THING NAMED]: Early Bird\n") && block.contains("Drew 1 thing"), "{block}");
    assert!(!block.contains("Maps") && block.len() < 700, "{}", block.len());
    assert_eq!(newest_block(&[], &[]), "");
    assert_eq!(named_things("**RGX** sharpens, **Video Skip:** jumps"), ["RGX", "Video Skip"]);
    assert!(named_things("Nothing bold").is_empty());
}

/// Formats session memory for Turn 1 or after a context rollover.
/// When a watermarked `CompactedMemory` is present, emits the dense pre-compacted summary
/// PLUS ONLY the verbatim delta turns & actions executed after the compaction watermark
/// (zero lost state, zero duplicate tokens, 0ms rollover stall!).
fn format_session_memory_block(
    compacted: Option<&CompactedMemory>,
    prior_history: &[SessionTurn],
    total_history_turns: usize,
    recent_actions: &[String],
    total_actions_count: usize,
    include_recent_actions: bool,
) -> String {
    let mut out = String::new();
    if let Some(comp) = compacted {
        if !comp.summary.trim().is_empty() {
            out.push_str(&format!(
                "[PRE-COMPACTED SESSION SUMMARY (through turn {})]:\n{}\n",
                comp.covered_turns,
                comp.summary.trim()
            ));
            let delta_turns = total_history_turns
                .saturating_sub(comp.covered_turns)
                .min(prior_history.len());
            if delta_turns > 0 {
                out.push_str("[RECENT TURNS SINCE COMPACTION]:\n");
                let start = prior_history.len() - delta_turns;
                for (i, h) in prior_history[start..].iter().enumerate() {
                    out.push_str(&format!(
                        "{}. User: \"{}\" -> {}\n",
                        comp.covered_turns + i + 1,
                        h.goal,
                        h.summary
                    ));
                }
            }
            if include_recent_actions {
                let delta_actions = total_actions_count
                    .saturating_sub(comp.covered_actions)
                    .min(recent_actions.len());
                if delta_actions > 0 {
                    out.push_str("[RECENT ACTIONS SINCE COMPACTION]:\n");
                    let start = recent_actions.len() - delta_actions;
                    for act in &recent_actions[start..] {
                        out.push_str(&format!("- {}\n", act));
                    }
                }
            }
            return out;
        }
    }

    if !prior_history.is_empty() {
        out.push_str("[PRIOR TURNS IN THIS SESSION] (only background: \"it\" and \"that\" mean the newest, and an older job is over unless they name it):\n");
        for (i, h) in prior_history.iter().rev().take(6).rev().enumerate() {
            out.push_str(&format!(
                "{}. User: \"{}\" -> {}\n",
                i + 1,
                h.goal,
                h.summary
            ));
        }
    }
    if include_recent_actions && !recent_actions.is_empty() {
        out.push_str("[RECENT ACTIONS CARRIED OVER]:\n");
        for act in recent_actions.iter().rev().take(6).rev() {
            out.push_str(&format!("- {}\n", act));
        }
    }
    out
}

fn is_chess_snap(snap: &UiSnapshot) -> bool {
    let title = snap.window.title.to_ascii_lowercase();
    let doc_url = snap
        .nodes
        .iter()
        .find(|n| n.role == "doc")
        .and_then(|n| n.value.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    title.contains("chess.com")
        || title.contains("lichess")
        || doc_url.contains("chess.com")
        || doc_url.contains("lichess.org")
}

pub(crate) fn chess_board_rect(snap: &UiSnapshot) -> Option<buadive_uia::Rect> {
    if !is_chess_snap(snap) {
        return None;
    }
    snap.nodes
        .iter()
        .find(|n| {
            n.role == "img"
                && n.rect.width() >= 260
                && n.rect.height() >= 260
                && (n.rect.width() - n.rect.height()).abs() <= 24
        })
        .map(|n| n.rect)
        .or_else(|| {
            let avatar = snap
                .nodes
                .iter()
                .find(|n| n.role == "img" && n.name.starts_with("Avatar") && n.rect.left > 100)?;
            let settings = snap.nodes.iter().find(|n| {
                n.role == "btn" && n.name == "Settings" && n.rect.left > avatar.rect.left + 260
            })?;
            let size = settings.rect.left - avatar.rect.left;
            let top = avatar.rect.bottom + 20;
            Some(buadive_uia::Rect {
                left: avatar.rect.left,
                top,
                right: avatar.rect.left + size,
                bottom: top + size,
            })
        })
}

fn should_convert_mid_turn_wait(
    dom_changed_mid_turn: bool,
    step_idx: usize,
    planned: &PlannedStep,
) -> bool {
    dom_changed_mid_turn
        && step_idx == 0
        && planned.tool == "wait"
        && !crate::executor::has_semantic_dom_watch(&planned.args)
}

pub(crate) fn is_chess_move_number(s: &str) -> bool {
    let t = s.trim();
    let Some(num) = t.strip_suffix('.') else {
        return false;
    };
    !num.is_empty() && num.len() <= 3 && num.chars().all(|c| c.is_ascii_digit())
}

pub(crate) fn is_chess_san_move(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 2 || t.len() > 8 || t.contains(' ') {
        return false;
    }
    if matches!(t, "O-O" | "O-O-O" | "O-O+" | "O-O#" | "O-O-O+" | "O-O-O#" | "0-0" | "0-0-0") {
        return true;
    }
    let first = t.as_bytes()[0];
    let starts_ok = matches!(first, b'K' | b'Q' | b'R' | b'B' | b'N' | b'a'..=b'h');
    let has_rank = t.bytes().any(|b| matches!(b, b'1'..=b'8'));
    let chars_ok = t.bytes().all(|b| {
        matches!(
            b,
            b'K' | b'Q' | b'R' | b'B' | b'N' | b'a'..=b'h' | b'1'..=b'8' | b'x' | b'=' | b'+' | b'#' | b'!' | b'?'
        )
    });
    starts_ok && has_rank && chars_ok
}

pub(crate) fn is_chess_game_over(snap: &UiSnapshot) -> bool {
    snap.nodes.iter().any(|n| {
        let low = n.name.trim().to_ascii_lowercase();
        low == "rematch"
            || low == "new bot"
            || low.contains("you beat ")
            || low.contains("you won")
            || low.contains("by checkmate")
            || low.contains("stalemate")
            || low.contains("draw by")
            || (is_chess_san_move(n.name.trim()) && low.ends_with('#'))
    })
}

fn should_reject_premature_chess_done(snap: &UiSnapshot, goal: &str) -> bool {
    if !is_chess_snap(snap) || is_chess_game_over(snap) {
        return false;
    }
    let g = goal.to_ascii_lowercase();
    g.split(|c: char| !c.is_alphanumeric())
        .any(|w| matches!(w, "checkmate" | "mate" | "beat" | "win"))
}

/// Extracts the visible algebraic move list and turn/game-over state from a live Chess.com /
/// Lichess UIA snapshot so the model NEVER wastes a standalone 5s `wait` turn when it's already
/// White's turn!
fn chess_live_game_state(snap: &UiSnapshot) -> String {
    if is_chess_game_over(snap) {
        return "LIVE GAME STATE: GAME OVER. Verify the result and winner. A rematch button alone does not establish a win.\n".into();
    }

    let mut pairs: Vec<(String, Vec<String>)> = Vec::new();
    let mut cur_num: Option<String> = None;
    let mut cur_moves: Vec<String> = Vec::new();
    for node in &snap.nodes {
        if !matches!(node.role.as_str(), "text" | "btn" | "link" | "item") {
            continue;
        }
        let name = node.name.trim();
        if is_chess_move_number(name) {
            if let Some(num) = cur_num.take() {
                pairs.push((num, std::mem::take(&mut cur_moves)));
            }
            cur_num = Some(name.to_string());
        } else if cur_num.is_some() && cur_moves.len() < 2 && is_chess_san_move(name) {
            cur_moves.push(name.to_string());
        }
    }
    if let Some(num) = cur_num {
        pairs.push((num, cur_moves));
    }

    if pairs.is_empty() {
        if !snap.nodes.iter().any(|n| n.name.trim() == "Starting Position") {
            return "LIVE GAME STATE: No readable move list. Verify turn from the board.\n".into();
        }
        return "LIVE GAME STATE: New game (no moves yet) | WHITE TO MOVE NOW — play your opening move IMMEDIATELY!\n".into();
    }

    let tail_str: String = pairs
        .iter()
        .rev()
        .take(5)
        .rev()
        .map(|(num, mvs)| {
            if mvs.is_empty() {
                num.clone()
            } else {
                format!("{num} {}", mvs.join(" "))
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    let last_count = pairs.last().map(|(_, m)| m.len()).unwrap_or(0);
    let last_move = pairs
        .last()
        .and_then(|(_, m)| m.last())
        .map(String::as_str)
        .unwrap_or("");
    if last_count == 0 {
        return format!("LIVE GAME STATE: Incomplete row [{tail_str}]. Verify turn from the board.\n");
    }
    if last_count == 2 {
        format!(
            "LIVE GAME STATE: Recent moves [{tail_str}] | WHITE TO MOVE NOW (opponent already replied '{last_move}') — play your next move IMMEDIATELY; NEVER emit a standalone wait turn!\n"
        )
    } else {
        format!(
            "LIVE GAME STATE: Recent moves [{tail_str}] | Last recorded move: White '{last_move}'. If the board image already shows Black's reply, play immediately; otherwise wait(until_change:true, ms:3000).\n"
        )
    }
}

/// Dynamically computes exact screen pixel centers for all 64 squares (`a1..h8`) on Chess.com /
/// Lichess directly from the live square board UIA bounding box (zero hardcoded screen coords!).
fn chess_board_hint(snap: &UiSnapshot) -> Option<String> {
    let board_rect = chess_board_rect(snap)?;

    let w = board_rect.width() as f64;
    let h = board_rect.height() as f64;
    let files = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'];
    let mut fx = Vec::with_capacity(8);
    let mut ry = Vec::with_capacity(8);
    for i in 0..8 {
        let cx = (board_rect.left as f64 + (i as f64 + 0.5) * w / 8.0).round() as i32;
        let cy = (board_rect.top as f64 + (i as f64 + 0.5) * h / 8.0).round() as i32;
        fx.push(format!("{}={}", files[i], cx));
        ry.push(format!("{}={}", 8 - i, cy));
    }
    let state_line = chess_live_game_state(snap);
    Some(format!(
        "EXACT CHESS BOARD COORDS (8x8 [{},{}..{},{}], play a move with [click(from_x,from_y), click(to_x,to_y), wait(until_change:true, delay_ms:450, ms:3500)]):\n- Files (x, White at bottom): {}\n- Ranks (y, White at bottom): {}\n(If Black is at bottom, reverse files h..a and ranks 1..8.)\n{}",
        board_rect.left,
        board_rect.top,
        board_rect.right,
        board_rect.bottom,
        fx.join(" "),
        ry.join(" "),
        state_line
    ))
}

/// Dynamically computes Blender's 3D Viewport and Scripting Text Editor centers from the live
/// Blender window rect so ANY 3D model can be generated in one fast native `bpy` sweep!
fn blender_workspace_hint(snap: &UiSnapshot) -> Option<String> {
    if !snap.window.process_name.to_ascii_lowercase().contains("blender") {
        return None;
    }
    let r = snap.window.rect;
    let w = r.width();
    let h = r.height();
    if w < 300 || h < 300 {
        return None;
    }
    let vp_x = r.left + (w * 42) / 100;
    let vp_y = r.top + (h * 46) / 100;
    let te_x = r.left + (w * 52) / 100;
    let te_y = r.top + (h * 45) / 100;
    Some(format!(
        "BLENDER WORKSPACE COORDS (window [{},{}..{},{}]): 3D Viewport=({vp_x},{vp_y}), Scripting Text Editor=({te_x},{te_y}).\nFASTEST WAY TO BUILD ANY COLORED 3D SCENE IN 1 TURN: [hotkey('escape'), hotkey('ctrl+pageup'), hotkey('alt+n', x:{te_x}, y:{te_y}), clipboard_write(text:'import bpy, math\\n...', paste:true, x:{te_x}, y:{te_y}), hotkey('alt+p', x:{te_x}, y:{te_y}), hotkey('ctrl+pagedown'), hotkey('z', x:{vp_x}, y:{vp_y}), hotkey('2', x:{vp_x}, y:{vp_y}), hotkey('numpad1', x:{vp_x}, y:{vp_y}), hotkey('home', x:{vp_x}, y:{vp_y}), drag(button:'middle', dx:-150, dy:85)]. Keep ground compact (~7x7) so the hero model fills the frame, put front details (door/windows/face) on -Y, and end bpy script with bpy.ops.object.select_all(action='DESELECT')!\n",
        r.left, r.top, r.right, r.bottom
    ))
}

/// Dynamically computes clean side-by-side layout anchor coordinates inside Excalidraw's live `doc`.
fn excalidraw_canvas_hint(snap: &UiSnapshot) -> Option<String> {
    let title = snap.window.title.to_ascii_lowercase();
    let doc = snap.nodes.iter().find(|n| n.role == "doc")?;
    let url = doc.value.as_deref().unwrap_or("").to_ascii_lowercase();
    if !title.contains("excalidraw") && !url.contains("excalidraw.com") {
        return None;
    }
    let r = doc.rect;
    let w = r.width();
    let h = r.height();
    if w < 400 || h < 300 {
        return None;
    }
    let cx = r.left + w / 2;
    let cy = r.top + (h * 48) / 100;
    let left_x = r.left + (w * 32) / 100;
    let right_x = r.left + (w * 74) / 100;
    let label_y = r.top + (h * 72) / 100;
    Some(format!(
        "EXCALIDRAW: ALWAYS select tools by stable name (`click {{\"name\":\"Ellipse\"}}`, `\"Rectangle\"`, `\"Line\"`, `\"Text\"`, `\"Selection\"`, `\"transparent\"`, `\"Send to back — Ctrl+Shift+[\"` — NEVER numeric IDs that shift when panels open!). Batch clear (`ctrl+a`, `delete`) + ALL shapes & labels in ONE single sweep! Draw enclosing circles/boxes FIRST with `\"transparent\"` fill (or switch to `\"Selection\"`, click its border, and invoke `Send to back`). Connect boxes using `[RECENT CANVAS SHAPES]` exact edge midpoints. Press `escape` or click empty canvas to deselect cleanly. CANVAS LAYOUT (doc [{},{}..{},{}]): Paste lands at Center=({cx},{cy}). For side-by-side comparison: Left slot=({left_x},{cy}), Center VS=({cx},{cy}), Right slot=({right_x},{cy}), Below-Left label=({left_x},{label_y}), Below-Right label=({right_x},{label_y}).\n",
        r.left, r.top, r.right, r.bottom
    ))
}

fn is_canvas_app_snap(snap: &UiSnapshot) -> bool {
    let title = snap.window.title.to_ascii_lowercase();
    let proc = snap.window.process_name.to_ascii_lowercase();
    let doc_url = snap
        .nodes
        .iter()
        .find(|n| n.role == "doc")
        .and_then(|n| n.value.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    [
        "excalidraw", "figma", "figjam", "tldraw", "miro", "canva", "whiteboard", "photopea",
        "photoshop", "krita", "gimp", "mspaint", "paint", "blender", "draw.io", "diagrams.net",
        "lucidchart", "illustrator", "chess.com", "lichess",
    ]
    .iter()
    .any(|k| title.contains(k) || proc.contains(k) || doc_url.contains(k))
}

fn needs_canvas_vision(snap: &UiSnapshot, goal: &str, round: usize) -> bool {
    let interactive_count = snap.nodes.iter().filter(|n| n.is_interactive()).count();
    if interactive_count <= 8 || is_canvas_app_snap(snap) {
        return true;
    }
    if round == 1 {
        let g = goal.to_ascii_lowercase();
        let spatial_goal = [
            "draw ", "circle", "ellipse", "rectangle", "square", "arrow", "sketch", "diagram",
            "donut", "torus", "cube", "mesh", "highlight", "annotate", "point to",
        ]
        .iter()
        .any(|k| g.contains(k));
        if spatial_goal {
            return true;
        }
    }
    false
}

/// Bound idle planning, including alternation between the same few actions.
/// A productive task can keep working across provider context rollovers.
#[derive(Default)]
struct Progress {
    goal: String,
    idle: usize,
    warned: bool,
    recent: std::collections::VecDeque<u64>,
}

impl Progress {
    fn stalled(&mut self, goal: &str) -> bool {
        if self.goal != goal {
            self.goal = goal.into();
            self.idle = 0;
            self.warned = false;
            self.recent.clear();
        }
        self.idle += 1;
        self.idle > 3
    }

    /// Once per request, being stuck asks for another way instead of ending the job.
    fn try_another_way(&mut self) -> bool {
        if self.warned {
            return false;
        }
        self.warned = true;
        self.idle = 1;
        true
    }

    fn observe(&mut self, action: &PlannedStep, changed: bool) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        action.tool.hash(&mut h);
        action.args.hash(&mut h);
        let key = h.finish();
        let passive = matches!(action.tool.as_str(), "wait" | "watch_dom" | "inspect" | "screenshot" | "snippet");
        if changed || (!passive && !self.recent.contains(&key)) {
            self.idle = 0;
        }
        if self.recent.len() == 64 { self.recent.pop_front(); }
        self.recent.push_back(key);
    }
}

#[test]
fn productive_tasks_continue_beyond_24_but_idle_plans_stop() {
    let mut progress = Progress::default();
    for i in 0..40 {
        assert!(!progress.stalled("organize"));
        progress.observe(&PlannedStep { tool:"click".into(), args:serde_json::json!({"id":i}) }, false);
    }
    for _ in 0..3 {
        assert!(!progress.stalled("organize"));
        progress.observe(&PlannedStep { tool:"inspect".into(), args:serde_json::json!({}) }, false);
    }
    assert!(progress.stalled("organize"));
    assert!(progress.try_another_way() && !progress.stalled("organize"));
    assert!(!progress.try_another_way());
    assert!(!progress.stalled("new request"));
}

// Display only the short user-facing action plan in the response envelope.
fn public_plan(raw: &str) -> Option<String> {
    let fields = raw.trim_start().strip_prefix('{')?.trim_start().strip_prefix("\"thought\"")?;
    let value = fields.trim_start().strip_prefix(':')?.trim_start();
    let plan = serde_json::Deserializer::from_str(value).into_iter::<String>().next()?.ok()?;
    (!plan.trim().is_empty()).then(|| plan.trim().chars().take(240).collect())
}

/// The text of a top-level `"done"` answer, as far as it has arrived. A `done` step inside a batch
/// doesn't count: the steps before it haven't run yet.
fn partial_answer(raw: &str) -> Option<String> {
    let mut rest = raw[raw.find('{')? + 1..].trim_start();
    loop {
        let mut key = serde_json::Deserializer::from_str(rest).into_iter::<String>();
        let name = key.next()?.ok()?;
        rest = rest[key.byte_offset()..].trim_start().strip_prefix(':')?.trim_start();
        if name == "done" { break; }
        let mut value = serde_json::Deserializer::from_str(rest).into_iter::<serde_json::Value>();
        // A confirmation of something visible is never written out.
        if value.next()?.ok()? == true && name == "quiet" { return None; }
        rest = rest[value.byte_offset()..].trim_start().strip_prefix(',')?.trim_start();
    }
    let text = rest.strip_prefix('"')?;
    let mut escaped = false;
    let end = text.find(|c| {
        let closes = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        closes
    });
    let mut text = &text[..end.unwrap_or(text.len())];
    // An escape cut in half, or half of a surrogate pair, waits for the rest.
    for _ in 0..3 {
        if let Ok(answer) = serde_json::from_str::<String>(&format!("\"{text}\"")) {
            return (!is_placeholder_done(&answer)).then_some(answer);
        }
        text = &text[..text.rfind('\\')?];
    }
    None
}

fn ready_reply(raw: &str) -> bool {
    raw.trim().eq_ignore_ascii_case("READY") ||
        matches!(extract_decision(raw), Ok(AgentDecision::Done { summary, .. }) if summary.trim().eq_ignore_ascii_case("READY"))
}

#[cfg(test)]
fn model_error(raw: &str, model: &str) -> String {
    if let Some(quota) = provider_limit(raw, model) { return quota; }
    let low = raw.to_ascii_lowercase();
    if ["network is unreachable","connection refused","connection reset","dns error",
        "failed to connect","error sending request","no such host","internet disconnected",
        "network error","connection timed out"].iter().any(|e|low.contains(e)) {
        return "Network connection weak or unavailable. Check your internet and retry.".into();
    }
    if low.contains("timeout") || low.contains("timed out") {
        return "Model took too long. Check the connection or choose another model in Settings.".into();
    }
    if ["unauthorized","sign in","not authenticated","401","invalid api key"].iter().any(|e|low.contains(e)) {
        return format!("Sign in again for {model} in Settings.");
    }
    format!("{model} unavailable. Choose a working model in Settings.")
}

fn provider_limit(raw: &str, provider: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let label = if ["quota reached", "quota exceeded", "quota exhausted", "insufficient_quota",
        "usage limit reached", "hit your usage limit", "exceeded your current quota"]
        .iter().any(|p| lower.contains(p)) {
        "quota reached"
    } else if ["rate limit reached", "rate limit exceeded", "rate_limit_exceeded",
        "too many requests", "http 429"].iter().any(|p| lower.contains(p)) {
        "rate limited"
    } else {
        return None;
    };
    let reset = lower.split_once("resets in ").and_then(|(_, s)| s.split_whitespace().next())
        .map(|s| s.trim_end_matches(['.', ',', '"']))
        .filter(|s| s.len() <= 24 && s.starts_with(|c: char| c.is_ascii_digit())
            && s.ends_with(['s', 'm', 'h', 'd'])
            && s.chars().all(|c| c.is_ascii_digit() || "smhd".contains(c)));
    Some(match reset {
        Some(delay) => format!("{provider} {label}. Resets in {delay}. Switch providers or retry later."),
        None => format!("{provider} {label}. Switch providers or retry later."),
    })
}

fn is_placeholder_done(summary: &str) -> bool {
    let s = summary.trim();
    if s.is_empty() {
        return true;
    }
    let alnum = s.chars().filter(|c| c.is_alphanumeric()).count();
    if alnum < 2 {
        return true;
    }
    matches!(
        s.to_ascii_lowercase().as_str(),
        "..." | "…" | "concise verified result" | "<verified summary>"
    )
}

fn drawing_request(goal: &str) -> bool {
    goal.split(|c: char| !c.is_alphanumeric()).any(|word|
        matches!(word.to_ascii_lowercase().as_str(), "draw" | "sketch" | "illustrate" | "drawing"))
}

fn missing_draw_tool(summary: &str) -> bool {
    let s = summary.to_ascii_lowercase().replace('’', "'");
    ["can't draw", "cannot draw", "unable to draw", "no drawing tool", "can't access the canvas"]
        .iter().any(|phrase| s.contains(phrase))
}

/// Whether a confirmation also says that something went wrong, so it must be shown.
pub(crate) fn mentions_problem(summary: &str) -> bool {
    let low = summary.to_ascii_lowercase().replace('’', "'");
    low.split(|c: char| !c.is_alphanumeric() && c != '\'').any(|word| {
        ["n't", "fail", "error", "permission"].iter().any(|part| word.contains(part))
            || ["not", "no", "cannot", "unable", "missing", "instead", "but", "however", "unconfirmed"].contains(&word)
    })
}

/// The topmost window at a point. The list goes from front to back.
fn window_under(windows: &[buadive_uia::WindowInfo], mouse: Option<(i32, i32)>) -> Option<&buadive_uia::WindowInfo> {
    let (x, y) = mouse?;
    windows.iter().find(|w| !w.is_minimized && !buadive_uia::is_self_window(w) && w.rect.contains_point(x, y))
}

/// What the user works in while our own window is in front: the one under the mouse, or the topmost one.
fn window_in_use(windows: &[buadive_uia::WindowInfo], mouse: Option<(i32, i32)>) -> Option<&buadive_uia::WindowInfo> {
    window_under(windows, mouse).or_else(|| windows.iter().find(|w| !w.is_minimized && !buadive_uia::is_self_window(w)))
}

pub fn build_turn_system_prompt(cfg: &AppConfig, model: &str, effort: buadive_core::ReasoningEffort) -> String {
    let base = crate::model_profile::ModelPromptProfile::for_model(&cfg.provider, model, effort)
        .build_system_prompt(system_prompt());
    let base = if cfg.shows_answers_on_screen() { base + crate::prompt::ON_SCREEN_ANSWERS } else { base };
    if cfg.confirm_dialog_enabled { base } else { base + crate::prompt::FULL_CONTROL }
}

fn should_prewarm_standby_session(turns_in_session: usize, precompact_trigger_turn: usize) -> bool {
    turns_in_session + 1 >= precompact_trigger_turn
}

fn is_clarification_or_incomplete(summary: &str) -> bool {
    let s = summary.trim();
    let low = s.to_ascii_lowercase();
    s.ends_with('?')
        || missing_draw_tool(s)
        || low.starts_with("incomplete:")
        || low.contains("is incomplete")
        || low.contains("please specify")
        || low.contains("haven't said what")
        || low.contains("what would you like me to")
        || low.contains("unable to verify")
        || low.contains("cannot verify")
        || low.contains("canvas is blank")
        || low.contains("nothing was drawn")
}

#[cfg(test)]
mod tests {
    #[test]
    fn our_own_window_is_never_the_one_in_use() {
        let window = |hwnd, title: &str, left: i32, is_minimized| buadive_uia::WindowInfo {
            hwnd,
            title: title.into(),
            process_name: "app.exe".into(),
            class_name: String::new(),
            rect: buadive_uia::Rect { left, top: 0, right: left + 800, bottom: 600 },
            is_minimized,
            is_maximized: false,
            is_foreground: false,
        };
        let windows = [window(1, "BUA Dive", 0, false), window(2, "Hidden", 0, true), window(3, "Notes", 0, false), window(4, "Mail", -1000, false)];
        let used = |mouse| super::window_in_use(&windows, mouse).map(|w| w.hwnd);
        assert_eq!(used(Some((100, 100))), Some(3));
        assert_eq!(used(Some((-500, 100))), Some(4), "also on the second screen");
        assert_eq!(used(Some((5000, 100))), Some(3));
        assert_eq!(super::window_under(&windows, None).map(|w| w.hwnd), None);
    }

    #[test]
    fn full_control_is_told_to_the_ai_only_when_it_is_on() {
        let mut cfg = buadive_core::AppConfig::default();
        let told = |cfg: &buadive_core::AppConfig| super::build_turn_system_prompt(cfg, "m", buadive_core::ReasoningEffort::Low).contains("FULL CONTROL");
        assert!(!told(&cfg));
        cfg.confirm_dialog_enabled = false;
        assert!(told(&cfg));
    }

    #[test]
    fn readiness_and_status_are_distinct() {
        assert!(super::ready_reply(r#"{"done":"READY"}"#));
        assert!(!super::ready_reply(r#"{"tool":"click","args":{}}"#));
        assert!(!super::ready_reply("not ready"));
        assert!(super::model_error("dns error", "Test").contains("Network"));
        assert!(!super::model_error("quota exceeded", "Test").contains("Network"));
        assert!(super::model_error("invalid model", "Test").contains("Settings"));
        assert_eq!(super::public_plan(r#"{"thought":"Choose shapes","steps":["#).as_deref(),Some("Choose shapes"));
        assert!(super::public_plan(r#"{"thought":"Choos"#).is_none());
    }

    #[test]
    fn a_missing_canvas_report_is_not_success() {
        assert!(super::drawing_request("Open paint? And draw a Lamborghini"));
        assert!(!super::drawing_request("Open the drawer"));
        assert!(super::is_clarification_or_incomplete(
            "Paint is open, but I can’t draw on its canvas with the tools available in this session."));
    }

    #[test]
    fn quota_notices_keep_the_reset_time_and_drop_the_upsell() {
        let warning = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h13m56s.";
        assert_eq!(super::provider_limit(warning, "Antigravity").unwrap(),
            "Antigravity quota reached. Resets in 1h13m56s. Switch providers or retry later.");
        assert!(super::provider_limit("HTTP 429 Too Many Requests", "API").is_some());
        assert!(super::provider_limit("invalid JSON", "API").is_none());
    }

    #[test]
    fn answers_can_be_read_while_they_arrive() {
        let part = super::partial_answer;
        assert_eq!(part(r#"{"done":"Red, gre"#).as_deref(), Some("Red, gre"));
        assert_eq!(part("```json\n{ \"thought\": \"Say \\\"done\\\"\", \"done\" : \"Red").as_deref(), Some("Red"));
        assert_eq!(part(r#"{"done":"Say \"hi\" now"}"#).as_deref(), Some("Say \"hi\" now"));
        // Escapes cut in half.
        assert_eq!(part(r#"{"done":"One line\"#).as_deref(), Some("One line"));
        assert_eq!(part(r#"{"done":"Smile \ud83d\ude"#).as_deref(), Some("Smile "));
        // No answer yet, or a claim about steps that have not run.
        for raw in [r#"{"quiet":true,"done":"Opened GitHub"}"#, "", "{", r#"{"do"#, r#"{"done":"#, r#"{"done":""#, r#"{"done":"..."#, r#"{"thought":"The done"#,
            r#"{"tool":"click","args":{"done":"x"}}"#,
            r#"{"steps":[{"tool":"done","args":{"summary":"Opened it"}}]}"#] {
            assert_eq!(part(raw), None, "{raw}");
        }
        // Every prefix of a full answer only ever adds to what is on screen.
        let full = r#"{"thought":"x","done":"Caf\u00e9 \ud83d\ude00 costs \"5\"\nBye"}"#;
        let mut last = String::new();
        for (i, _) in full.char_indices() {
            if let Some(now) = part(&full[..i]) {
                assert!(now.starts_with(&last), "{last:?} -> {now:?}");
                last = now;
            }
        }
        assert_eq!(last, "Café 😀 costs \"5\"\nBye");

        let mut live = super::LiveStatus { draft_text: last, ..Default::default() };
        live.publish_reply("Done");
        assert!(live.draft_text.is_empty());
    }

    #[test]
    fn confirmations_that_mention_a_problem_are_shown() {
        for text in ["Opened GitHub", "Switched to Notes.", "Opened https://github.com", "Paused the video"] {
            assert!(!super::mentions_problem(text), "{text}");
        }
        for text in ["Opened Chrome, but the page is blank", "Chrome launched, but I can’t confirm the window",
            "Opened Safari instead", "Accessibility permission missing", "Opened it; sign-in failed", "Page not found"] {
            assert!(super::mentions_problem(text), "{text}");
        }
        let mut live = super::LiveStatus { output_quiet: true, ..Default::default() };
        live.publish_reply("42");
        assert!(!live.output_quiet, "a new reply is shown unless marked");
    }

    #[test]
    fn activity_and_reply_clock_are_independent() {
        let mut live = super::LiveStatus::default();
        live.begin_tool("open_url", &serde_json::Value::Null);
        assert_eq!(live.activity, super::Activity::Acting);
        live.publish_reply("Opened");
        let clock = live.output_clock.clone();
        assert!(chrono::NaiveTime::parse_from_str(&clock, "%H:%M:%S").is_ok());
        live.begin_tool("watch_dom", &serde_json::Value::Null);
        assert_eq!(live.activity, super::Activity::Watching);
        assert_eq!(live.output_clock, clock);
        assert_eq!(live.output_text, "Opened");
        live.begin_tool("screenshot", &serde_json::Value::Null);
        assert_eq!(live.activity, super::Activity::Reading);
    }

    use super::*;

    #[test]
    fn merges_multi_clause_voice_instructions_without_erasing_earlier_clauses() {
        let m1 = merge_voice_clauses("Niko Omilana", "And play his most popular video");
        let m2 = merge_voice_clauses(&m1, "And comment Good video.");
        assert_eq!(m2, "Niko Omilana. And play his most popular video. And comment Good video.");
        assert!(is_explicit_correction("Actually open Spotify instead"));
        assert!(!is_explicit_correction("And play his most popular video"));
    }

    #[test]
    fn join_voice_noun_phrase_across_silence() {
        assert_eq!(super::merge_voice_clauses("Can you draw a", "car like a Lamborghini"), "Can you draw a car like a Lamborghini");
    }

    #[test]
    fn typed_refinement_preserves_the_voice_goal() {
        let mut input = SteerEvent::voice_final("Draw a house", 3).in_session(1);
        let edit = SteerEvent::text_final("make it red", 3).in_session(2);
        apply_cumulative_voice_update(&mut input, &mut String::new(), &edit);
        assert_eq!(input.text, "Draw a house. make it red");
    }

    #[test]
    fn multi_clause_streaming_partials_never_erase_earlier_clause() {
        let mut input = SteerEvent::voice_final("Open Google Docs.", 3)
            .in_session(10)
            .in_utterance(1);
        let mut prefix = String::new();

        let p1 = SteerEvent::voice_partial("and type heading", "and type heading", 3)
            .in_session(10)
            .in_utterance(2);
        apply_cumulative_voice_update(&mut input, &mut prefix, &p1);
        assert_eq!(input.text, "Open Google Docs. and type heading");

        // Second partial of utterance #2 must KEEP "Open Google Docs." intact!
        let p2 = SteerEvent::voice_partial("and type heading one what's up", "one what's up", 6)
            .in_session(10)
            .in_utterance(2);
        apply_cumulative_voice_update(&mut input, &mut prefix, &p2);
        assert_eq!(input.text, "Open Google Docs. and type heading one what's up");

        // A correction keeps the earlier words and is marked as the part that wins
        let corr = SteerEvent::voice_final("Actually open YouTube instead.", 4)
            .in_session(10)
            .in_utterance(3);
        apply_cumulative_voice_update(&mut input, &mut prefix, &corr);
        assert_eq!(
            input.text,
            "Open Google Docs. and type heading one what's up. Correction (newer words win): Actually open YouTube instead."
        );

        // Only a real discard clears
        let discard = SteerEvent::voice_final("Scratch that", 2).in_session(10).in_utterance(4);
        apply_cumulative_voice_update(&mut input, &mut prefix, &discard);
        assert_eq!(input.text, "Scratch that");
        assert!(prefix.is_empty());
    }

    #[test]
    fn a_correction_keeps_the_rest_of_the_request() {
        let mut input = SteerEvent::voice_final("Book a table for four on Friday", 7)
            .in_session(3)
            .in_utterance(1);
        let mut prefix = String::new();
        // The correction arrives in pieces and is marked once.
        for text in ["actually make it", "actually make it Saturday"] {
            let part = SteerEvent::voice_partial(text, text, 3).in_session(3).in_utterance(2);
            assert!(agenda::route(&input, &part).is_none());
            assert!(apply_cumulative_voice_update(&mut input, &mut prefix, &part));
        }
        assert_eq!(
            input.text,
            "Book a table for four on Friday. Correction (newer words win): actually make it Saturday"
        );
        assert!(instant_launch(&input, &buadive_cursor::AppCatalog::default()).is_none());
    }

    #[test]
    fn filler_does_not_enter_the_goal() {
        let mut input = SteerEvent::voice_final("Draw a house", 3).in_session(3).in_utterance(1);
        let mut prefix = String::new();
        for (id, text) in [(2, "Um"), (3, "Thank you."), (4, "うん。")] {
            let ev = SteerEvent::voice_final(text, 1).in_session(3).in_utterance(id);
            assert!(!apply_cumulative_voice_update(&mut input, &mut prefix, &ev), "{text}");
        }
        assert_eq!(input.text, "Draw a house");
        // A wrong first guess is taken out again when the sentence turns out to be filler.
        let guess = SteerEvent::voice_partial("the tank", "the tank", 2).in_session(3).in_utterance(5);
        assert!(apply_cumulative_voice_update(&mut input, &mut prefix, &guess));
        let fixed = SteerEvent::voice_final("Thank you", 2).in_session(3).in_utterance(5);
        assert!(!apply_cumulative_voice_update(&mut input, &mut prefix, &fixed));
        assert_eq!(input.text, "Draw a house");
        assert!(input.is_final);
    }

    fn job_with_parts(parts: &[&str], finished: &[usize]) -> TaskRecord {
        let mut task = TaskRecord::from_utterance(&SteerEvent::voice_final("Plan the trip", 3));
        task.apply_checklist(Some(parts.iter().map(|p| p.to_string()).collect()), finished);
        task
    }

    #[test]
    fn done_is_refused_until_every_part_is_finished() {
        let mut task = job_with_parts(&["find a train", "book a room", "pack a list", "mail Ana", "set a reminder"], &[1]);
        let mut guard = DoneGuard::default();
        // One action per part, and a "done" after each: refused every time while something is open.
        for part in 2..=5 {
            let note = guard.refuse(&task, "Found the train.", part).expect("parts are open");
            assert!(note.starts_with(&format!("Still open: {part}. ")) && note.contains("Do them now."), "{note}");
            task.apply_checklist(None, &[part]);
        }
        assert!(guard.refuse(&task, "All five parts are done.", 6).is_none());
        assert_eq!(with_open_items("All done.".into(), &task), "All done.");
        // Without a checklist nothing changes.
        assert!(DoneGuard::default().refuse(&job_with_parts(&[], &[]), "Done.", 0).is_none());
    }

    #[test]
    fn a_stuck_or_blocked_job_ends_instead_of_looping() {
        let task = job_with_parts(&["find a train", "book a room"], &[1]);
        let mut guard = DoneGuard::default();
        assert!(guard.refuse(&task, "Found it.", 3).is_some());
        assert!(guard.refuse(&task, "Found it.", 3).is_some());
        assert!(guard.refuse(&task, "Found it.", 3).is_none(), "accepted without a new action");
        assert!(guard.refuse(&task, "Found it.", 4).is_some(), "a new action starts over");
        assert_eq!(with_open_items("Found it.".into(), &task), "Found it. Not done: 2. book a room.");
        for honest in ["Which room do you want?", "The room can’t be booked: the site is down.", "Please sign in first."] {
            assert!(DoneGuard::default().refuse(&task, honest, 1).is_none(), "{honest}");
            assert_eq!(with_open_items(honest.into(), &task), honest);
        }
        let mut endless = DoneGuard::default();
        assert_eq!((1..200).filter(|n| endless.refuse(&task, "Found it.", *n).is_some()).count(), 24);
    }

    #[test]
    fn a_plan_without_steps_ends_a_finished_job() {
        let mut task = job_with_parts(&[], &[]);
        let mut log = super::PlanLog::default();
        // Nothing done yet: ask again, and do not keep it for later.
        log.planned_nothing("where is it");
        log.planned_nothing("where is it");
        assert!(!log.is_finished("where is it", &task) && log.is_meaningless("where is it", &task));
        // A note is the whole answer.
        log.worked("where is it", "note");
        task.record_effect(1, "note", "Wrote a note", super::VerificationState::Executed);
        assert!(!log.is_finished("where is it", &task));
        log.planned_nothing("where is it");
        assert!(log.is_finished("where is it", &task) && !log.is_meaningless("where is it", &task));
        assert!(!log.is_finished("where is it", &job_with_parts(&["find it", "open it"], &[1])));
        // New words are not answered by the old note.
        assert!(!log.is_finished("where is the other one", &task));
        // Any other action needs the same empty answer twice, and a failed one is never finished.
        log.worked("open it", "click");
        log.planned_nothing("open it");
        assert!(!log.is_finished("open it", &task));
        log.planned_nothing("open it");
        assert!(log.is_finished("open it", &task));
        log.failed("open it");
        log.planned_nothing("open it");
        log.planned_nothing("open it");
        assert!(!log.is_finished("open it", &task));
        // Looking is not doing.
        log.worked("open it", "screenshot");
        log.planned_nothing("open it");
        log.planned_nothing("open it");
        assert!(!log.is_finished("open it", &task));
    }

    #[test]
    fn success_means_that_everything_was_done() {
        let task = job_with_parts(&["find a train", "book a room"], &[1]);
        assert_eq!(task.steps(), (1, 2));
        assert!(!super::really_done("Here it is.", &task));
        let done = job_with_parts(&["find a train", "book a room"], &[1, 2]);
        assert!(super::really_done("Here it is. Your room is booked.", &done));
        for text in ["Which room do you want?", "I couldn't open the page."] {
            assert!(!super::really_done(text, &done), "{text}");
        }
    }

    #[test]
    fn continue_takes_up_the_last_job_with_its_open_parts() {
        assert_eq!(goal_to_continue(" Plan the trip ").as_deref(), Some("Plan the trip"));
        assert!(goal_to_continue("continue").is_none() && goal_to_continue("").is_none());
        let note = continue_note(&job_with_parts(&["find a train", "book a room"], &[1]));
        assert!(note.starts_with("[CONTINUE]") && note.contains("Still open: 2. book a room."), "{note}");
        assert!(!continue_note(&job_with_parts(&[], &[])).contains("Still open"));
        // The rest of "continue with the hotel" is added to the job instead of replacing it.
        let mut prefix = String::from("Plan the trip");
        let mut input = SteerEvent::voice_partial("Plan the trip", "", 3).in_session(3).in_utterance(2);
        let ending = SteerEvent::voice_final("continue with the hotel", 4).in_session(3).in_utterance(2);
        assert!(apply_cumulative_voice_update(&mut input, &mut prefix, &ending));
        assert_eq!(input.text, "Plan the trip. continue with the hotel");
    }

    #[test]
    fn a_repeated_ending_is_recognized() {
        let ending = SteerEvent::voice_final("open Calculator", 2).in_session(3).in_utterance(2);
        let task = TaskRecord::from_utterance(&ending);
        assert!(task.heard_ending(&ending));
        let other = SteerEvent::voice_final("open Calculator", 2).in_session(3).in_utterance(3);
        assert!(!task.heard_ending(&other));
    }

    #[test]
    fn unfinished_speech_is_held_once_and_only_after_the_pause() {
        let done = SteerEvent::voice_final("make a folder called", 4);
        assert!(should_hold(&done, "", false));
        assert!(!should_hold(&done, "make a folder called", false), "held only once");
        assert!(!should_hold(&SteerEvent::voice_final("open Spotify and", 3), "", true), "the app can open already");
        assert!(!should_hold(&SteerEvent::voice_partial("check the", "check the", 2), "", false), "still speaking");
        assert!(should_hold(&SteerEvent::voice_partial("draw a", "draw a", 2), "", false));
        assert!(!should_hold(&SteerEvent::text_final("go to", 2), "", false), "typed text is complete");
        assert!(!should_hold(&SteerEvent::voice_final("turn it on", 3), "", false));
    }

    #[test]
    fn flags_clarification_questions_as_not_completed() {
        assert!(is_clarification_or_incomplete("Your request ('Send') is incomplete — please specify who to send to."));
        assert!(is_clarification_or_incomplete("What would you like me to write?"));
        assert!(!is_clarification_or_incomplete("Typed and sent 'Who is this?' in WhatsApp."));
    }

    #[test]
    fn attaches_canvas_auto_vision_for_excalidraw_even_with_many_toolbar_nodes() {
        use buadive_uia::{UiNode, WindowInfo};
        let mut snap = UiSnapshot::default();
        snap.window = WindowInfo {
            title: "Main: Excalidraw Whiteboard".into(),
            process_name: "Dia.exe".into(),
            ..Default::default()
        };
        for i in 0..30 {
            snap.nodes.push(UiNode {
                id: format!("e{i}"),
                role: "btn".into(),
                name: format!("Tool {i}"),
                automation_id: String::new(),
                value: None,
                state: None,
                rect: buadive_uia::Rect::default(),
                actions: vec![buadive_uia::UiAction::Invoke],
                has_focus: false,
                is_enabled: true,
                runtime_id: Vec::new(),
                ..Default::default()
            });
        }
        assert!(needs_canvas_vision(&snap, "Draw a circle", 1));
        assert!(needs_canvas_vision(&snap, "Color it green", 2));

        snap.window.title = "Main: LinkedIn Feed".into();
        assert!(!needs_canvas_vision(&snap, "Scroll down", 1));
        assert!(needs_canvas_vision(&snap, "Highlight the setup.exe file", 1));
    }

    #[test]
    fn computes_exact_ms_paint_palette_swatch_coordinates() {
        use buadive_uia::{Rect, UiNode};
        let node = |name: &str, cx: i32, cy: i32| UiNode {
            id: "e1".into(),
            role: "rad".into(),
            name: name.into(),
            automation_id: String::new(),
            value: None,
            state: None,
            rect: Rect { left: cx - 20, top: cy - 20, right: cx + 20, bottom: cy + 20 },
            actions: vec![],
            has_focus: false,
            is_enabled: true,
            runtime_id: Vec::new(),
            ..Default::default()
        };
        let mut snap = UiSnapshot::default();
        snap.nodes.push(node("Color 1: Black", 1742, 381));
        snap.nodes.push(node("Color 2: White", 1742, 457));
        snap.nodes.push(node("Edit colors", 2326, 419));

        let hint = paint_palette_hint(&snap).unwrap();
        assert!(hint.contains("DarkRed(1907,376)"), "hint={hint}");
        assert!(hint.contains("Brown(1907,419)"), "hint={hint}");
        assert!(hint.contains("Cream(2052,419)"), "hint={hint}");
        assert!(hint.contains("SkyBlue(2150,419)"), "hint={hint}");
    }

    #[test]
    fn requires_visual_verify_for_drawing_and_canvas_creation_batches_only() {
        let step = |tool: &str| PlannedStep {
            tool: tool.into(),
            args: serde_json::json!({}),
        };

        // Any draw_strokes batch (even with trailing done!) MUST trigger visual verification
        assert!(is_visual_creation_batch(
            &[step("click"), step("draw_strokes"), step("click"), step("done")],
            true,
            "Make a 3D house colored",
        ));
        assert!(is_visual_creation_batch(
            &[step("draw_strokes"), step("done")],
            false,
            "Sketch a star",
        ));

        // Canvas drag or multi-step Blender hotkey creation triggers visual verify
        assert!(is_visual_creation_batch(
            &[step("drag"), step("done")],
            true,
            "Draw a box",
        ));
        assert!(is_visual_creation_batch(
            &[step("hotkey"), step("hotkey"), step("hotkey"), step("done")],
            true,
            "Build a 3D house mesh in Blender",
        ));

        // Non-creation 1-step canvas actions and non-canvas apps stay 0ms overhead!
        assert!(!is_visual_creation_batch(
            &[step("hotkey"), step("done")],
            true,
            "Undo in Paint",
        ));
        assert!(!is_visual_creation_batch(
            &[step("click"), step("type_text"), step("done")],
            false,
            "Search LinkedIn",
        ));
    }

    #[test]
    fn detects_continuous_until_stop_conversation_goals() {
        assert!(is_continuous_until_stop_goal(
            "Text my friend Ali and hold a convo with him until I say stop"
        ));
        assert!(is_continuous_until_stop_goal("Keep replying to him until I stop"));
        assert!(is_continuous_until_stop_goal("Keep playing Krillion until I say stop"));
        assert!(!is_continuous_until_stop_goal("Text Ali hey what's up"));
        assert!(is_placeholder_done("..."));
        assert!(is_placeholder_done("…"));
        assert!(is_placeholder_done(""));
        assert!(!is_placeholder_done("Opened Downloads."));
    }

    #[test]
    fn watermarked_precompaction_preserves_inflight_delta_and_skips_short_runs() {
        let turn = |g: &str, s: &str| SessionTurn {
            goal: g.into(),
            summary: s.into(),
        };

        // Short 1-turn run pays zero background compaction overhead
        assert!(build_precompaction_input(
            None,
            &[turn("Open WhatsApp", "Opened WhatsApp")],
            1,
            &["open_url: WhatsApp".into()],
            1,
            "Open WhatsApp",
        )
        .is_none());

        // Long session builds compact digest across turns + actions
        let history = vec![
            turn("Open WhatsApp", "Opened WhatsApp Web tab"),
            turn("Message Saim", "Sent 'meeting at 8pm' to Saim"),
            turn("Open YouTube", "Playing Lofi Girl"),
            turn("Open Excalidraw", "Drew architecture boxes"),
        ];
        let actions = vec![
            "open_url: WhatsApp".into(),
            "type_text: meeting at 8pm".into(),
            "open_url: YouTube".into(),
            "draw_strokes: 2 boxes".into(),
        ];
        let digest = build_precompaction_input(None, &history, 4, &actions, 4, "Color boxes").unwrap();
        assert!(digest.contains("Message Saim"));
        assert!(digest.contains("meeting at 8pm"));

        // Suppose background compaction captured turns 1..2 (actions 1..2), while turns 3..4 ran concurrently!
        let compacted = CompactedMemory {
            summary: "- Opened WhatsApp Web and told Saim 'meeting at 8pm'".into(),
            covered_turns: 2,
            covered_actions: 2,
            elapsed_ms: 950,
        };
        let rendered = format_session_memory_block(Some(&compacted), &history, 4, &actions, 4, true);
        assert!(rendered.contains("[PRE-COMPACTED SESSION SUMMARY (through turn 2)]"));
        assert!(rendered.contains("meeting at 8pm"));
        assert!(rendered.contains("[RECENT TURNS SINCE COMPACTION]"));
        assert!(rendered.contains("3. User: \"Open YouTube\""));
        assert!(rendered.contains("4. User: \"Open Excalidraw\""));
        // Turns 1..2 MUST NOT be duplicated verbatim after the summary
        assert!(!rendered.contains("1. User: \"Open WhatsApp\""));
        assert!(rendered.contains("draw_strokes: 2 boxes"));
        assert!(!rendered.contains("open_url: WhatsApp"));
    }

    #[test]
    fn computes_dynamic_chess_blender_and_excalidraw_layout_hints() {
        use buadive_uia::{Rect, UiNode, WindowInfo};

        // 1. Chess.com 1088x1088 square board
        let mut chess = UiSnapshot::default();
        chess.window = WindowInfo {
            title: "Main: Play Chess Online - Chess.com".into(),
            process_name: "Dia.exe".into(),
            ..Default::default()
        };
        chess.nodes.push(UiNode {
            id: "e16".into(),
            role: "doc".into(),
            name: "Chess.com".into(),
            automation_id: String::new(),
            value: Some("https://www.chess.com/play/computer".into()),
            state: None,
            rect: Rect { left: 470, top: 90, right: 3052, bottom: 1804 },
            actions: vec![],
            has_focus: false,
            is_enabled: true,
            runtime_id: vec![],
            ..Default::default()
        });
        chess.nodes.push(UiNode {
            id: "e20".into(),
            role: "img".into(),
            name: String::new(),
            automation_id: String::new(),
            value: None,
            state: None,
            rect: Rect { left: 916, top: 222, right: 2004, bottom: 1310 },
            actions: vec![],
            has_focus: false,
            is_enabled: true,
            runtime_id: vec![],
            ..Default::default()
        });
        let ch = chess_board_hint(&chess).unwrap();
        assert!(ch.contains("a=984"), "ch={ch}");
        assert!(ch.contains("e=1528"), "ch={ch}");
        assert!(ch.contains("2=1106"), "ch={ch}");
        assert!(ch.contains("4=834"), "ch={ch}");

        // 2. Blender workspace coords
        let mut bl = UiSnapshot::default();
        bl.window = WindowInfo {
            title: "Blender 5.3.1".into(),
            process_name: "blender.exe".into(),
            rect: Rect { left: 0, top: 0, right: 3000, bottom: 1800 },
            ..Default::default()
        };
        let bh = blender_workspace_hint(&bl).unwrap();
        assert!(bh.contains("3D Viewport=(1260,828)"), "bh={bh}");
        assert!(bh.contains("Scripting Text Editor=(1560,810)"), "bh={bh}");

        // 3. Excalidraw layout coords
        let mut ex = UiSnapshot::default();
        ex.window = WindowInfo {
            title: "Main: Excalidraw Whiteboard".into(),
            process_name: "Dia.exe".into(),
            ..Default::default()
        };
        ex.nodes.push(UiNode {
            id: "e16".into(),
            role: "doc".into(),
            name: "Excalidraw".into(),
            automation_id: String::new(),
            value: Some("https://excalidraw.com/".into()),
            state: None,
            rect: Rect { left: 470, top: 90, right: 3050, bottom: 1800 },
            actions: vec![],
            has_focus: false,
            is_enabled: true,
            runtime_id: vec![],
            ..Default::default()
        });
        let eh = excalidraw_canvas_hint(&ex).unwrap();
        assert!(eh.contains("Left slot="), "eh={eh}");
        assert!(eh.contains("Right slot="), "eh={eh}");
    }

    #[test]
    fn mid_turn_dom_change_never_breaks_chained_or_semantic_waits() {
        let semantic_wait = PlannedStep {
            tool: "wait".into(),
            args: serde_json::json!({"wait_for": "DESCEND ▼|SURFACE ▲", "ms": 7500}),
        };
        let cv_wait = PlannedStep {
            tool: "wait".into(),
            args: serde_json::json!({"until_change": true, "delay_ms": 450, "ms": 3500}),
        };
        // Standalone non-semantic wait at idx 0 converts when DOM already changed mid-turn
        assert!(should_convert_mid_turn_wait(true, 0, &cv_wait));
        assert!(!should_convert_mid_turn_wait(false, 0, &cv_wait));
        // Chained wait at idx > 0 (e.g. click -> click -> wait, or type_text -> wait) NEVER converts!
        assert!(!should_convert_mid_turn_wait(true, 1, &cv_wait));
        assert!(!should_convert_mid_turn_wait(true, 2, &cv_wait));
        // Semantic DOM predicate wait NEVER converts even at idx == 0!
        assert!(!should_convert_mid_turn_wait(true, 0, &semantic_wait));
        assert!(!should_convert_mid_turn_wait(true, 1, &semantic_wait));
    }

    #[test]
    fn chess_live_game_state_detects_turn_and_checkmate() {
        use buadive_uia::{Rect, UiNode};
        let txt = |name: &str| UiNode {
            id: "e1".into(),
            role: "text".into(),
            name: name.into(),
            automation_id: String::new(),
            value: None,
            state: None,
            rect: Rect::default(),
            actions: vec![],
            has_focus: false,
            is_enabled: true,
            runtime_id: vec![],
            ..Default::default()
        };
        let mut snap = UiSnapshot::default();
        assert!(chess_live_game_state(&snap).contains("No readable move list"));
        snap.nodes.push(txt("Starting Position"));
        assert!(chess_live_game_state(&snap).contains("WHITE TO MOVE NOW"));
        snap.nodes.push(txt("1."));
        assert!(chess_live_game_state(&snap).contains("Incomplete row"));
        snap.nodes.clear();

        snap.nodes.extend([txt("1."), txt("e4"), txt("c5"), txt("2."), txt("Bc4")]);
        assert!(chess_live_game_state(&snap).contains("White 'Bc4'"));

        snap.nodes.push(txt("Nc6"));
        let st = chess_live_game_state(&snap);
        assert!(st.contains("WHITE TO MOVE NOW"), "st={st}");
        assert!(st.contains("Nc6"), "st={st}");

        snap.nodes.push(txt("Rematch"));
        assert!(chess_live_game_state(&snap).contains("GAME OVER"));
    }

    #[test]
    fn rejects_premature_chess_done_until_game_over_visible() {
        use buadive_uia::{Rect, UiNode, WindowInfo};
        let mut snap = UiSnapshot::default();
        snap.window = WindowInfo {
            title: "Main: Play Chess Online - Chess.com".into(),
            process_name: "Dia.exe".into(),
            ..Default::default()
        };
        assert!(should_reject_premature_chess_done(
            &snap,
            "Checkmate the bot as fast as you can"
        ));
        assert!(!should_reject_premature_chess_done(&snap, "Open Chess.com"));
        assert!(!should_reject_premature_chess_done(&snap, "Estimate window size"));

        snap.nodes.push(UiNode {
            id: "e50".into(),
            role: "btn".into(),
            name: "Rematch".into(),
            automation_id: String::new(),
            value: None,
            state: None,
            rect: Rect::default(),
            actions: vec![],
            has_focus: false,
            is_enabled: true,
            runtime_id: vec![],
            ..Default::default()
        });
        assert!(!should_reject_premature_chess_done(
            &snap,
            "Checkmate the bot as fast as you can"
        ));
    }
}

fn is_mutating_desktop_tool(tool: &str) -> bool {
    !matches!(
        tool,
        "done"
            | "inspect"
            | "wait"
            | "list_windows"
            | "list_files"
            | "list_apps"
            | "read_file"
            | "memory_read"
            | "memory_search"
            | "clipboard_read"
            | "research"
    )
}

/// The summary admits that something could not be done.
fn reports_blocker(summary: &str) -> bool {
    let low = summary.to_ascii_lowercase().replace('’', "'");
    [
        "could not",
        "couldn't",
        "cannot",
        "can't",
        "unable",
        "blocked",
        "not found",
        "not visible",
        "clarify",
        "permission",
        "sign in",
        "log in",
        "missing",
    ]
    .iter()
    .any(|p| low.contains(p))
}

/// Detects when a low-reasoning model claims `done` with 0 executed desktop actions
/// despite an explicit imperative desktop-action goal (e.g. "scroll down, click Issues",
/// "draw a house", "type hello and paste screenshot", "calculate 7*8 by clicking buttons").
fn should_reject_unexecuted_done(goal: &str, summary: &str) -> bool {
    if is_clarification_or_incomplete(summary) {
        return false;
    }
    if reports_blocker(summary) {
        return false;
    }
    let low = goal.to_ascii_lowercase();
    let opt_out = [
        "no desktop action",
        "no actions needed",
        "without clicking",
        "do not click",
        "don't click",
        "reply only",
        "just reply",
        "just answer",
        "just tell me",
        "what is on",
        "what's on",
        "what is open",
    ];
    if opt_out.iter().any(|p| low.contains(p)) {
        return false;
    }
    const ACTION_VERBS: &[&str] = &[
        "scroll",
        "click",
        "press",
        "type",
        "write",
        "paste",
        "copy",
        "draw",
        "sketch",
        "fill",
        "toggle",
        "select",
        "drag",
        "snippet",
        "screenshot",
        "annotate",
        "highlight",
        "clear",
        "delete",
        "submit",
        "calculate",
        "multiply",
        "divide",
        "subtract",
    ];
    let tokens: Vec<&str> = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for (i, &tok) in tokens.iter().enumerate() {
        if ACTION_VERBS.contains(&tok) {
            return true;
        }
        if tok == "paint" {
            let prev = i.checked_sub(1).and_then(|j| tokens.get(j).copied()).unwrap_or("");
            if !matches!(prev, "open" | "launch" | "start" | "close" | "focus" | "ms" | "microsoft" | "in") {
                return true;
            }
        }
    }
    false
}

/// Detects when the model claims a requested document, link, file, or control is absent
/// from the screen so we can auto-verify once with a fast 360p SoM screenshot + 160-node DOM.
fn should_visually_verify_missing_claim(summary: &str) -> bool {
    let low = summary.to_ascii_lowercase();
    [
        "not on the screen",
        "not on screen",
        "not visible",
        "not found",
        "cannot find",
        "can't find",
        "couldn't find",
        "could not find",
        "cannot see",
        "can't see",
        "don't see",
        "do not see",
        "not present",
        "not shown",
        "not listed",
        "no documents",
        "no files",
        "no download",
        "isn't on screen",
        "aren't on screen",
        "are not on screen",
        "isn't visible",
        "aren't visible",
    ]
    .iter()
    .any(|p| low.contains(p))
}

/// A dropped connection is worth another try. A wrong key or model is not.
fn worth_retrying(diag: &FailureDiagnosis, attempts: u8) -> bool {
    use FailureDiagnosis::{Offline, TransportError, WeakInternet};
    matches!(diag, Offline | WeakInternet | TransportError) && attempts < 3
}

#[test]
fn rejects_zero_action_hallucinated_done_for_action_goals() {
    assert!(should_reject_unexecuted_done(
        "Open https://github.com/AliSharjeell/BUADive, scroll down 600px, click the Issues tab, then click Code",
        "Scrolled down and back up, opened Issues, then returned to Code."
    ));
    assert!(should_reject_unexecuted_done(
        "Calculate 7 times 8 by clicking buttons in Calculator",
        "The result is 56."
    ));
    assert!(!should_reject_unexecuted_done(
        "Reply with a short greeting only, no desktop actions needed",
        "Hello!"
    ));
    assert!(!should_reject_unexecuted_done(
        "What's on screen right now?",
        "GitHub is open."
    ));
    assert!(!should_reject_unexecuted_done(
        "Open Paint",
        "Opened Paint."
    ));
    assert!(!should_reject_unexecuted_done(
        "Click the missing button",
        "Could not find that button; please clarify."
    ));
}

#[test]
fn a_dropped_connection_is_tried_again_a_few_times() {
    use FailureDiagnosis::*;
    for reason in [Offline, WeakInternet, TransportError] {
        assert!((0..3).all(|n| worth_retrying(&reason, n)) && !worth_retrying(&reason, 3));
    }
    for reason in [InvalidModel, AuthRequired, QuotaExceeded, ProviderTimeout] {
        assert!(!worth_retrying(&reason, 0));
    }
}

#[test]
fn standby_session_prewarm_waits_for_rollover_window() {
    for turn in 0..6 {
        assert!(
            !should_prewarm_standby_session(turn, 7),
            "turn {turn} should reuse active session without creating a standby session"
        );
    }
    for turn in 6..=10 {
        assert!(should_prewarm_standby_session(turn, 7));
    }
}
