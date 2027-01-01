use crate::discovery::{account_env, command_for_provider, resolve_executable, spawn_cli_command};
use crate::types::{ChatImage, ContextFill, TokensUsed, TurnDelta, TurnRequest, TurnResponse};
use anyhow::{anyhow, Context, Result};
use buadive_core::{ProviderKind, ReasoningEffort};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{mpsc, oneshot, Mutex};

/// Shell-safe single-line base system prompt (no quotes/pipes/newlines so Windows `cmd.exe`
/// `.cmd` shims pass it verbatim while replacing Claude Code's heavy coding prompt).
pub(crate) fn compact_base_prompt() -> String {
    format!("You are BUA Dive, a fast {} desktop automation planner. Reply only with one raw JSON object. Never call built-in CLI tools.", buadive_core::paths::OS)
}

/// Matches the harness, which starts a new session after this many turns.
const MAX_CLAUDE_HISTORY_TURNS: usize = 10;

/// A request and its reply. The reply is `None` when the turn was cancelled or failed.
type PastTurn = (String, Option<String>);

/// How full the conversation is after a `result` event: everything its call read, plus
/// its reply.
fn context_fill(evt: &Value) -> Option<ContextFill> {
    let usage = evt.get("usage")?;
    let read = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let used = read("input_tokens")
        + read("cache_creation_input_tokens")
        + read("cache_read_input_tokens")
        + read("output_tokens");
    let window = evt
        .get("modelUsage")
        .and_then(Value::as_object)
        .and_then(|models| models.values().filter_map(|m| m.get("contextWindow").and_then(Value::as_u64)).max());
    (used > 0).then_some(ContextFill { used, window })
}

#[derive(Debug)]
struct ClaudeTurnDone {
    is_error: bool,
    result_text: String,
    fallback_text: String,
    tokens: Option<TokensUsed>,
    context: Option<ContextFill>,
}

struct ActiveClaudeTurn {
    delta_tx: mpsc::UnboundedSender<TurnDelta>,
    fallback_text: String,
    done_tx: Option<oneshot::Sender<ClaudeTurnDone>>,
}

struct LiveClaudeProcess {
    model: String,
    effort: ReasoningEffort,
    stdin: Arc<Mutex<ChildStdin>>,
    active_turn: Arc<Mutex<Option<ActiveClaudeTurn>>>,
    child: Arc<Mutex<Option<Child>>>,
    turns_sent: usize,
    last_system_prompt: String,
    seen: crate::seen::Seen,
}

impl LiveClaudeProcess {
    async fn spawn(
        client: &WarmClaudeClient,
        model: &str,
        effort: ReasoningEffort,
        system_prompt: &str,
    ) -> Result<Self> {
        let cwd = std::env::temp_dir().join("buadive-claude-cwd");
        let _ = std::fs::create_dir_all(&cwd);

        let exe = &client.exe;
        // Too long for a command line. Its name follows from its content, so two processes that
        // start together never disturb each other's file.
        let file = (!system_prompt.is_empty()).then(|| {
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            system_prompt.hash(&mut hash);
            cwd.join(format!("instructions-{:016x}.txt", hash.finish()))
        });
        if let Some(file) = &file
            && std::fs::read_to_string(file).ok().as_deref() != Some(system_prompt)
        {
            std::fs::write(file, system_prompt).context("could not write the instructions for Claude")?;
        }
        let args = build_claude_stream_args(model, effort, file.as_deref());
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = spawn_cli_command(exe, &arg_refs);
        if client.isolated {
            cmd.arg("--safe-mode");
        }
        if let Some(settings) = claude_settings_file(effort) {
            cmd.arg("--settings").arg(settings);
        }
        cmd.current_dir(&cwd)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if client.use_env {
            cmd.env_clear()
                .envs(account_env(&ProviderKind::Claude, client.account)?);
        }
        if effort == ReasoningEffort::None {
            cmd.env("MAX_THINKING_TOKENS", "0");
        }
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn {} stream-json", exe.display()))?;
        let stdin = Arc::new(Mutex::new(child.stdin.take().unwrap()));
        let stdout = child.stdout.take().unwrap();
        let active_turn: Arc<Mutex<Option<ActiveClaudeTurn>>> = Arc::new(Mutex::new(None));
        let active_bg = Arc::clone(&active_turn);
        let usage_model = model.to_string();

        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            // The CLI reports the session's running cost, so each turn is the difference.
            let mut spent = 0.0_f64;
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if !trimmed.starts_with('{') {
                    continue;
                }
                let Ok(evt) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if evt["type"] == "result" {
                    if let Some(mut usage) = evt.get("usage").filter(|u| u.is_object()).cloned() {
                        if let Some(total) = evt.get("total_cost_usd").and_then(Value::as_f64) {
                            usage["cost"] = json!((total - spent).max(0.0));
                            spent = total;
                        }
                        crate::usage::record(&usage_model, usage);
                    }
                }
                match parse_claude_stream_line(&evt) {
                    ClaudeStreamEvent::ThinkingDelta(th) => {
                        let guard = active_bg.lock().await;
                        if let Some(active) = guard.as_ref() {
                            let _ = active.delta_tx.send(TurnDelta::Thought(th));
                        }
                    }
                    ClaudeStreamEvent::TextDelta(tx) => {
                        let guard = active_bg.lock().await;
                        if let Some(active) = guard.as_ref() {
                            let _ = active.delta_tx.send(TurnDelta::Text(tx));
                        }
                    }
                    ClaudeStreamEvent::AssistantFallback(txt) => {
                        let mut guard = active_bg.lock().await;
                        if let Some(active) = guard.as_mut() {
                            if !txt.is_empty() {
                                active.fallback_text = txt;
                            }
                        }
                    }
                    ClaudeStreamEvent::Result { is_error, text, tokens } => {
                        let context = context_fill(&evt);
                        let finished = active_bg.lock().await.take();
                        if let Some(mut active) = finished {
                            if let Some(done_tx) = active.done_tx.take() {
                                let _ = done_tx.send(ClaudeTurnDone {
                                    is_error,
                                    result_text: text,
                                    fallback_text: active.fallback_text,
                                    tokens,
                                    context,
                                });
                            }
                        }
                    }
                    ClaudeStreamEvent::Other => {}
                }
            }

