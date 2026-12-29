//! Speaking part after part, and knowing which part is spoken now.
pub(crate) use buadive_voice::speak::{part_ended, say_part, spoken_part};

/// Silence, also for the parts that wait.
pub(crate) fn stop() {
    buadive_voice::stop_speaking();
}
