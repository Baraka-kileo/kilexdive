//! Makes the sounds, on a thread of its own so that a stop is never late. Loads the natural voice once,
//! ahead of time, and keeps short samples of every voice for Settings.
use super::natural::NaturalVoice;
use super::sound::Sound;
use super::{Coming, NATURAL, NaturalSetup, Piece, TURN, pace, platform, speaking_rate};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

pub(super) const SAMPLE: &str = "Hey! This is how I sound now.";
const VOICES: [&str; 10] = ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"];
/// After the start of the app other things come first.
const SOON: Duration = Duration::from_secs(3);
/// Between two samples, so that they never keep the processor busy for long.
const BREATH: Duration = Duration::from_millis(400);
/// After this long without a word the voice is let go, if memory is short.
const KEPT: Duration = Duration::from_secs(600);

pub(super) enum Ask {
    /// The voice should be ready, or is not needed any more.
    Ready(bool),
    Words(u64, String, mpsc::Sender<Sound>),
    Sample(u64, String, mpsc::Sender<Sound>),
}

/// The quicker voice says the rest of this turn, so the natural one leaves it out.
static SPARED: AtomicU64 = AtomicU64::new(0);

/// The voice that came with the computer, on a thread of its own because the natural one may be busy with a
/// piece that nobody waits for any more.
fn spare(text: &str, out: mpsc::Sender<Sound>) {
    static SPARE: OnceLock<mpsc::Sender<(String, mpsc::Sender<Sound>)>> = OnceLock::new();
    let spare = SPARE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, mpsc::Sender<Sound>)>();
        let started = std::thread::Builder::new().name("buadive-quick-voice".into()).spawn(move || {
            let mut basic = None;
            for (text, out) in rx {
                if let Some(sound) = basic_sound(&mut basic, &text) {
                    let _ = out.send(sound);
                }
            }
        });
        if let Err(e) = started {
            tracing::warn!("The quicker voice could not start: {e}");
        }
        tx
    });
    let _ = spare.send((text.to_owned(), out));
}

/// The quicker voice took over in this turn, so it stays.
pub(super) fn is_spared(turn: u64) -> bool {
    SPARED.load(Ordering::SeqCst) == turn
}

fn basic_sound(basic: &mut Option<platform::Basic>, text: &str) -> Option<Sound> {
    if !platform::PLAYS_SOUND {
        return None;
    }
    if basic.is_none() {
        *basic = platform::Basic::new().map_err(|e| tracing::warn!("No voice for spoken answers: {e:#}")).ok();
    }
    match basic.as_mut()?.sound(text, speaking_rate()) {
        Ok(sound) => Some(sound.trimmed(text, speaking_rate())),
        Err(e) => {
            tracing::warn!("Could not say an answer: {e:#}");
            None
        }
    }
}

type Idle = Box<dyn Fn() -> bool + Send>;
static IDLE: Mutex<Option<Idle>> = Mutex::new(None);

pub(super) fn set_idle(idle: Idle) {
    *IDLE.lock() = Some(idle);
}

fn idle() -> bool {
    IDLE.lock().as_ref().is_some_and(|idle| idle()) && !super::is_speaking()
}

pub(super) fn ask(what: Ask) {
    static MAKER: OnceLock<mpsc::Sender<Ask>> = OnceLock::new();
    let maker = MAKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        if let Err(e) = std::thread::Builder::new().name("buadive-voice-maker".into()).spawn(move || Maker::default().run(&rx)) {
            tracing::warn!("The voice could not start: {e}");
        }
        tx
    });
    let _ = maker.send(what);
}

pub(super) fn order(turn: u64, piece: &Piece) -> Coming {
    let (tx, rx) = mpsc::channel();
    match piece {
        Piece::Words(text) => ask(Ask::Words(turn, text.clone(), tx)),
        Piece::Quick(text) => {
            SPARED.store(turn, Ordering::SeqCst);
            spare(text, tx);
        }
        Piece::Sample(voice) => match kept_sample(voice) {
            Some(sound) => {
                let _ = tx.send(sound);
            }
            None => ask(Ask::Sample(turn, voice.clone(), tx)),
        },
        _ => {}
    }
    rx
}

fn sample_file(setup: &NaturalSetup, voice: &str) -> PathBuf {
    setup.folder.join("samples").join(format!("{voice}-{:.0}.wav", speaking_rate() * 100.))
}

fn kept_sample(voice: &str) -> Option<Sound> {
    let file = sample_file(NATURAL.lock().as_ref()?, voice);
    Sound::from_wav(&std::fs::read(file).ok()?).ok()
}

#[derive(Default)]
struct Maker {
    natural: Option<NaturalVoice>,
    /// This one could not be loaded, so it is not tried for every answer.
    failed: Option<NaturalSetup>,
    basic: Option<platform::Basic>,
    load: bool,
    samples: bool,
}