            if let Some(mut active) = active_bg.lock().await.take() {
                if let Some(done_tx) = active.done_tx.take() {
                    let _ = done_tx.send(ClaudeTurnDone {
                        is_error: true,
                        result_text: "Claude stream-json process exited before result".into(),
                        fallback_text: active.fallback_text,
                        tokens: None,
                        context: None,
                    });
                }
            }
        });

        Ok(Self {
            model: model.to_string(),
            effort,
            stdin,
            active_turn,
            child: Arc::new(Mutex::new(Some(child))),
            turns_sent: 0,
            last_system_prompt: system_prompt.to_string(),
            seen: Default::default(),
        })
    }

    async fn is_alive(&self) -> bool {
        let mut guard = self.child.lock().await;
        if let Some(child) = guard.as_mut() {
            matches!(child.try_wait(), Ok(None))
        } else {
            false
        }
    }

    /// Stops the answer in progress and keeps the conversation, which then costs nothing to go on with.
    /// `None` when the process did not stop in time.
    async fn interrupted(self) -> Option<Self> {
        if self.active_turn.lock().await.is_some() {
            let stop = json!({"type": "control_request", "request_id": uuid::Uuid::new_v4().to_string(),
                "request": {"subtype": "interrupt"}});
            let stopped = async {
                {
                    let mut stdin = self.stdin.lock().await;
                    stdin.write_all(format!("{stop}\n").as_bytes()).await.ok()?;
                    stdin.flush().await.ok()?;
                }
                // It ends the turn with a result of its own, usually within 50 ms.
                while self.active_turn.lock().await.is_some() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Some(())
            };
            if !matches!(tokio::time::timeout(Duration::from_millis(700), stopped).await, Ok(Some(()))) {
                self.shutdown().await;
                return None;
            }
        }
        self.is_alive().await.then_some(self)
    }

    async fn shutdown(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
    }
}

type Stopping = Arc<std::sync::Mutex<Option<tokio::task::JoinHandle<Option<LiveClaudeProcess>>>>>;

/// Holds the process while it answers. When the turn is dropped halfway, because the user said something
/// else, only the answer is stopped.
struct Answering {
    proc: Option<LiveClaudeProcess>,
    /// A request that was handed over only in part would spoil the next one, so that process ends.
    sent: bool,
    stopping: Stopping,
}

impl Drop for Answering {
    fn drop(&mut self) {
        if let (Some(proc), true, Ok(runtime)) = (self.proc.take(), self.sent, tokio::runtime::Handle::try_current()) {
            let task = runtime.spawn(proc.interrupted());
            *self.stopping.lock().unwrap_or_else(|e| e.into_inner()) = Some(task);
        }
    }
}

/// Persistent warm bidirectional NDJSON client for Claude Code CLI
/// (`claude -p --input-format stream-json --output-format stream-json`).
/// Keeps process + auth + multi-turn KV-cached conversation alive across steps,
/// supports native base64 image blocks (vision!), streams thoughts/text live,
/// and pre-warms a standby process while idle for 0ms Turn-1 boot!
pub struct WarmClaudeClient {
    exe: PathBuf,
    account: Option<uuid::Uuid>,
    use_env: bool,
    pub(crate) isolated: bool,
    active: Arc<Mutex<Option<LiveClaudeProcess>>>,
    standby: Arc<Mutex<Option<LiveClaudeProcess>>>,
    /// A process whose answer is being stopped.
    stopping: Stopping,
    /// The conversation lives in the process. Should it end, its replacement gets these turns.
    history: Mutex<Vec<PastTurn>>,
    /// The model that answered last, unless it has failed since.
    answered: Mutex<Option<(String, ReasoningEffort)>>,
}

