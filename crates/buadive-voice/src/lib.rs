#[cfg(target_os = "linux")]
pub mod audience;
pub mod capture;
pub mod corrector;
#[cfg(target_os = "macos")]
mod echo;
#[cfg_attr(not(windows), allow(dead_code))]
mod echo_gate;
mod ending;
pub mod ffi;
#[cfg(windows)]
pub mod raw_mic;
pub mod resampler;
pub mod ring;
pub mod silero;
pub mod speak;
pub mod speaker;
pub mod speech_out;
#[cfg_attr(not(windows), allow(dead_code))]
mod speakers;
mod playback;
pub use playback::play_speech;
pub mod steerer;
mod tiny_asr;
pub mod vad;

pub use capture::{is_talk, list_input_devices, probe_microphone, VoiceEngine, VoiceUiState};
pub use corrector::{ContextSpeechCorrector, CorrectionContext, CorrectionOutcome};
#[cfg(target_os = "macos")]
pub use echo::{microphone_access, show_microphone_modes};
pub use ffi::TranscribeEngine;
pub use resampler::Resampler16k;
pub use ring::{AudioRingBuffer, TimestampedFrame};
pub use silero::{SileroVad, VadEngine};
pub use speak::{
    end_draft, get_ready, get_ready_when, is_speaking, other_voice_begins, other_voice_ends, play_sample, set_natural_voice, set_speaking_rate, speak, speak_draft,
    speak_reply, stop_speaking, Engine, Flow, NaturalSetup, NaturalVoice,
};
pub use speaker::{extract_voice_embedding, SpeakerProfile, SpeakerVerdict, SpeakerVerifier};
pub use speech_out::SpeechFeedbackGuard;
pub use steerer::{
    classify_dormant_wake, classify_speech_signal, DormantWakeDecision, FinalizedSpeech,
    IncrementalWordSteerer, SteerDecision,
};
pub use vad::SimpleVad;

pub use steerer::next_session;