impl Maker {
    fn run(mut self, asked: &mpsc::Receiver<Ask>) {
        let mut wanted = false;
        let mut wait = SOON;
        loop {
            match asked.recv_timeout(if self.load || self.samples { wait } else { KEPT }) {
                Ok(Ask::Ready(on)) => {
                    wanted = on;
                    self.failed = None;
                    (self.load, self.samples) = (on, on);
                    wait = SOON;
                }
                Ok(Ask::Words(turn, text, out)) => {
                    if TURN.load(Ordering::SeqCst) == turn && !is_spared(turn)
                        && let Some(sound) = self.words(&text)
                    {
                        let _ = out.send(sound);
                    }
                }
                Ok(Ask::Sample(turn, voice, out)) => {
                    if TURN.load(Ordering::SeqCst) == turn
                        && let Some(sound) = self.sample(&voice)
                    {
                        let _ = out.send(sound);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) if self.load || self.samples => {
                    wait = SOON;
                    if idle() {
                        platform::low_priority(true);
                        self.get_ready();
                        platform::low_priority(false);
                        wait = BREATH;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !wanted || platform::memory_is_short() {
                        self.natural = None;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// One small step: loads the voice, or makes one sample.
    fn get_ready(&mut self) {
        let setup = NATURAL.lock().clone().filter(|s| !s.voice.is_empty() && s.beside_runtime.is_file());
        let Some(setup) = setup else {
            (self.load, self.samples) = (false, false);
            if self.basic.is_none() {
                let _ = self.basic("Ready.");
            }
            return;
        };
        if std::mem::take(&mut self.load) {
            if self.natural.is_none() {
                // The first words of a new voice take longer, so nobody hears them.
                let _ = self.natural(&setup, &setup.voice.clone()).map(|v| v.sound("I am ready now.", 1.));
                // Its first words take long too, and it is needed when there is no time. It takes 10 MB.
                spare("Ready.", mpsc::channel().0);
            }
            return;
        }
        let missing = VOICES.into_iter().find(|voice| !sample_file(&setup, voice).is_file());
        let made = missing.is_some_and(|voice| self.make_sample(&setup, voice).is_ok());
        if !made {
            self.samples = false;
        }
        if missing.is_none() {
            forget_other_speeds(&setup);
        }
    }

    fn natural(&mut self, setup: &NaturalSetup, voice: &str) -> Result<&mut NaturalVoice> {
        anyhow::ensure!(self.failed.as_ref() != Some(setup), "it could not be loaded before");
        if !self.natural.as_ref().is_some_and(|now| now.is_in(&setup.folder)) {
            self.natural = None;
            match NaturalVoice::load(&setup.folder, voice, &setup.beside_runtime) {
                Ok(now) => self.natural = Some(now),
                Err(e) => {
                    tracing::warn!("The natural voice could not start: {e:#}");
                    self.failed = Some(setup.clone());
                    return Err(e);
                }
            }
        }
        let now = self.natural.as_mut().context("no voice")?;
        now.use_voice(voice)?;
        Ok(now)
    }

    fn words(&mut self, text: &str) -> Option<Sound> {
        let setup = NATURAL.lock().clone().filter(|s| platform::PLAYS_SOUND && !s.voice.is_empty());
        if let Some(setup) = setup {
            let made = self.natural(&setup, &setup.voice.clone()).and_then(|v| {
                let since = Instant::now();
                let sound = v.sound(text, speaking_rate())?;
                pace::learn(since.elapsed().as_secs_f32(), sound.seconds());
                Ok(sound)
            });
            match made {
                Ok(sound) => return Some(sound.trimmed(text, speaking_rate())),
                Err(e) => tracing::debug!("The natural voice could not say an answer: {e:#}"),
            }
        }
        // Without the natural voice the usual one still answers.
        self.basic(text)
    }

    fn basic(&mut self, text: &str) -> Option<Sound> {
        basic_sound(&mut self.basic, text)
    }

    fn sample(&mut self, voice: &str) -> Option<Sound> {
        let setup = NATURAL.lock().clone().filter(|_| platform::PLAYS_SOUND && !voice.is_empty());
        match setup.map(|setup| self.make_sample(&setup, voice)) {
            Some(Ok(sound)) => Some(sound),
            _ => self.basic(SAMPLE),
        }
    }

    /// Makes it, and keeps it for the next time.
    fn make_sample(&mut self, setup: &NaturalSetup, voice: &str) -> Result<Sound> {
        let file = sample_file(setup, voice);
        let speed = speaking_rate();
        let sound = self.natural(setup, voice)?.sound(SAMPLE, speed)?.trimmed(SAMPLE, speed);
        let part = file.with_extension("part");
        let kept = std::fs::create_dir_all(setup.folder.join("samples"))
            .and_then(|()| std::fs::write(&part, sound.to_wav())).and_then(|()| std::fs::rename(&part, &file));
        if let Err(e) = kept {
            tracing::debug!("The sample of a voice could not be kept: {e}");
            self.samples = false;
        }
        Ok(sound)
    }
}

/// Samples at a speed that is not used any more only take space.
fn forget_other_speeds(setup: &NaturalSetup) {
    let ending = format!("-{:.0}.wav", speaking_rate() * 100.);
    for file in std::fs::read_dir(setup.folder.join("samples")).into_iter().flatten().flatten() {
        if !file.file_name().to_string_lossy().ends_with(&ending) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

#[test]
fn a_kept_sample_plays_without_the_voice_being_loaded() {
    let folder = std::env::temp_dir().join("buadive-kept-sample-test");
    let setup = NaturalSetup { folder: folder.clone(), voice: "F4".into(), beside_runtime: folder.join("none") };
    std::fs::create_dir_all(folder.join("samples")).unwrap();
    let sound = Sound { rate: 44_100, samples: vec![0.25; 100] };
    std::fs::write(sample_file(&setup, "M2"), sound.to_wav()).unwrap();
    std::fs::write(folder.join("samples").join("M2-90.wav"), sound.to_wav()).unwrap();
    *NATURAL.lock() = Some(setup.clone());
    assert!(kept_sample("M2").is_some_and(|s| s.samples.len() == 100) && kept_sample("M3").is_none());
    let coming = order(1, &Piece::Sample("M2".into()));
    assert_eq!(coming.try_recv().unwrap().samples.len(), 100);
    forget_other_speeds(&setup);
    assert!(!folder.join("samples").join("M2-90.wav").exists() && kept_sample("M2").is_some());
    *NATURAL.lock() = None;
    let _ = std::fs::remove_dir_all(folder);
}
