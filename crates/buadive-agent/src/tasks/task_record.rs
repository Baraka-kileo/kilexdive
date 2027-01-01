//! Structured TaskRecord, pending draft slots, target/window binding, and 5-view
//! application-level session state (DIVE2.md §Voice & Memory / MiniSkydive / Skydive-Neo).

use crate::gate::WindowBinding;
use crate::parts::{Part, PartState};
use buadive_core::{SteerEvent, SteerSignal, VerificationState};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UtteranceRecord {
    pub session: Option<u64>,
    pub utterance: Option<u64>,
    pub revision: u64,
    pub text: String,
    pub raw_transcript: Option<String>,
    pub is_final: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftKind {
    Message,
    Comment,
    Email,
    Text,
}

/// Holds an explicit pending draft attached to a specific bound target/conversation.
/// Supports open empty slots (e.g. `"Comment..."` + pause -> `"Good video."`) so the
/// dictated words fill the draft verbatim instead of starting a new unrelated task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftSlot {
    pub kind: DraftKind,
    pub text: Option<String>,
    pub target_identity: String,
    pub composer_id: Option<String>,
    pub awaiting_body: bool,
    pub authorized_to_send: bool,
    pub held_by_user: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetBinding {
    pub window_hwnd: isize,
    pub process_name: String,
    pub window_title: String,
    /// Specific conversation header, channel name, or document title (e.g. "Ahmed", "Niko Omilana").
    pub entity_identity: String,
    /// Active browser document URL or site origin when bound (changes invalidate even with same HWND!).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_url: Option<String>,
    /// Specific editor / input identity bound for draft edits (e.g. parent comment + node id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_identity: Option<String>,
    pub valid: bool,
}

impl TargetBinding {
    pub fn to_window_binding(&self) -> WindowBinding {
        WindowBinding {
            hwnd: self.window_hwnd,
            process_name: self.process_name.clone(),
            title: self.window_title.clone(),
        }
    }

    pub fn matches_live(&self, current_hwnd: isize, current_entity: Option<&str>) -> bool {
        self.matches_live_context(current_hwnd, current_entity, None, None, None)
    }

    /// Strict D4.2 binding check: a different site/document URL, browser tab title, recipient,
    /// or editor invalidates inherited edit/send permissions EVEN IF `window_hwnd` is unchanged!
    pub fn matches_live_context(
        &self,
        current_hwnd: isize,
        current_entity: Option<&str>,
        current_url: Option<&str>,
        current_title: Option<&str>,
        current_editor: Option<&str>,
    ) -> bool {
        if !self.valid {
            return false;
        }
        if self.window_hwnd != 0 && current_hwnd != 0 && self.window_hwnd != current_hwnd {
            return false;
        }
        if let (Some(bound_url), Some(live_url)) = (self.document_url.as_deref(), current_url) {
            if !bound_url.trim().is_empty()
                && !live_url.trim().is_empty()
                && !bound_url.trim().eq_ignore_ascii_case(live_url.trim())
            {
                return false;
            }
        }
        if let Some(live_title) = current_title {
            if !self.window_title.trim().is_empty()
                && !live_title.trim().is_empty()
                && !self.window_title.trim().eq_ignore_ascii_case(live_title.trim())
            {
                return false;
            }
        }
        if !self.entity_identity.is_empty() {
            match current_entity {
                Some(live) if !live.trim().is_empty() => {
                    if !live.trim().eq_ignore_ascii_case(self.entity_identity.trim()) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        if let (Some(bound_ed), Some(live_ed)) = (self.editor_identity.as_deref(), current_editor) {
            if !bound_ed.trim().is_empty()
                && !live_ed.trim().is_empty()
                && !bound_ed.trim().eq_ignore_ascii_case(live_ed.trim())
            {
                return false;
            }
        }
        true
    }
}

/// Scoped action deduplication ledger (D4.2): scopes deduplication to `(intent, target, occurrence)`.
/// Repeating `"my profile"` while pending reuses the single pending navigation; repeating
/// `"scroll down"` after completion increments `occurrence` and executes a second scroll!
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentOccurrence {
    pub intent: String,
    pub target: String,
    pub occurrence: u64,
    pub completed: bool,
}

/// Remembers the latest verified scroll panel/popup so contextual follow-ups like `"More down."`
/// reuse the exact bound panel locally without calling the planner (D4.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedScrollTarget {
    pub hwnd: isize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_url: Option<String>,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub point_x: i32,
    pub point_y: i32,
    pub last_direction: String,
    #[serde(default)]
    pub visible_rows: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opener_name: Option<String>,
    pub generation: u64,
    pub verified_at_ms: u64,
    #[serde(default)]
    pub consecutive_unchanged: usize,
}

impl VerifiedScrollTarget {
    pub fn rect(&self) -> buadive_uia::Rect {
        buadive_uia::Rect {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }

    pub fn point(&self) -> (i32, i32) {
        (self.point_x, self.point_y)
    }

    pub fn matches_context(&self, hwnd: isize, doc_url: Option<&str>, now_ms: u64, ttl_ms: u64) -> bool {
        if self.hwnd != hwnd || now_ms < self.verified_at_ms || now_ms - self.verified_at_ms > ttl_ms {
            return false;
        }
        if let Some(bound) = self.document_url.as_deref().filter(|u| !u.trim().is_empty()) {
            return doc_url == Some(bound);
        }
        true
    }
}

/// Parent-anchored binding for a nested reply/comment editor (D4.3 §4).
/// Tracks pre-edit value and exact Dive-written text so safe correction rollback NEVER erases
/// user edits or targets a sibling editor with the same label!
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedEditorBinding {
    pub node_id: String,
    pub label: String,
    pub parent_anchor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_hint: Option<String>,
    pub hwnd: isize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_url: Option<String>,
    pub pre_edit_value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dive_written_value: Option<String>,
    pub valid: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorRollbackDecision {
    RestorePrior(String),
    PreserveUserEdit { current: String },
    BindingInvalidated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommittedEffect {
    pub step: usize,
    pub tool: String,
    pub summary: String,
    pub verification: VerificationState,
}

/// Exact screen-coordinate geometry of a shape recently drawn on a canvas/vector app
/// (Excalidraw, Figma, Paint, Slides, Miro, etc.) so follow-up connectors and z-order
/// edits ("put the circle behind the boxes") use exact pixel coordinates instead of
/// eyeballing downscaled screenshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasShapeRecord {
    pub kind: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl CanvasShapeRecord {
    pub fn center(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }

    pub fn left_mid(&self) -> (i32, i32) {
        (self.left, (self.top + self.bottom) / 2)
    }

    pub fn right_mid(&self) -> (i32, i32) {
        (self.right, (self.top + self.bottom) / 2)
    }

    pub fn top_mid(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, self.top)
    }

    pub fn bottom_mid(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, self.bottom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendAuthVerdict {
    Authorized {
        draft_text: String,
        target_identity: String,
    },
    NoDraftBound,
    HeldByUser,
    TargetInvalidated {
        expected: String,
        actual: String,
    },
    MissingTargetBinding,
}

/// One part of a job with several parts, from the AI's own checklist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub text: String,
    pub done: bool,
    /// Left over when the user asked for something else. Nothing insists on it any more.
    #[serde(default)]
    pub earlier: bool,
    /// What was found for it. Stays when the page, the AI or its memory changes.
    #[serde(default)]
    pub fact: Option<Fact>,
    /// Why it may not be right, although the AI says it is done.
    #[serde(default)]
    pub doubt: Option<String>,
    /// Why it was left out, so that the others could go on.
    #[serde(default)]
    pub failed: Option<String>,
    /// Only the user can do it, such as signing in.
    #[serde(default)]
    pub left_for_user: bool,
}

/// What was found for one part, and the page or file it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub text: String,
    pub from: String,
}

const TODO_MAX_ITEMS: usize = 12;
const TODO_MAX_CHARS: usize = 100;

/// Complete structured state for one active task (replaces ad-hoc last-utterance tracking).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub goal: String,
    pub constraints: Vec<String>,
    pub source_utterances: Vec<UtteranceRecord>,
    pub dependencies: Vec<String>,
    pub bound_target: Option<TargetBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_scroll: Option<VerifiedScrollTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nested_editor: Option<NestedEditorBinding>,
    pub draft: Option<DraftSlot>,
    pub completed_effects: Vec<CommittedEffect>,
    #[serde(default)]
    pub intent_ledger: Vec<IntentOccurrence>,
    #[serde(default)]
    pub canvas_shapes: Vec<CanvasShapeRecord>,
    pub unresolved_steps: Vec<String>,
    #[serde(default)]
    pub todo: Vec<TodoItem>,
    /// How many sentences the last list was made from, and how long the last one was.
    #[serde(default)]
    pub todo_heard: (usize, usize),
    /// The same for the request that is being answered.
    #[serde(default)]
    pub sent_heard: Option<(usize, usize)>,
    /// Something was bought or booked during this job.
    #[serde(default)]
    pub paid: bool,
    /// The tool we asked permission for, and how many sentences had been said by then.
    #[serde(default)]
    pub asked: Option<(String, usize)>,
    pub verification_state: VerificationState,
    pub verification_evidence: Vec<String>,
}

impl TaskRecord {
    pub fn from_utterance(ev: &SteerEvent) -> Self {
        let mut rec = Self {
            id: buadive_core::Uuid::new_v4().to_string(),
            goal: ev.text.trim().to_string(),
            constraints: Vec::new(),
            source_utterances: Vec::new(),
            dependencies: Vec::new(),
            bound_target: None,
            verified_scroll: None,
            nested_editor: None,
            draft: None,
            completed_effects: Vec::new(),
            intent_ledger: Vec::new(),
            canvas_shapes: Vec::new(),
            unresolved_steps: Vec::new(),
            todo: Vec::new(),
            todo_heard: (0, 0),
            sent_heard: None,
            paid: false,
            asked: None,
            verification_state: VerificationState::Executed,
            verification_evidence: Vec::new(),
        };
        rec.ingest_utterance(ev);
        rec
    }

    /// Merges an incoming utterance revision by `(session, utterance)` ID so partial updates
    /// NEVER create duplicate tasks, extracts hard constraints, and detects pending comment/message slots.
    pub fn ingest_utterance(&mut self, ev: &SteerEvent) {
        self.remember_words(ev);
        self.note_goal(ev);
    }

    /// Keeps what the user said, word for word. `ev` is the speech itself, not the merged goal.
    pub(crate) fn remember_words(&mut self, ev: &SteerEvent) {
        let trimmed = ev.text.trim();
        if trimmed.is_empty() {
            return;
        }

        // Deduplicate by (session, utterance) ID!
        if let Some(existing) = self.source_utterances.iter_mut().find(|u| {
            u.session.is_some()
                && u.session == ev.session
                && u.utterance.is_some()
                && u.utterance == ev.utterance
        }) {
            existing.revision = ev.revision.max(existing.revision + 1);
            existing.text = trimmed.to_string();
            if ev.raw_transcript.is_some() {
                existing.raw_transcript = ev.raw_transcript.clone();
            }
            existing.is_final |= ev.is_final;
        } else {
            self.source_utterances.push(UtteranceRecord {
                session: ev.session,
                utterance: ev.utterance,
                revision: ev.revision,
                text: trimmed.to_string(),
                raw_transcript: ev.raw_transcript.clone(),
                is_final: ev.is_final,
            });
        }
        if self.source_utterances.len() == 1 {
            self.goal = trimmed.to_string();
        }
    }

    /// Drops an utterance that turned out to be only noise.
    pub(crate) fn forget_words(&mut self, ev: &SteerEvent) {
        self.source_utterances.retain(|u| {
            u.session.is_none() || u.utterance.is_none() || u.session != ev.session || u.utterance != ev.utterance
        });
    }

    /// Another job starts: its sentences, finished steps and remaining steps are its own.
    pub(crate) fn start_job(&mut self, ev: &SteerEvent) {
        self.source_utterances.clear();
        self.completed_effects.clear();
        self.unresolved_steps.clear();
        self.todo.clear();
        self.todo_heard = (0, 0);
        self.sent_heard = None;
        self.paid = false;
        self.asked = None;
        self.goal = ev.text.trim().to_string();
        self.remember_words(ev);
    }

    /// Everything asked for in this job. The last sentence may be only "I entered it".
    pub(crate) fn whole_request(&self) -> Option<String> {
        let said: Vec<&str> = self
            .source_utterances
            .iter()
            .map(|u| u.text.trim())
            .filter(|text| !text.is_empty() && !crate::agenda::is_continue(text))
            .collect();
        (said.len() > 1).then(|| said.join(" "))
    }

    /// Whether the end of this sentence was heard already.
    pub(crate) fn heard_ending(&self, ev: &SteerEvent) -> bool {
        ev.utterance.is_some()
            && self
                .source_utterances
                .iter()
                .any(|u| u.is_final && u.session == ev.session && u.utterance == ev.utterance)
    }

    /// Takes a new checklist and ticks finished items, counted from 1. Returns the newly ticked ones.
    pub(crate) fn apply_checklist(&mut self, todo: Option<Vec<String>>, finished: &[usize]) -> Vec<usize> {
        if let Some(list) = todo {
            let list: Vec<String> = list.iter().take(TODO_MAX_ITEMS)
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TODO_MAX_CHARS).collect())
                .collect();
            if !list.is_empty() {
                let spoken = self.said_since_list().filter(|_| !self.todo.is_empty());
                self.todo = crate::parts::merge(&self.todo, &list, spoken.as_deref());
                self.todo.truncate(TODO_MAX_ITEMS);
                // Words that came while the AI was writing are not in its list yet.
                self.todo_heard = self.sent_heard.unwrap_or_else(|| self.heard_so_far());
            }
        }
        let mut ticked = Vec::new();
        for &number in finished {
            if let Some(item) = number.checked_sub(1).and_then(|i| self.todo.get_mut(i)) {
                if !item.done {
                    (item.done, item.doubt, item.failed, item.earlier) = (true, None, None, false);
                    ticked.push(number);
                }
            }
        }
        ticked
    }

    /// The user asked for something else: open items wait until they want to go on.
    pub(crate) fn set_open_items_aside(&mut self, aside: bool) {
        for item in self.todo.iter_mut().filter(|item| !item.done) {
            item.earlier = aside;
            if !aside {
                // "Continue" gives every part another chance.
                (item.failed, item.left_for_user) = (None, false);
            }
        }
    }

    /// The steps that should have finished these items failed.
    pub(crate) fn reopen(&mut self, numbers: &[usize]) {
        for &number in numbers {
            if let Some(item) = number.checked_sub(1).and_then(|i| self.todo.get_mut(i)) {
                item.done = false;
            }
        }
    }

    /// How many checklist items are surely done, and how many there are.
    pub(crate) fn steps(&self) -> (usize, usize) {
        (self.todo.iter().filter(|item| item.done && item.doubt.is_none()).count(), self.todo.len())
    }

    /// The checklist of this job, with what became of each part.
    pub(crate) fn parts(&self) -> Vec<Part> {
        self.todo.iter().filter(|item| !item.earlier).map(|item| {
            let fact = item.fact.as_ref().map(|f| f.text.clone()).unwrap_or_default();
            let (state, fact) = match (&item.failed, &item.doubt) {
                (Some(why), _) => (PartState::Failed, why.clone()),
                (_, Some(why)) if item.done => (PartState::Unsure, if fact.is_empty() { why.clone() } else { fact }),
                _ if item.done => (PartState::Done, fact),
                _ => (PartState::Open, String::new()),
            };
            Part { text: item.text.clone(), state, fact }
        }).collect()
    }

    /// The open checklist items with their numbers: "2. mail Ana".
    pub(crate) fn open_items(&self) -> Vec<String> {
        self.todo
            .iter()
            .enumerate()
            .filter(|(_, item)| !item.done && !item.earlier && item.failed.is_none())
            .map(|(i, item)| format!("{}. {}", i + 1, item.text))
            .collect()
    }

    /// Reads constraints, follow-up steps and drafts from the current goal.
    pub(crate) fn note_goal(&mut self, ev: &SteerEvent) {
        let trimmed = ev.text.trim();
        if trimmed.is_empty() {
            return;
        }

        // Append explicit dependency clauses ("And then open WhatsApp...")
        if ev.signal == SteerSignal::AppendDependency {
            let dep = strip_dependency_lead(trimmed);
            if !dep.is_empty() && !self.dependencies.iter().any(|d| d.eq_ignore_ascii_case(dep)) {
                self.dependencies.push(dep.to_string());
            }
        }

        self.goal = trimmed.to_string();
        self.extract_constraints(trimmed);
        self.detect_draft_intent(trimmed);
    }

    /// If an open empty draft slot is waiting for dictated words (e.g. `"Comment..."` + pause ->
    /// `"Good video."`), fills that exact slot verbatim and returns `true` so the harness NEVER
    /// misinterprets `"Good video."` as a new unrelated task or review!
    pub fn try_fill_pending_draft(&mut self, ev: &SteerEvent) -> bool {
        let Some(ref mut slot) = self.draft else {
            return false;
        };
        if !slot.awaiting_body {
            return false;
        }
        let body = ev.text.trim();
        if body.is_empty() {
            return false;
        }
        // Don't swallow explicit control commands into the draft body
        let low = body.trim_end_matches(['.', '!', '?']).to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "stop" | "cancel" | "wait" | "pause" | "pause it" | "wait, pause it" | "what's left" | "whats left" | "scratch that" | "never mind"
        ) || buadive_core::indonesian::command(body).is_some()
            || buadive_core::bengali::is_control(body)
            || buadive_core::romanian::is_control(body)
            || buadive_core::french::is_control(body)
            || buadive_core::chinese::is_control(body)
        {
            return false;
        }
        let exact = body.trim_matches(['"', '\'', '“', '”', '‘', '’']).trim().to_string();
        slot.text = Some(exact.clone());
        slot.awaiting_body = false;
        self.unresolved_steps
            .retain(|s| !s.to_ascii_lowercase().contains("waiting for"));
        self.unresolved_steps
            .push(format!("Draft ready ({:?}): \"{}\"", slot.kind, exact));
        true
    }

    /// Binds a verified active window & conversation/channel identity (e.g. WhatsApp chat "Ahmed").
    pub fn bind_target(
        &mut self,
        hwnd: isize,
        process_name: impl Into<String>,
        window_title: impl Into<String>,
        entity_identity: impl Into<String>,
    ) {
        self.bind_target_context(hwnd, process_name, window_title, entity_identity, None, None);
    }

    /// Binds full D4.2/D4.3 target context including document URL and specific editor identity.
    pub fn bind_target_context(
        &mut self,
        hwnd: isize,
        process_name: impl Into<String>,
        window_title: impl Into<String>,
        entity_identity: impl Into<String>,
        document_url: Option<String>,
        editor_identity: Option<String>,
    ) {
        let entity = entity_identity.into();
        self.bound_target = Some(TargetBinding {
            window_hwnd: hwnd,
            process_name: process_name.into(),
            window_title: window_title.into(),
            entity_identity: entity.clone(),
            document_url,
            editor_identity,
            valid: true,
        });
        if let Some(ref mut draft) = self.draft {
            if draft.target_identity.is_empty() {
                draft.target_identity = entity;
            }
        }
    }

    /// Observes live browser tab/document/editor context and invalidates inherited edit/send
    /// permissions even when `window_hwnd` is unchanged (e.g. user switched browser tabs!).
    pub fn observe_live_context(
        &mut self,
        current_hwnd: isize,
        current_entity: Option<&str>,
        current_url: Option<&str>,
        current_title: Option<&str>,
        current_editor: Option<&str>,
    ) -> bool {
        if let Some(ref scroll) = self.verified_scroll {
            let hwnd_mismatch = scroll.hwnd != 0 && current_hwnd != 0 && scroll.hwnd != current_hwnd;
            let url_mismatch = scroll
                .document_url
                .as_deref()
                .zip(current_url)
                .is_some_and(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty() && !a.trim().eq_ignore_ascii_case(b.trim()));
            if hwnd_mismatch || url_mismatch {
                self.verified_scroll = None;
            }
        }
        if let Some(ref mut ed) = self.nested_editor {
            let hwnd_mismatch = ed.hwnd != 0 && current_hwnd != 0 && ed.hwnd != current_hwnd;
            let url_mismatch = ed
                .document_url
                .as_deref()
                .zip(current_url)
                .is_some_and(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty() && !a.trim().eq_ignore_ascii_case(b.trim()));
            if hwnd_mismatch || url_mismatch {
                ed.valid = false;
            }
        }
        if let Some(ref mut target) = self.bound_target {
            if !target.matches_live_context(
                current_hwnd,
                current_entity,
                current_url,
                current_title,
                current_editor,
            ) {
                target.valid = false;
                if let Some(ref mut draft) = self.draft {
                    draft.authorized_to_send = false;
                }
                return false;
            }
        }
        true
    }

    pub fn record_verified_scroll(&mut self, target: VerifiedScrollTarget) {
        self.verified_scroll = Some(target);
    }

    pub fn active_scroll_target(
        &self,
        hwnd: isize,
        doc_url: Option<&str>,
        now_ms: u64,
        ttl_ms: u64,
    ) -> Option<&VerifiedScrollTarget> {
        self.verified_scroll
            .as_ref()
            .filter(|t| t.matches_context(hwnd, doc_url, now_ms, ttl_ms))
    }

    pub fn invalidate_scroll_target(&mut self) {
        self.verified_scroll = None;
    }

    pub fn bind_nested_editor(&mut self, binding: NestedEditorBinding) {
        self.nested_editor = Some(binding);
    }

    /// Safe D4.3 correction cleanup: restores `pre_edit_value` ONLY when the original editor
    /// binding is still valid AND the live editor value still matches Dive's exact written text!
    pub fn evaluate_editor_rollback(
        &self,
        live_hwnd: isize,
        live_doc_url: Option<&str>,
        live_value: &str,
    ) -> EditorRollbackDecision {
        let Some(ref ed) = self.nested_editor else {
            return EditorRollbackDecision::BindingInvalidated;
        };
        if !ed.valid || (ed.hwnd != 0 && live_hwnd != 0 && ed.hwnd != live_hwnd) {
            return EditorRollbackDecision::BindingInvalidated;
        }
        if let (Some(bound_url), Some(cur_url)) = (ed.document_url.as_deref(), live_doc_url) {
            if !bound_url.trim().is_empty()
                && !cur_url.trim().is_empty()
                && !bound_url.trim().eq_ignore_ascii_case(cur_url.trim())
            {
                return EditorRollbackDecision::BindingInvalidated;
            }
        }
        match ed.dive_written_value.as_deref() {
            Some(written) if live_value == written => {
                EditorRollbackDecision::RestorePrior(ed.pre_edit_value.clone())
            }
            _ => EditorRollbackDecision::PreserveUserEdit {
                current: live_value.to_string(),
            },
        }
    }

    /// Begins a scoped `(intent, target, occurrence)` entry. Returns `None` if an identical
    /// `(intent, target)` is ALREADY pending (suppressing duplicate repeated profile requests),
    /// or `Some(occurrence)` for a new/subsequent occurrence (e.g. a 2nd scroll after the 1st finished!).
    pub fn begin_scoped_intent(&mut self, intent: &str, target: &str) -> Option<u64> {
        let intent_n = intent.trim().to_ascii_lowercase();
        let target_n = target.trim().to_ascii_lowercase();
        if self
            .intent_ledger
            .iter()
            .any(|e| !e.completed && e.intent == intent_n && e.target == target_n)
        {
            return None;
        }
        let next_occ = self
            .intent_ledger
            .iter()
            .filter(|e| e.intent == intent_n && e.target == target_n)
            .map(|e| e.occurrence)
            .max()
            .unwrap_or(0)
            + 1;
        self.intent_ledger.push(IntentOccurrence {
            intent: intent_n,
            target: target_n,
            occurrence: next_occ,
            completed: false,
        });
        if self.intent_ledger.len() > 32 {
            self.intent_ledger.remove(0);
        }
        Some(next_occ)
    }

    /// Marks the active `(intent, target, occurrence)` completed so a later intentional repeat
    /// (like saying `"scroll down"` a second time) dispatches as occurrence `N + 1`!
    pub fn complete_scoped_intent(&mut self, intent: &str, target: &str, occurrence: u64) {
        let intent_n = intent.trim().to_ascii_lowercase();
        let target_n = target.trim().to_ascii_lowercase();
        if let Some(entry) = self.intent_ledger.iter_mut().rev().find(|e| {
            e.intent == intent_n && e.target == target_n && e.occurrence == occurrence
        }) {
            entry.completed = true;
        }
    }

    /// Sets or updates a draft message/comment explicitly (always draft-only until authorized!).
    pub fn set_draft(&mut self, kind: DraftKind, text: impl Into<String>, composer_id: Option<String>) {
        let target_identity = self
            .bound_target
            .as_ref()
            .map(|t| t.entity_identity.clone())
            .unwrap_or_default();
        self.draft = Some(DraftSlot {
            kind,
            text: Some(text.into()),
            target_identity,
            composer_id,
            awaiting_body: false,
            authorized_to_send: false,
            held_by_user: false,
        });
    }

    /// Holds outgoing send/post actions (e.g. `"Wait, pause it"` / `"Don't send it yet"`).
    pub fn hold_outgoing_draft(&mut self) {
        if let Some(ref mut draft) = self.draft {
            draft.authorized_to_send = false;
            draft.held_by_user = true;
        }
    }

    /// Invalidates the bound target immediately if the user switched chats/windows!
    pub fn observe_live_target(&mut self, current_hwnd: isize, current_entity: Option<&str>) {
        if let Some(ref mut target) = self.bound_target {
            if !target.matches_live(current_hwnd, current_entity) {
                target.valid = false;
                if let Some(ref mut draft) = self.draft {
                    draft.authorized_to_send = false;
                }
            }
        }
    }

    /// Verifies standalone `"Send."` authorization against the live chat/target identity and draft.
    /// NEVER allows sending in a different chat or after a target switch!
    pub fn authorize_standalone_send(
        &mut self,
        current_hwnd: isize,
        current_entity: Option<&str>,
    ) -> SendAuthVerdict {
        let Some(ref mut draft) = self.draft else {
            return SendAuthVerdict::NoDraftBound;
        };
        let Some(ref draft_text) = draft.text.clone() else {
            return SendAuthVerdict::NoDraftBound;
        };
        if draft.held_by_user {
            return SendAuthVerdict::HeldByUser;
        }
        let Some(ref mut target) = self.bound_target else {
            return SendAuthVerdict::MissingTargetBinding;
        };
        if !target.valid {
            return SendAuthVerdict::TargetInvalidated {
                expected: target.entity_identity.clone(),
                actual: current_entity.unwrap_or("<changed>").to_string(),
            };
        }
        if !target.matches_live(current_hwnd, current_entity) {
            target.valid = false;
            draft.authorized_to_send = false;
            return SendAuthVerdict::TargetInvalidated {
                expected: target.entity_identity.clone(),
                actual: current_entity.unwrap_or("<unknown>").to_string(),
            };
        }
        draft.authorized_to_send = true;
        SendAuthVerdict::Authorized {
            draft_text: draft_text.clone(),
            target_identity: target.entity_identity.clone(),
        }
    }

    /// Clears recipient bindings & send permissions whenever a new unrelated task starts!
    pub fn reset_for_unrelated_task(&mut self, next_ev: &SteerEvent) {
        *self = Self::from_utterance(next_ev);
    }

    pub fn record_effect(&mut self, step: usize, tool: impl Into<String>, summary: impl Into<String>, state: VerificationState) {
        let summary = summary.into();
        self.paid |= summary.to_lowercase().split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "pay" | "buy" | "order" | "checkout" | "purchase" | "book" | "reserve" | "lipa" | "nunua" | "pagar" | "payer"));
        self.completed_effects.push(CommittedEffect {
            step,
            tool: tool.into(),
            summary,
            verification: state,
        });
        if self.completed_effects.len() > 24 {
            let drop_n = self.completed_effects.len() - 24;
            self.completed_effects.drain(0..drop_n);
        }
    }

    pub fn record_canvas_drag(&mut self, kind: impl Into<String>, x0: i32, y0: i32, x1: i32, y1: i32) {
        let left = x0.min(x1);
        let right = x0.max(x1);
        let top = y0.min(y1);
        let bottom = y0.max(y1);
        if (right - left) < 12 && (bottom - top) < 12 {
            return;
        }
        self.canvas_shapes.push(CanvasShapeRecord {
            kind: kind.into(),
            left,
            top,
            right,
            bottom,
            label: None,
        });
        if self.canvas_shapes.len() > 10 {
            let drop_n = self.canvas_shapes.len() - 10;
            self.canvas_shapes.drain(0..drop_n);
        }
    }

    pub fn attach_canvas_label(&mut self, click_xy: Option<(i32, i32)>, text: &str) {
        let clean = text.trim();
        if clean.is_empty() || self.canvas_shapes.is_empty() {
            return;
        }
        if let Some((x, y)) = click_xy {
            if let Some(shape) = self.canvas_shapes.iter_mut().rev().find(|s| {
                x >= s.left - 30 && x <= s.right + 30 && y >= s.top - 30 && y <= s.bottom + 30
            }) {
                shape.label = Some(clean.chars().take(36).collect());
                return;
            }
        }
        if let Some(shape) = self.canvas_shapes.iter_mut().rev().find(|s| s.label.is_none()) {
            shape.label = Some(clean.chars().take(36).collect());
        }
    }

    pub fn clear_canvas_shapes(&mut self) {
        self.canvas_shapes.clear();
    }

    pub fn record_verification(&mut self, state: VerificationState, evidence: impl Into<String>) {
        self.verification_state = state;
        let ev = evidence.into();
        if !ev.trim().is_empty() {
            self.verification_evidence.push(ev);
            if self.verification_evidence.len() > 8 {
                self.verification_evidence.remove(0);
            }
        }
    }

    /// Direct answer for `"What's left?"` (DIVE2.md §The experience).
    pub fn status_report(&self) -> String {
        let mut parts = Vec::new();
        if let Some(ref t) = self.bound_target {
            if !t.entity_identity.is_empty() {
                parts.push(format!(
                    "Target: {} ({})",
                    t.entity_identity,
                    if t.valid { "bound" } else { "invalidated" }
                ));
            }
        }
        if !self.completed_effects.is_empty() {
            let done_list: Vec<&str> = self
                .completed_effects
                .iter()
                .rev()
                .take(3)
                .rev()
                .map(|e| e.summary.as_str())
                .collect();
            parts.push(format!("Completed: {}", done_list.join("; ")));
        }
        if !self.verification_evidence.is_empty() {
            parts.push(format!(
                "Verified ({}): {}",
                self.verification_state.label(),
                self.verification_evidence.last().unwrap()
            ));
        }
        if let Some(ref d) = self.draft {
            match &d.text {
                Some(txt) => parts.push(format!(
                    "Pending {:?} draft (unsent{}): \"{}\"",
                    d.kind,
                    if d.held_by_user { ", held" } else { "" },
                    txt
                )),
                None => parts.push(format!("Pending {:?} draft: awaiting your words", d.kind)),
            }
        }
        let found: Vec<&str> = self.todo.iter().filter(|i| i.done).filter_map(|i| i.fact.as_ref()).map(|f| f.text.as_str()).collect();
        if !found.is_empty() {
            parts.push(format!("Found: {}", found.join("; ")));
        }
        let open = self.open_items();
        if !open.is_empty() {
            parts.push(format!("Left: {}", open.join("; ")));
        }
        if !self.dependencies.is_empty() {
            parts.push(format!("Queued next: {}", self.dependencies.join(" -> ")));
        }
        if !self.constraints.is_empty() {
            parts.push(format!("Constraints: {}", self.constraints.join("; ")));
        }
        if parts.is_empty() {
            format!("Active goal: {} (no pending drafts).", self.goal)
        } else {
            parts.join(" | ")
        }
    }

    /// Compact structured block preserved verbatim across context compaction & provider handoffs.
    pub fn to_prompt_block(&self) -> String {
        self.prompt_block(true)
    }

    /// `include_done` is false when the request already lists the recent actions elsewhere.
    pub(crate) fn prompt_block(&self, include_done: bool) -> String {
        let mut out = self.said_block() + &self.facts_block();
        if include_done {
            let done: Vec<String> = self
                .completed_effects
                .iter()
                .filter(|e| !matches!(e.tool.as_str(), "wait" | "watch_dom" | "screenshot" | "inspect" | "snippet"))
                .map(|e| clip(&e.summary, 45))
                .filter(|s| !s.is_empty())
                .collect();
            if !done.is_empty() {
                let start = done.len().saturating_sub(6);
                out.push_str(&format!("[DONE]: {}\n", done[start..].join("; ")));
            }
        }
        // The draft lines below already tell the model about a waiting or ready draft.
        let left: Vec<&str> = self
            .unresolved_steps
            .iter()
            .map(String::as_str)
            .filter(|s| self.draft.is_none() || !(s.starts_with("Waiting for") || s.starts_with("Draft ready")))
            .collect();
        // The checklist is short already, and a cut item could not be done.
        let mut open = self.open_items();
        if !left.is_empty() {
            open.push(clip(&left.join("; "), 270));
        }
        if !open.is_empty() {
            out.push_str(&format!("[LEFT]: {}\n", open.join("; ")));
        }
        let aside: Vec<&str> = self.todo.iter().filter(|item| !item.done && item.earlier && item.failed.is_none()).map(|item| item.text.as_str()).collect();
        if !aside.is_empty() {
            out.push_str(&format!("[SET ASIDE, not asked for now, do not bring it up]: {}\n", aside.join("; ")));
        }
        if !self.constraints.is_empty() {
            out.push_str("[TASK CONSTRAINTS — MUST PRESERVE]: ");
            out.push_str(&self.constraints.join(" | "));
            out.push('\n');
        }
        if let Some(ref target) = self.bound_target {
            out.push_str(&format!(
                "[BOUND TARGET]: {} (window=\"{}\", valid={})\n",
                target.entity_identity, target.window_title, target.valid
            ));
        }
        if let Some(ref draft) = self.draft {
            match &draft.text {
                Some(body) => out.push_str(&format!(
                    "[ACTIVE DRAFT ({:?}, authorized_to_send={}, held={})]: \"{}\"\n",
                    draft.kind, draft.authorized_to_send, draft.held_by_user, body
                )),
                None => out.push_str(&format!(
                    "[PENDING EMPTY DRAFT ({:?})]: Wait for the user's dictated text.\n",
                    draft.kind
                )),
            }
        }
        if !self.dependencies.is_empty() {
            out.push_str("[QUEUED DEPENDENCIES]: ");
            out.push_str(&self.dependencies.join(" -> "));
            out.push('\n');
        }
        if !self.canvas_shapes.is_empty() {
            out.push_str(
                "[RECENT CANVAS SHAPES (exact screen coords; use edge midpoints for connectors & select top shape to send behind)]:\n",
            );
            for (idx, s) in self.canvas_shapes.iter().enumerate() {
                let (cx, cy) = s.center();
                let (lx, ly) = s.left_mid();
                let (rx, ry) = s.right_mid();
                let lbl = s
                    .label
                    .as_deref()
                    .map(|l| format!(" \"{l}\""))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "- #{} {}{} [{},{}..{},{}] center=({},{}) L=({},{}) R=({},{})\n",
                    idx + 1,
                    s.kind,
                    lbl,
                    s.left,
                    s.top,
                    s.right,
                    s.bottom,
                    cx,
                    cy,
                    lx,
                    ly,
                    rx,
                    ry
                ));
            }
        }
        out
    }

    /// The finished sentences of this job in the user's own words, at most `SAID_MAX_CHARS` long.
    fn said_block(&self) -> String {
        const SAID_MAX_CHARS: usize = 1500;
        let count = self.source_utterances.len();
        let mut said: Vec<String> = Vec::new();
        for (i, u) in self.source_utterances.iter().enumerate() {
            // The recognizer sends no final when it equals the last partial, so a later sentence also ends one.
            if !u.is_final && i + 1 == count {
                continue;
            }
            let text = u.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let repeated = said.last().is_some_and(|prev| same_words(prev, &text));
            if !text.is_empty() && !repeated {
                said.push(text);
            }
        }
        if said.is_empty() || (said.len() == 1 && same_words(&said[0], &self.goal)) {
            return String::new();
        }
        let mut out = String::from("[YOU SAID] (the user's exact words, oldest first, newest wins):\n");
        // Room for the heading and the "left out" line.
        let budget = SAID_MAX_CHARS - 120;
        let line_len = |s: &str| s.chars().count() + 3;
        let total: usize = said.iter().map(|s| line_len(s)).sum();
        if total <= budget {
            for s in &said {
                out.push_str(&format!("- {s}\n"));
            }
            return out;
        }
        // Too long: the first two sentences, then as many of the newest as fit.
        let last = said.len() - 1;
        let first: Vec<String> = said.iter().take(last.min(2)).map(|s| clip(s, 250)).collect();
        let mut newest = vec![clip(&said[last], 700)];
        let mut used: usize = first.iter().chain(newest.iter()).map(|s| line_len(s)).sum();
        let mut next = last;
        while next > first.len() && used + line_len(&said[next - 1]) <= budget {
            next -= 1;
            used += line_len(&said[next]);
            newest.push(said[next].clone());
        }
        for s in &first {
            out.push_str(&format!("- {s}\n"));
        }
        let left_out = next - first.len();
        if left_out > 0 {
            out.push_str(&format!("({left_out} sentences left out)\n"));
        }
        for s in newest.iter().rev() {
            out.push_str(&format!("- {s}\n"));
        }
        out
    }

    fn extract_constraints(&mut self, text: &str) {
        let low = text.to_ascii_lowercase();
        let mut hold = false;
        let mut push_unique = |c: &str| {
            if !self.constraints.iter().any(|x| x == c) {
                self.constraints.push(c.to_string());
            }
        };
        if low.contains("most popular") || low.contains("top video") {
            push_unique("Select Videos -> Popular (never substitute latest upload)");
        }
        if crate::agenda::hold_enter(&low) {
            push_unique("Draft only. Do not press Enter or submit. Editor directions are not text to type.");
            hold = true;
        }
        if low.contains("don't send") || low.contains("dont send") || low.contains("do not send") || low.contains("draft only") {
            push_unique("Draft only — do not send or post yet");
            hold = true;
        }
        if low.contains("in the browser") || low.contains("in browser") {
            push_unique("Use web browser tab (not desktop app)");
        }
        if low.contains("incognito") || low.contains("private window") {
            push_unique("Use Incognito/Private browser window");
        }
        drop(push_unique);
        if hold {
            self.hold_outgoing_draft();
        }
    }

    fn detect_draft_intent(&mut self, text: &str) {
        let trimmed = text.trim().trim_end_matches(['.', '!', '?', ',']);
        let low = trimmed.to_ascii_lowercase();

        // Detect unfinished open draft slot: "and comment" / "comment" / "reply" followed by pause
        if matches!(
            low.as_str(),
            "comment" | "and comment" | "leave a comment" | "and leave a comment"
        ) || low.ends_with(" and comment")
            || low.ends_with(" leave a comment")
        {
            if self.draft.is_none() {
                let target_identity = self
                    .bound_target
                    .as_ref()
                    .map(|t| t.entity_identity.clone())
                    .unwrap_or_default();
                self.draft = Some(DraftSlot {
                    kind: DraftKind::Comment,
                    text: None,
                    target_identity,
                    composer_id: None,
                    awaiting_body: true,
                    authorized_to_send: false,
                    held_by_user: false,
                });
                self.unresolved_steps
                    .push("Waiting for comment text".into());
            }
            return;
        }

        // Detect explicit quoted draft: `Type 'Who is this?' in this WhatsApp chat`
        if let Some(quoted) = extract_quoted_literal(trimmed) {
            let kind = if low.contains("comment") {
                DraftKind::Comment
            } else if low.contains("email") || low.contains("mail") {
                DraftKind::Email
            } else {
                DraftKind::Message
            };
            let target_identity = self
                .bound_target
                .as_ref()
                .map(|t| t.entity_identity.clone())
                .unwrap_or_default();
            self.draft = Some(DraftSlot {
                kind,
                text: Some(quoted),
                target_identity,
                composer_id: None,
                awaiting_body: false,
                authorized_to_send: false,
                held_by_user: false,
            });
        }
    }
}