impl WarmClaudeClient {
    pub fn new(account: Option<uuid::Uuid>) -> Result<Self> {
        let cmd_name = command_for_provider(&ProviderKind::Claude);
        let exe = resolve_executable(cmd_name)
            .ok_or_else(|| anyhow!("CLI '{}' not found in PATH", cmd_name))?;
        Ok(Self {
            exe,
            account,
            use_env: true,
            isolated: false,
            active: Arc::new(Mutex::new(None)),
            standby: Arc::new(Mutex::new(None)),
            stopping: Stopping::default(),
            history: Mutex::new(Vec::new()),
            answered: Mutex::new(None),
        })
    }

    pub(crate) fn with_isolation(mut self, isolated: bool) -> Self {
        self.isolated = isolated;
        self
    }

    #[cfg(test)]
    fn for_test_exe(exe: PathBuf) -> Self {
        Self {
            exe,
            account: None,
            use_env: false,
            isolated: false,
            active: Arc::new(Mutex::new(None)),
            standby: Arc::new(Mutex::new(None)),
            stopping: Stopping::default(),
            history: Mutex::new(Vec::new()),
            answered: Mutex::new(None),
        }
    }

    /// Whether this model already answered here. Asking again would cost seconds and end the conversation.
    pub async fn has_answered(&self, model: &str, effort: ReasoningEffort) -> bool {
        self.answered.lock().await.as_ref().is_some_and(|(m, e)| m == model.trim() && *e == effort)
    }

    /// Pre-spawns a warm standby `claude -p --input-format stream-json` process while idle so
    /// the next command starts with 0ms process startup latency!
    pub async fn prewarm_session(&self, model: &str, effort: ReasoningEffort, system_prompt: &str) -> Result<()> {
        let clean_model = model.trim();
        {
            let guard = self.standby.lock().await;
            if let Some(ref proc) = *guard {
                if proc.model == clean_model && proc.effort == effort
                    && proc.last_system_prompt == system_prompt && proc.is_alive().await
                {
                    return Ok(());
                }
            }
        }
        let fresh = LiveClaudeProcess::spawn(self, clean_model, effort, system_prompt).await?;
        let old = self.standby.lock().await.replace(fresh);
        if let Some(old_proc) = old {
            old_proc.shutdown().await;
        }
        Ok(())
    }

