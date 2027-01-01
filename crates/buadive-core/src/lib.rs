pub mod activity;
pub mod app_command;
pub mod app_notes;
pub mod config;
pub mod heard;
pub mod indonesian;
pub mod kept;
pub mod later;
pub mod memory;
pub mod network;
pub mod paths;
pub mod arabic;
pub mod russian;
pub mod shortcuts;
pub mod steer;
pub mod trace;

pub use app_command::AppCommand;
pub use app_notes::{sanitize_note_line, AppNoteEntry, AppNotesStore};
pub use config::{
    QuickBrain,
    default_excluded_apps, find_moonshine_medium, is_excluded_app, moonshine_medium_installed,
    AppConfig, ByokConfig, HotkeyConfig, ProviderKind, ReasoningEffort, SpeechModel,
    VoiceConfig, VoiceFeedbackMode,
};
pub use later::Later;
pub use memory::{MemoryHit, MemoryStore, RecentVisit};
pub use network::{
    detect_quota_or_rate_limit, diagnose_provider_error, diagnose_slow_turn, FailureDiagnosis,
    NetworkMonitor, NetworkSnapshot, NetworkStatus,
};
pub use steer::{ControlPriority, SteerEvent, SteerSignal, SteerSource, SteeringHub};
pub use trace::{
    LatencyStats, RunMetrics, RunTrace, TraceEvent, TraceEventKind, TraceStore, VerificationState,
};

pub use uuid::Uuid;

/// The English phrase the local matchers know for a Russian, Arabic or Indonesian one.
pub fn to_english(raw: &str) -> Option<String> {
    russian::interpret(raw)
        .or_else(|| arabic::interpret(raw))
        .or_else(|| indonesian::command(raw).map(Into::into))
}