/// Five separated application-level context views (DIVE2.md §Voice & Memory / Skydive-Neo).
/// Keeps static instructions, current screen, session history + pending task constraints,
/// live speech, and execution results cleanly isolated so compaction never drops pending work.
#[derive(Debug, Clone, Default)]
pub struct SessionStateViews {
    pub static_instructions: String,
    pub current_screen: String,
    pub session_history: String,
    pub live_speech: String,
    pub execution_results: String,
}

impl SessionStateViews {
    pub fn render_turn_prompt(&self, task: Option<&TaskRecord>) -> String {
        let mut out = String::with_capacity(2048);
        if !self.live_speech.trim().is_empty() {
            out.push_str(self.live_speech.trim());
            out.push('\n');
        }
        if let Some(rec) = task {
            let block = rec.to_prompt_block();
            if !block.is_empty() {
                out.push_str(&block);
            }
        }
        if !self.execution_results.trim().is_empty() {
            out.push_str(self.execution_results.trim());
            out.push('\n');
        }
        if !self.session_history.trim().is_empty() {
            out.push_str(self.session_history.trim());
            out.push('\n');
        }
        if !self.current_screen.trim().is_empty() {
            out.push_str(self.current_screen.trim());
            out.push('\n');
        }
        out
    }
}

/// One line of at most `max` characters.
fn clip(s: &str, max: usize) -> String {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let mut short: String = line.chars().take(max.saturating_sub(1)).collect();
    short.push('…');
    short
}