    /// Starts a spare process, unless the conversation that is open can simply go on.
    pub async fn keep_spare(&self, model: &str, effort: ReasoningEffort, system_prompt: &str) -> Result<()> {
        // An answer that is being stopped leaves its conversation behind, ready to go on.
        if self.stopping.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return Ok(());
        }
        let Ok(active) = self.active.try_lock() else { return Ok(()) };
        if let Some(proc) = active.as_ref()
            && proc.model == model.trim() && proc.effort == effort && proc.last_system_prompt == system_prompt
            && proc.is_alive().await
        {
            return Ok(());
        }
        drop(active);
        self.prewarm_session(model, effort, system_prompt).await
    }

    pub async fn send_turn(
        &self,
        req: &TurnRequest,
        delta_tx: Option<mpsc::UnboundedSender<TurnDelta>>,
    ) -> Result<TurnResponse> {
        let started = Instant::now();
        let clean_model = req.model.trim();

        // Record the request before anything can cancel it.
        let earlier = {
            let mut history = self.history.lock().await;
            if req.new_session {
                history.clear();
            }
            let earlier = history.clone();
            let request = if req.images.is_empty() {
                req.prompt.clone()
            } else {
                format!("[{} screenshot(s) attached]\n{}", req.images.len(), req.prompt)
            };
            history.push((request, None));
            if history.len() > MAX_CLAUDE_HISTORY_TURNS {
                history.remove(0);
            }
            earlier
        };

        let mut proc = self.take_or_spawn_active(clean_model, req.effort, req.new_session, &req.system_prompt).await?;

        // The process was started with its instructions, apart from the user's words, so that every
        // later process reuses them from the cache. They are sent again only when they changed.
        let include_sys = !req.system_prompt.is_empty() && proc.last_system_prompt != req.system_prompt;
        let mut prompt_text = String::new();
        if include_sys {
            prompt_text.push_str(&req.system_prompt);
            prompt_text.push_str("\n\n");
        }
        if proc.turns_sent == 0 {
            prompt_text.push_str(&earlier_turns_block(&earlier));
        }
        let (prompt, images) = proc.seen.shorten(&req.prompt, &req.images);
        prompt_text.push_str(&prompt);
        tracing::debug!("To Claude: {} of {} characters, {} of {} pictures", prompt.len(), req.prompt.len(), images.len(), req.images.len());
        let payload = build_claude_user_message(&prompt_text, &images);

        let (local_tx, mut local_rx) = mpsc::unbounded_channel::<TurnDelta>();
        let (done_tx, done_rx) = oneshot::channel::<ClaudeTurnDone>();
        {
            let mut guard = proc.active_turn.lock().await;
            *guard = Some(ActiveClaudeTurn {
                delta_tx: local_tx,
                fallback_text: String::new(),
                done_tx: Some(done_tx),
            });
        }

        let delta_fwd = delta_tx.clone();
        let collector = tokio::spawn(async move {
            let mut text = String::new();
            let mut thoughts = String::new();
            while let Some(d) = local_rx.recv().await {
                match &d {
                    TurnDelta::Thought(t) => thoughts.push_str(t),
                    TurnDelta::Text(t) => text.push_str(t),
                }
                if let Some(ref ext) = delta_fwd {
                    let _ = ext.send(d);
                }
            }
            (text, thoughts)
        });

        // The conversation will hold this request, whether or not it is answered.
        proc.turns_sent += 1;
        if include_sys {
            proc.last_system_prompt = req.system_prompt.clone();
        }
        let input = proc.stdin.clone();
        let mut answering = Answering { proc: Some(proc), sent: false, stopping: self.stopping.clone() };

        // Write NDJSON message line to warm Claude stdin
        let write_res = {
            let mut stdin = input.lock().await;
            let sent = &mut answering.sent;
            let line = format!("{}\n", payload);
            tokio::time::timeout(Duration::from_secs(10), async {
                stdin.write_all(line.as_bytes()).await?;
                // All of it is on its way now, even if the user interrupts during the flush.
                *sent = true;
                stdin.flush().await?;
                Ok::<_, std::io::Error>(())
            })
            .await
        };

        if let Err(err) = write_res.map_err(|_| anyhow!("Claude stdin write timed out")).and_then(|r| r.map_err(anyhow::Error::from)) {
            let proc = answering.proc.take().expect("only taken here");
            proc.active_turn.lock().await.take();
            let _ = collector.await;
            proc.shutdown().await;
            return Err(err);
        }

        let wait_res = tokio::time::timeout(Duration::from_secs(45), done_rx).await;
        let proc = answering.proc.take().expect("only taken here");
        let done = match wait_res {
            Ok(Ok(d)) => d,
            Ok(Err(_)) => {
                proc.active_turn.lock().await.take();
                let _ = collector.await;
                proc.shutdown().await;
                return Err(anyhow!("Claude stream-json turn channel closed"));
            }
            Err(_) => {
                proc.active_turn.lock().await.take();
                let _ = collector.await;
                proc.shutdown().await;
                *self.answered.lock().await = None;
                return Err(anyhow!("Claude took more than 45 seconds to respond"));
            }
        };

        let (mut text, thoughts) = collector.await.unwrap_or_default();
        if text.trim().is_empty() {
            if !done.result_text.trim().is_empty() {
                text = done.result_text.clone();
            } else if !done.fallback_text.trim().is_empty() {
                text = done.fallback_text.clone();
            }
        }

        if done.is_error {
            *self.answered.lock().await = None;
            proc.shutdown().await;
            let msg = if !done.result_text.trim().is_empty() {
                done.result_text
            } else {
                "Claude returned an error result".into()
            };
            return Err(anyhow!("Claude error: {msg}"));
        }

        if let Some(turn) = self.history.lock().await.last_mut() {
            turn.1 = Some(text.clone());
        }
        *self.answered.lock().await = Some((clean_model.to_string(), req.effort));
        if proc.is_alive().await {
            *self.active.lock().await = Some(proc);
        } else {
            proc.shutdown().await;
        }

        Ok(TurnResponse {
            raw_text: text,
            thoughts,
            elapsed_ms: started.elapsed().as_millis() as u64,
            tokens: done.tokens,
            context: done.context,
        })
    }

    async fn take_or_spawn_active(
        &self,
        model: &str,
        effort: ReasoningEffort,
        new_session: bool,
        system_prompt: &str,
    ) -> Result<LiveClaudeProcess> {
        let stopping = self.stopping.lock().unwrap_or_else(|e| e.into_inner()).take();
        let existing = match stopping {
            Some(task) if !new_session => task.await.ok().flatten(),
            _ => self.active.lock().await.take(),
        };
        if let Some(proc) = existing {
            if !new_session
                && proc.model == model
                && proc.effort == effort
                && proc.is_alive().await
            {
                return Ok(proc);
            }
            proc.shutdown().await;
        }

        let standby = self.standby.lock().await.take();
        if let Some(proc) = standby {
            if proc.model == model && proc.effort == effort && proc.is_alive().await {
                tracing::debug!("Using pre-warmed standby Claude stream-json process (0ms spawn!)");
                return Ok(proc);
            }
            proc.shutdown().await;
        }

        LiveClaudeProcess::spawn(self, model, effort, system_prompt).await
    }

    /// Whether there is history for the next turn to continue.
    pub async fn has_conversation(&self) -> bool {
        !self.history.lock().await.is_empty()
    }

    /// Makes the next turn start over in a process of its own.
    pub async fn forget_conversation(&self) {
        self.history.lock().await.clear();
        if let Some(proc) = self.active.lock().await.take() {
            proc.shutdown().await;
        }
    }

    pub async fn cancel_active_turn(&self) {
        if let Some(proc) = self.active.lock().await.take() {
            tokio::spawn(async move {
                proc.shutdown().await;
            });
        }
    }

    pub async fn shutdown(&self) {
        if let Some(proc) = self.active.lock().await.take() {
            proc.shutdown().await;
        }
        if let Some(proc) = self.standby.lock().await.take() {
            proc.shutdown().await;
        }
    }
}