pub(crate) fn same_words(a: &str, b: &str) -> bool {
    let plain = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_end_matches(['.', '!', '?', ','])
            .to_lowercase()
    };
    plain(a) == plain(b)
}

fn strip_dependency_lead(s: &str) -> &str {
    let low = s.to_ascii_lowercase();
    for p in ["and then ", "after that, ", "after that ", "then "] {
        if low.starts_with(p) {
            return s[p.len()..].trim();
        }
    }
    s.trim()
}

fn extract_quoted_literal(s: &str) -> Option<String> {
    for (open, close) in [('"', '"'), ('\'', '\''), ('“', '”'), ('‘', '’')] {
        if let Some(start) = s.find(open) {
            let rest = &s[start + open.len_utf8()..];
            if let Some(end) = rest.find(close) {
                let inner = rest[..end].trim();
                if !inner.is_empty() {
                    return Some(inner.to_string());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_comment_pause_fills_draft_verbatim_without_creating_duplicate_task() {
        let u1 = SteerEvent::voice_partial("Open YouTube and find Niko", "Open YouTube and find Niko", 5)
            .in_session(1)
            .in_utterance(1)
            .with_revision(1);
        let mut rec = TaskRecord::from_utterance(&u1);

        // Revision 2 of the SAME utterance updates in place (still 1 utterance, never duplicated!)
        let u1_rev2 = SteerEvent::voice_final(
            "Open YouTube and find Niko Omilana's most popular video and comment",
            11,
        )
        .in_session(1)
        .in_utterance(1)
        .with_revision(2);
        rec.ingest_utterance(&u1_rev2);
        assert_eq!(rec.source_utterances.len(), 1);
        assert!(rec.constraints.iter().any(|c| c.contains("Popular")));
        assert!(rec.draft.as_ref().is_some_and(|d| d.awaiting_body && d.kind == DraftKind::Comment));

        // Bind selected video & pause, then user says "Good video." -> fills exact draft slot!
        rec.bind_target(10, "Dia.exe", "Niko Omilana - YouTube", "Niko Omilana: Most Popular Video");
        // A cancel phrase must never become the comment text.
        for text in ["Scratch that.", "Batalkan.", "Gak jadi deh"] {
            assert!(!rec.try_fill_pending_draft(&SteerEvent::voice_final(text, 1)), "{text}");
        }
        let u2 = SteerEvent::voice_final("Good video.", 2).in_session(1).in_utterance(2);
        assert!(rec.try_fill_pending_draft(&u2));
        assert_eq!(rec.draft.as_ref().unwrap().text.as_deref(), Some("Good video."));
        assert!(!rec.draft.as_ref().unwrap().authorized_to_send);

        // User says "Wait, pause it." -> holds draft unsent; "What's left?" reports status clearly!
        rec.hold_outgoing_draft();
        rec.record_verification(VerificationState::Verified, "Popular tab selected on Niko Omilana");
        let report = rec.status_report();
        assert!(report.contains("Niko Omilana"));
        assert!(report.contains("Good video."));
        assert!(report.contains("held"));
    }

    #[test]
    fn whatsapp_draft_send_blocks_if_user_switches_chats_or_starts_unrelated_task() {
        let ev = SteerEvent::voice_final("Type 'Who is this?' in this WhatsApp chat.", 8)
            .in_session(2)
            .in_utterance(1);
        let mut rec = TaskRecord::from_utterance(&ev);
        rec.bind_target(50, "Dia.exe", "WhatsApp", "Ahmed");
        assert_eq!(rec.draft.as_ref().unwrap().text.as_deref(), Some("Who is this?"));
        assert!(!rec.draft.as_ref().unwrap().authorized_to_send);

        // Switching chats before "Send." invalidates target binding and refuses to send!
        assert!(matches!(
            rec.authorize_standalone_send(50, Some("Work Group")),
            SendAuthVerdict::TargetInvalidated { .. }
        ));

        // Re-binding on correct chat allows standalone Send cleanly
        rec.bind_target(50, "Dia.exe", "WhatsApp", "Ahmed");
        assert_eq!(
            rec.authorize_standalone_send(50, Some("Ahmed")),
            SendAuthVerdict::Authorized {
                draft_text: "Who is this?".into(),
                target_identity: "Ahmed".into(),
            }
        );

        // New unrelated task NEVER inherits Ahmed or send authorization!
        let unrelated = SteerEvent::voice_final("Open Calculator", 2).in_session(2).in_utterance(2);
        rec.reset_for_unrelated_task(&unrelated);
        assert!(rec.bound_target.is_none());
        assert!(rec.draft.is_none());
    }

    #[test]
    fn tracks_exact_canvas_shape_geometry_edges_and_labels_for_connectors_and_z_order() {
        let ev = SteerEvent::voice_final("Build two boxes OpenAI and Anthropic", 6);
        let mut rec = TaskRecord::from_utterance(&ev);
        rec.record_canvas_drag("Rectangle", 1020, -1330, 1660, -920);
        rec.attach_canvas_label(Some((1120, -1140)), "OpenAI");
        rec.record_canvas_drag("Rectangle", 1850, -1330, 2490, -920);
        rec.attach_canvas_label(Some((1940, -1140)), "Anthropic");
        rec.record_canvas_drag("Ellipse", 850, -1600, 2640, -760);

        let block = rec.to_prompt_block();
        assert!(block.contains("Rectangle \"OpenAI\" [1020,-1330..1660,-920]"));
        assert!(block.contains("R=(1660,-1125)"));
        assert!(block.contains("Rectangle \"Anthropic\" [1850,-1330..2490,-920]"));
        assert!(block.contains("L=(1850,-1125)"));
        assert!(block.contains("Ellipse [850,-1600..2640,-760]"));

        rec.clear_canvas_shapes();
        assert!(!rec.to_prompt_block().contains("RECENT CANVAS SHAPES"));
    }

    fn said(id: u64, text: &str) -> SteerEvent {
        SteerEvent::voice_final(text, text.split_whitespace().count())
            .in_session(5)
            .in_utterance(id)
    }

    #[test]
    fn one_sentence_equal_to_the_goal_is_not_sent_twice() {
        let rec = TaskRecord::from_utterance(&said(1, "Draw a house."));
        assert_eq!(rec.to_prompt_block(), "");
        // A partial that became final is still the same single sentence.
        let part = SteerEvent::voice_partial("Draw a", "Draw a", 2).in_session(5).in_utterance(1);
        let mut rec = TaskRecord::from_utterance(&part);
        rec.remember_words(&said(1, "Draw a house."));
        assert_eq!(rec.to_prompt_block(), "");
    }

    #[test]
    fn every_finished_sentence_is_sent_in_order_without_repeats() {
        let mut rec = TaskRecord::from_utterance(&said(1, "Book a table for four"));
        for (id, text) in [(2, "near the station"), (3, "Near the station."), (4, "actually make it six")] {
            rec.remember_words(&said(id, text));
        }
        let unfinished = SteerEvent::voice_partial("and then", "and then", 2).in_session(5).in_utterance(5);
        rec.remember_words(&unfinished);
        let block = rec.to_prompt_block();
        assert!(block.contains("- Book a table for four\n- near the station\n- actually make it six\n"), "{block}");
        assert!(!block.contains("and then"));
        rec.start_job(&said(6, "Open Calculator"));
        assert_eq!(rec.to_prompt_block(), "");
    }

    #[test]
    fn long_speech_keeps_the_first_two_and_the_newest_sentences() {
        let mut rec = TaskRecord::from_utterance(&said(1, "first wish"));
        rec.remember_words(&said(2, "second wish"));
        for id in 3..40 {
            rec.remember_words(&said(id, &format!("sentence number {id} über große Häuser und Bäume im Garten")));
        }
        let block = rec.to_prompt_block();
        assert!(block.chars().count() <= 1500, "{}", block.chars().count());
        assert!(block.contains("- first wish\n- second wish\n("));
        assert!(block.contains("sentences left out)") && block.contains("sentence number 39 "));
        assert!(!block.contains("sentence number 3 "));

        // One endless sentence with characters longer than a byte must not panic.
        let mut rec = TaskRecord::from_utterance(&said(1, &"дом ".repeat(900)));
        rec.remember_words(&said(2, &"家を描く ".repeat(900)));
        assert!(rec.to_prompt_block().chars().count() <= 1500);
    }

    #[test]
    fn done_and_left_are_short_and_done_can_be_left_out() {
        let mut rec = TaskRecord::from_utterance(&said(1, "Fill in the form"));
        for i in 1..=9 {
            rec.record_effect(i, "click", format!("Clicked field {i} {}", "x".repeat(200)), VerificationState::Executed);
        }
        rec.record_effect(10, "wait", "Waited", VerificationState::Executed);
        rec.unresolved_steps.push("Choose a date".into());
        rec.unresolved_steps.push("y".repeat(400));
        let block = rec.to_prompt_block();
        assert!(block.contains("[DONE]: Clicked field 4 ") && block.contains("Clicked field 9 "));
        assert!(!block.contains("Clicked field 3 ") && !block.contains("Waited"));
        assert!(block.contains("[LEFT]: Choose a date; y"));
        assert!(block.chars().count() < 600, "{}", block.chars().count());
        assert!(!rec.prompt_block(false).contains("[DONE]"));
    }

    #[test]
    fn the_checklist_shows_open_items_with_their_numbers() {
        let list = |items: &[&str]| Some(items.iter().map(|t| t.to_string()).collect::<Vec<_>>());
        let mut rec = TaskRecord::from_utterance(&said(1, "Plan the trip"));
        assert!(rec.apply_checklist(None, &[1]).is_empty(), "nothing to tick yet");
        assert_eq!(rec.apply_checklist(list(&["find a train", "book a hotel", "mail Ana"]), &[1, 9, 0]), vec![1]);
        assert!(rec.prompt_block(false).contains("[LEFT]: 2. book a hotel; 3. mail Ana\n"));
        // A new list keeps what was finished under the same words.
        rec.apply_checklist(list(&["mail Ana", "Find a train"]), &[]);
        assert_eq!(rec.open_items(), vec!["1. mail Ana"]);
        assert_eq!(rec.apply_checklist(None, &[1, 2]), vec![1]);
        assert!(!rec.prompt_block(false).contains("[LEFT]"));
        rec.reopen(&[1]);
        assert_eq!(rec.open_items().len(), 1);

        let long = vec!["word ".repeat(60); 20];
        rec.apply_checklist(Some(long), &[]);
        assert_eq!(rec.todo.len(), TODO_MAX_ITEMS);
        assert!(rec.todo.iter().all(|item| item.text.chars().count() <= TODO_MAX_CHARS));
        rec.start_job(&said(2, "Draw a house"));
        assert!(rec.todo.is_empty());
    }

    #[test]
    fn items_left_over_from_before_do_not_hold_up_another_request() {
        let mut rec = TaskRecord::from_utterance(&said(1, "Show me the features"));
        rec.apply_checklist(Some(vec!["show the VPN".into(), "show the rest".into()]), &[1]);
        rec.set_open_items_aside(true);
        assert!(rec.open_items().is_empty());
        let block = rec.prompt_block(false);
        assert!(block.contains("[SET ASIDE") && block.contains("show the rest") && !block.contains("[LEFT]"), "{block}");
        rec.set_open_items_aside(false);
        assert_eq!(rec.open_items(), vec!["2. show the rest"]);
    }

    #[test]
    fn a_record_saved_without_a_checklist_still_loads() {
        let rec = TaskRecord::from_utterance(&said(1, "Plan the trip"));
        let mut saved = serde_json::to_value(&rec).unwrap();
        saved.as_object_mut().unwrap().remove("todo");
        let loaded: TaskRecord = serde_json::from_value(saved).unwrap();
        assert!(loaded.todo.is_empty() && loaded.goal == "Plan the trip");
    }
}