/// Tells a new process what happened before it started.
fn earlier_turns_block(turns: &[PastTurn]) -> String {
    if turns.is_empty() {
        return String::new();
    }
    let mut block = String::from("[EARLIER IN THIS SESSION: context only, do not repeat these actions]\n");
    for (request, reply) in turns {
        let reply = reply.as_deref().unwrap_or("(no reply recorded)");
        // Their screens are long gone, and would be most of the text.
        let request = crate::seen::without_screen(request);
        block.push_str(&format!("REQUEST: {request}\nYOUR REPLY: {reply}\n"));
    }
    block.push_str("[CURRENT REQUEST]\n");
    block
}

pub(crate) fn build_claude_stream_args(model: &str, effort: ReasoningEffort, instructions: Option<&Path>) -> Vec<String> {
    let (flag, value) = match instructions {
        Some(file) => ("--system-prompt-file", file.display().to_string()),
        None => ("--system-prompt", compact_base_prompt()),
    };
    let mut args = vec![
        "-p".to_string(),
        "--input-format".into(),
        "stream-json".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--include-partial-messages".into(),
        "--tools".into(),
        "".into(),
        "--strict-mcp-config".into(),
        "--disable-slash-commands".into(),
        "--no-session-persistence".into(),
        // The user's own hooks and settings would run on every step. Signing in does not need them.
        "--setting-sources".into(),
        "".into(),
        flag.into(),
        value,
        "--effort".into(),
        claude_effort_arg(effort).into(),
    ];
    if !model.is_empty() && model != "default" {
        args.push("--model".into());
        args.push(model.to_string());
    }
    args
}

pub(crate) fn claude_effort_arg(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::None => "low",
        other => other.as_str(),
    }
}

/// A settings file that puts BUA Dive's effort above the user's own Claude settings.
/// `CLAUDE_CODE_EFFORT_LEVEL` in `~/.claude/settings.json` otherwise overrides `--effort`,
/// so a "max" there made every step think for seconds. Claude's side calls are off too.
pub(crate) fn claude_settings_file(effort: ReasoningEffort) -> Option<std::path::PathBuf> {
    let level = claude_effort_arg(effort);
    let dir = std::env::temp_dir().join("buadive-claude-cwd");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("settings-{level}.json"));
    let body = json!({"env": {
        "CLAUDE_CODE_EFFORT_LEVEL": level,
        "DISABLE_NON_ESSENTIAL_MODEL_CALLS": "1",
        "CLAUDE_CODE_DISABLE_TERMINAL_TITLE": "1",
    }})
    .to_string();
    // Rewriting an unchanged file could hand a starting process a half-written one.
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
        std::fs::write(&path, &body).ok()?;
    }
    Some(path)
}

pub(crate) fn build_claude_user_message(prompt_text: &str, images: &[ChatImage]) -> Value {
    let mut content = Vec::with_capacity(images.len() + 1);
    for img in images {
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": img.mime_type,
                "data": img.base64_data
            }
        }));
    }
    content.push(json!({
        "type": "text",
        "text": prompt_text
    }));
    json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": content
        }
    })
}

enum ClaudeStreamEvent {
    ThinkingDelta(String),
    TextDelta(String),
    AssistantFallback(String),
    Result { is_error: bool, text: String, tokens: Option<TokensUsed> },
    Other,
}

fn parse_claude_stream_line(evt: &Value) -> ClaudeStreamEvent {
    let etype = evt.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match etype {
        "stream_event" => {
            if let Some(delta) = evt.pointer("/event/delta") {
                let dtype = delta.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if dtype == "thinking_delta" {
                    if let Some(th) = delta.get("thinking").and_then(|v| v.as_str()) {
                        if !th.is_empty() {
                            return ClaudeStreamEvent::ThinkingDelta(th.to_string());
                        }
                    }
                } else if dtype == "text_delta" {
                    if let Some(tx) = delta.get("text").and_then(|v| v.as_str()) {
                        if !tx.is_empty() {
                            return ClaudeStreamEvent::TextDelta(tx.to_string());
                        }
                    }
                }
            }
            ClaudeStreamEvent::Other
        }
        "assistant" => {
            let mut out = String::new();
            if let Some(arr) = evt.pointer("/message/content").and_then(|v| v.as_array()) {
                for block in arr {
                    if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                        if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                            out.push_str(t);
                        }
                    }
                }
            }
            ClaudeStreamEvent::AssistantFallback(out)
        }
        "result" => {
            let is_error = evt
                .get("is_error")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || evt.get("subtype").and_then(|v| v.as_str()) == Some("error_during_execution");
            let text = evt
                .get("result")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let tokens = evt.get("usage").map(|usage| {
                let count = |name: &str| usage.get(name).and_then(Value::as_u64).unwrap_or(0);
                TokensUsed {
                    new: count("input_tokens") + count("cache_creation_input_tokens"),
                    cached: count("cache_read_input_tokens"),
                    out: count("output_tokens"),
                }
            });
            ClaudeStreamEvent::Result { is_error, text, tokens }
        }
        _ => ClaudeStreamEvent::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_conversations_size_counts_cached_tokens() {
        let evt = json!({"type": "result",
            "usage": {"input_tokens": 5, "cache_creation_input_tokens": 20, "cache_read_input_tokens": 900, "output_tokens": 15},
            "modelUsage": {"claude-sonnet": {"contextWindow": 200000}, "claude-haiku": {"contextWindow": 100000}}});
        assert_eq!(context_fill(&evt), Some(ContextFill { used: 940, window: Some(200000) }));
        assert_eq!(context_fill(&json!({"type": "result", "usage": {}})), None);
    }

    /// Wraps a Python script in something that can be started like the Claude CLI.
    fn python_shim(script: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let shim = script.with_extension("cmd");
            std::fs::write(&shim, format!("@echo off\r\npython \"{}\" %*\r\n", script.display())).unwrap();
            shim
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let shim = script.with_extension("sh");
            std::fs::write(&shim, format!("#!/bin/sh\nexec python3 \"{}\" \"$@\"\n", script.display())).unwrap();
            std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
            shim
        }
    }

    #[test]
    fn builds_stream_json_args_and_multimodal_user_messages() {
        let args = build_claude_stream_args("claude-sonnet-5-6", ReasoningEffort::XHigh, None);
        assert!(args.contains(&"--input-format".to_string()));
        assert!(args.contains(&"--strict-mcp-config".to_string()));
        assert!(args.contains(&"--disable-slash-commands".to_string()));
        let sources = args.iter().position(|a| a == "--setting-sources").unwrap();
        assert_eq!(args[sources + 1], "", "the user's hooks must not run on every step");
        assert!(args.contains(&"xhigh".to_string()));
        assert!(args.contains(&"claude-sonnet-5-6".to_string()));
        let off_args = build_claude_stream_args("claude-sonnet-5-6", ReasoningEffort::None, None);
        assert!(off_args.windows(2).any(|w| w == ["--effort", "low"]));

        let settings = claude_settings_file(ReasoningEffort::None).unwrap();
        let body: Value = serde_json::from_str(&std::fs::read_to_string(settings).unwrap()).unwrap();
        assert_eq!(body["env"]["CLAUDE_CODE_EFFORT_LEVEL"], "low");

        let msg = build_claude_user_message(
            "Click Send",
            &[ChatImage {
                mime_type: "image/jpeg".into(),
                base64_data: "abc123".into(),
            }],
        );
        assert_eq!(msg["type"], "user");
        assert_eq!(msg["message"]["role"], "user");
        assert_eq!(msg["message"]["content"][0]["type"], "image");
        assert_eq!(msg["message"]["content"][0]["source"]["media_type"], "image/jpeg");
        assert_eq!(msg["message"]["content"][0]["source"]["data"], "abc123");
        assert_eq!(msg["message"]["content"][1]["type"], "text");
        assert_eq!(msg["message"]["content"][1]["text"], "Click Send");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn linux_isolation_applies_to_standby_and_replacement_processes() {
        let dir = std::env::temp_dir().join(format!("buadive-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_claude.py");
        std::fs::write(&script, r#"import json, sys
for line in sys.stdin:
    print(json.dumps({"type":"result", "result":json.dumps(sys.argv[1:])}), flush=True)
"#).unwrap();
        let exe = python_shim(&script);
        for isolated in [false, true] {
            let client = WarmClaudeClient::for_test_exe(exe.clone()).with_isolation(isolated);
            client.prewarm_session("sonnet", ReasoningEffort::Low, "").await.unwrap();
            for model in ["sonnet", "opus"] {
                let request = TurnRequest {
                    system_prompt: String::new(),
                    prompt: "Check arguments".into(),
                    images: vec![],
                    model: model.into(),
                    effort: ReasoningEffort::Low,
                    codex_fast: false,
                    new_session: true,
                };
                let reply = client.send_turn(&request, None).await.unwrap();
                let args: Vec<String> = serde_json::from_str(&reply.raw_text).unwrap();
                let mut expected = build_claude_stream_args(model, request.effort, None);
                if isolated {
                    expected.push("--safe-mode".into());
                }
                let settings = claude_settings_file(request.effort).unwrap();
                expected.extend(["--settings".into(), settings.to_string_lossy().into_owned()]);
                assert_eq!(args, expected);
            }
            client.shutdown().await;
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn persistent_warm_claude_reuses_process_streams_deltas_and_caches_system_prompt() {
        // Spawn a mock Python script speaking Claude Code's exact stream-json NDJSON protocol
        let dir = std::env::temp_dir().join(format!("buadive-mock-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let py_script = dir.join("mock_claude.py");
        std::fs::write(
            &py_script,
            r#"import sys, json, os
given = open(sys.argv[sys.argv.index("--system-prompt-file") + 1], encoding="utf-8").read()
turn = 0
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    turn += 1
    blocks = msg["message"]["content"]
    has_img = any(b.get("type") == "image" for b in blocks)
    txt = next((b.get("text", "") for b in blocks if b.get("type") == "text"), "")
    has_sys = given == "SYS_CONTRACT" and "SYS_CONTRACT" not in txt
    print(json.dumps({"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":f"t{turn}"}}}), flush=True)
    out = json.dumps({"done": f"pid={os.getpid()} turn={turn} img={has_img} sys={has_sys}"})
    print(json.dumps({"type":"stream_event","event":{"delta":{"type":"text_delta","text":out}}}), flush=True)
    print(json.dumps({"type":"result","is_error":False,"result":out}), flush=True)
"#,
        )
        .unwrap();
        let client = WarmClaudeClient::for_test_exe(python_shim(&py_script));
        let (tx, mut rx) = mpsc::unbounded_channel();

        // Turn 1: the instructions come with the process, apart from the words. Sends an image.
        let r1 = client
            .send_turn(
                &TurnRequest {
                    system_prompt: "SYS_CONTRACT".into(),
                    prompt: "Step 1".into(),
                    images: vec![ChatImage {
                        mime_type: "image/jpeg".into(),
                        base64_data: "AAAA".into(),
                    }],
                    model: "claude-sonnet-5-6".into(),
                    effort: ReasoningEffort::Low,
                    codex_fast: false,
                    new_session: true,
                },
                Some(tx.clone()),
            )
            .await
            .unwrap();
        assert!(r1.raw_text.contains("turn=1"), "r1={}", r1.raw_text);
        assert!(r1.raw_text.contains("img=True"), "r1={}", r1.raw_text);
        assert!(r1.raw_text.contains("sys=True"), "r1={}", r1.raw_text);
        assert_eq!(r1.thoughts, "t1");

        // Turn 2: reuses the EXACT SAME warm process (turn=2, same PID!) and skips re-sending SYS_CONTRACT!
        let r2 = client
            .send_turn(
                &TurnRequest {
                    system_prompt: "SYS_CONTRACT".into(),
                    prompt: "Step 2".into(),
                    images: vec![],
                    model: "claude-sonnet-5-6".into(),
                    effort: ReasoningEffort::Low,
                    codex_fast: false,
                    new_session: false,
                },
                Some(tx),
            )
            .await
            .unwrap();
        assert!(r2.raw_text.contains("turn=2"), "r2={}", r2.raw_text);
        assert!(r2.raw_text.contains("img=False"), "r2={}", r2.raw_text);
        assert!(r2.raw_text.contains("sys=True"), "r2={}", r2.raw_text);
        assert_eq!(r2.thoughts, "t2");
        assert!(client.has_answered("claude-sonnet-5-6", ReasoningEffort::Low).await);
        assert!(!client.has_answered("claude-haiku-5-5", ReasoningEffort::Low).await);

        // Verify live deltas streamed through the channel
        let mut got_thought = false;
        while let Ok(d) = rx.try_recv() {
            if matches!(d, TurnDelta::Thought(_)) {
                got_thought = true;
            }
        }
        assert!(got_thought);

        client.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// This process does not stop when asked to, so it is replaced.
    #[tokio::test]
    async fn a_cancelled_turn_does_not_lose_the_earlier_steps() {
        let dir = std::env::temp_dir().join(format!("buadive-mock-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_claude.py");
        // Replies with everything it was sent, except to a prompt containing HANG.
        std::fs::write(
            &script,
            r#"import sys, json
for line in sys.stdin:
    if "control_request" in line: continue
    text = json.loads(line)["message"]["content"][-1]["text"]
    print(json.dumps({"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":"received"}}}), flush=True)
    if "HANG" not in text.split("CURRENT:")[-1]:
        print(json.dumps({"type":"result","is_error":False,"result":"REPLY<" + text + ">"}), flush=True)
"#,
        )
        .unwrap();
        let client = WarmClaudeClient::for_test_exe(python_shim(&script));
        let request = |prompt: &str, new_session| TurnRequest {
            system_prompt: "SYS_CONTRACT".into(),
            prompt: format!("CURRENT:{prompt}"),
            images: vec![],
            model: "claude-sonnet-5-6".into(),
            effort: ReasoningEffort::Low,
            codex_fast: false,
            new_session,
        };

        client.send_turn(&request("open mail", true), None).await.unwrap();

        // The user corrects the request while Claude is still working on it.
        let (tx, mut rx) = mpsc::unbounded_channel();
        let interrupted = request("HANG write to Bob", false);
        tokio::select! {
            _ = client.send_turn(&interrupted, Some(tx)) => panic!("the mock never answers this"),
            received = rx.recv() => assert!(received.is_some()),
        }

        let r = client.send_turn(&request("write to Ann", false), None).await.unwrap().raw_text;
        assert!(!r.contains("SYS_CONTRACT"), "the new process already has them: {r}");
        assert!(r.contains("open mail") && r.contains("REPLY<"), "{r}");
        assert!(r.contains("write to Bob"), "{r}");
        assert!(r.ends_with("CURRENT:write to Ann>"), "{r}");

        // The new process now knows the earlier steps, so they are sent only once.
        let r = client.send_turn(&request("send it", false), None).await.unwrap().raw_text;
        assert_eq!(r, "REPLY<CURRENT:send it>");

        // A new session starts without them.
        let r = client.send_turn(&request("open maps", true), None).await.unwrap().raw_text;
        assert!(!r.contains("mail") && !r.contains("Ann"), "{r}");

        client.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_interrupted_answer_keeps_the_conversation_and_its_process() {
        let dir = std::env::temp_dir().join(format!("buadive-mock-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_claude.py");
        // Counts the requests of this process, and stops an answer the way Claude does.
        std::fs::write(
            &script,
            r#"import sys, json
n = 0
for line in sys.stdin:
    if "control_request" in line:
        print(json.dumps({"type":"control_response","response":{"subtype":"success"}}), flush=True)
        print(json.dumps({"type":"result","subtype":"error_during_execution","is_error":True}), flush=True)
        continue
    n += 1
    text = json.loads(line)["message"]["content"][-1]["text"]
    print(json.dumps({"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":"received"}}}), flush=True)
    if "HANG" not in text:
        print(json.dumps({"type":"result","is_error":False,"result":str(n) + ":" + text,
            "usage":{"input_tokens":2,"cache_creation_input_tokens":40,"cache_read_input_tokens":900,"output_tokens":7}}), flush=True)
"#,
        )
        .unwrap();
        let client = WarmClaudeClient::for_test_exe(python_shim(&script));
        let request = |prompt: &str, new_session| TurnRequest {
            system_prompt: "SYS".into(),
            prompt: prompt.into(),
            images: vec![],
            model: "claude-sonnet-5-6".into(),
            effort: ReasoningEffort::Low,
            new_session, codex_fast: false,
        };
        let first = client.send_turn(&request("open mail", true), None).await.unwrap();
        assert_eq!(first.raw_text, "1:open mail");
        assert_eq!(first.tokens, Some(TokensUsed { new: 42, cached: 900, out: 7 }));

        for (word, answer) in [("write to Ann", "3:write to Ann"), ("send it", "5:send it")] {
            let hang = request("HANG", false);
            let (tx, mut rx) = mpsc::unbounded_channel();
            tokio::select! {
                _ = client.send_turn(&hang, Some(tx)) => panic!("the mock never answers this"),
                received = rx.recv() => assert!(received.is_some()),
            }
            // Same process, nothing told twice.
            assert_eq!(client.send_turn(&request(word, false), None).await.unwrap().raw_text, answer);
        }
        client.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
