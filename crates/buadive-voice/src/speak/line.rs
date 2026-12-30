//! Plays pieces of sound one after the other without a gap, and falls silent within a hundredth of a second.
use super::sound::Sound;
use super::{Plays, HOLD, TURN, platform};
use anyhow::{Context, Result, anyhow, ensure};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// The next piece is handed over when less than this is left, so that a changed text can still be left out.
const AHEAD: f32 = 0.25;
/// What the speakers still play after they took the last sample.
const LATE: Duration = Duration::from_millis(60);

/// Nothing here waits for another thread: the speakers must get their next samples in time, also when the
/// computer has no moment for anybody else.
#[derive(Default)]
struct Shared {
    /// Samples that were handed over and not played yet.
    left: AtomicI64,
    /// Goes up when everything handed over before is not wanted any more.
    round: AtomicU64,
    /// The turn that these sounds belong to.
    turn: AtomicU64,
    broken: AtomicBool,
}

impl Shared {
    fn left(&self) -> usize {
        usize::try_from(self.left.load(Ordering::SeqCst)).unwrap_or(0)
    }

    fn clear(&self) {
        self.round.fetch_add(1, Ordering::SeqCst);
        self.left.store(0, Ordering::SeqCst);
    }
}

/// A round and its samples.
type Part = (u64, Vec<f32>);

/// What the speakers take their samples from.
struct Tape {
    coming: mpsc::Receiver<Part>,
    /// Memory is given back on another thread, since that can take long.
    done: mpsc::Sender<Part>,
    parts: VecDeque<Part>,
    /// The next sample of the first part.
    at: usize,
    round: u64,
    loud: f32,
    step: f32,
}

impl Tape {
    fn next(&mut self) -> Option<f32> {
        while let Some((_, samples)) = self.parts.front() {
            if let Some(sample) = samples.get(self.at) {
                self.at += 1;
                return Some(*sample);
            }
            self.leave();
        }
        None
    }

    fn leave(&mut self) {
        self.at = 0;
        if let Some(part) = self.parts.pop_front() {
            let _ = self.done.send(part);
        }
    }

    /// Fills the next samples. When it is not `on` it fades out in a few milliseconds and then keeps the rest.
    fn fill(&mut self, out: &mut [f32], channels: usize, shared: &Shared, on: bool) {
        self.parts.extend(self.coming.try_iter());
        let round = shared.round.load(Ordering::SeqCst);
        if self.round != round && self.loud <= 0. {
            while self.parts.front().is_some_and(|(of, _)| *of < round) {
                self.leave();
            }
            self.round = round;
        }
        let same = self.round == round;
        let mut taken = 0;
        for frame in out.chunks_mut(channels.max(1)) {
            self.loud = if on && same { (self.loud + self.step).min(1.) } else { (self.loud - self.step).max(0.) };
            let sample = if self.loud > 0. { self.next() } else { None };
            taken += i64::from(sample.is_some());
            let sample = sample.unwrap_or(0.) * self.loud;
            // More than two speakers get it in front only.
            for (i, v) in frame.iter_mut().enumerate() {
                *v = if i < 2 { sample } else { 0. };
            }
        }
        if same && taken > 0 {
            shared.left.fetch_sub(taken, Ordering::SeqCst);
        }
    }
}

/// The speakers, open until it is dropped.
struct Line {
    shared: Arc<Shared>,
    parts: mpsc::Sender<Part>,
    done: mpsc::Receiver<Part>,
    rate: u32,
    _stop: mpsc::Sender<()>,
}

impl Line {
    fn open() -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (stop, stopped) = mpsc::channel::<()>();
        let (tell, told) = mpsc::channel();
        let theirs = Arc::clone(&shared);
        let (parts, coming) = mpsc::channel();
        let (give, done) = mpsc::channel();
        // The stream must stay on the thread that opened it.
        std::thread::Builder::new().name("buadive-loudspeaker".into()).spawn(move || match stream(&theirs, coming, give) {
            Ok((_stream, rate)) => {
                let _ = tell.send(Ok(rate));
                let _ = stopped.recv();
            }
            Err(e) => {
                let _ = tell.send(Err(e));
            }
        })?;
        let rate = told.recv_timeout(Duration::from_secs(2)).context("the speakers do not answer")??;
        Ok(Self { shared, parts, done, rate, _stop: stop })
    }

    fn play(&self, samples: Vec<f32>) {
        while self.done.try_recv().is_ok() {}
        self.shared.left.fetch_add(samples.len() as i64, Ordering::SeqCst);
        let _ = self.parts.send((self.shared.round.load(Ordering::SeqCst), samples));
    }
}

fn stream(shared: &Arc<Shared>, coming: mpsc::Receiver<Part>, done: mpsc::Sender<Part>) -> Result<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_output_device().ok_or_else(|| anyhow!("no speakers found"))?;
    let format = device.default_output_config()?;
    ensure!(format.sample_format() == cpal::SampleFormat::F32, "unknown kind of speakers");
    let (rate, channels) = (format.sample_rate().0, usize::from(format.channels()));
    let (sound, failed) = (Arc::clone(shared), Arc::clone(shared));
    let mut tape = Tape { coming, done, parts: VecDeque::new(), at: 0, round: 0, loud: 0., step: 1. / (rate as f32 * 0.006) };
    let stream = device.build_output_stream(
        &format.config(),
        move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let on = TURN.load(Ordering::SeqCst) == sound.turn.load(Ordering::SeqCst) && !HOLD.load(Ordering::SeqCst);
            tape.fill(out, channels, &sound, on);
        },
        move |_| failed.broken.store(true, Ordering::Relaxed),
        None,
    )?;
    stream.play()?;
    Ok((stream, rate))
}

/// The speakers, or the computer's own player when they can't be used directly.
#[derive(Default)]
pub(super) struct Player {
    line: Option<Line>,
    spare: Option<platform::Voice>,
    last_sound: Option<Instant>,
    /// Until when the spare one plays, about.
    spare_until: Option<Instant>,
}

impl Player {
    pub fn is_open(&self) -> bool {
        self.line.is_some()
    }

    pub fn close(&mut self) {
        self.line = None;
    }

    fn spare(&mut self) -> Result<&mut platform::Voice> {
        if self.spare.is_none() {
            self.spare = Some(platform::Voice::new()?);
        }
        self.spare.as_mut().context("no player")
    }
}

impl Plays for Player {
    fn begin(&mut self, turn: u64) {
        if !platform::PLAYS_SOUND {
            return;
        }
        if self.line.as_ref().is_none_or(|l| l.shared.broken.load(Ordering::Relaxed)) {
            self.line = Line::open().map_err(|e| tracing::warn!("The speakers could not be opened directly: {e:#}")).ok();
        }
        if let Some(line) = &self.line {
            line.shared.clear();
            line.shared.turn.store(turn, Ordering::SeqCst);
        }
    }

    fn has_room(&mut self) -> bool {
        match &self.line {
            // Unplugged: the next sound goes another way.
            Some(line) if line.shared.broken.load(Ordering::Relaxed) => true,
            Some(line) => (line.shared.left() as f32) < line.rate as f32 * AHEAD,
            None => !self.busy(),
        }
    }

    fn play(&mut self, sound: Sound) -> Result<()> {
        if let Some(line) = &self.line
            && !line.shared.broken.load(Ordering::Relaxed)
        {
            let samples = sound.at(line.rate);
            line.play(samples);
            return Ok(());
        }
        self.line = None;
        let long = Duration::from_secs_f32(sound.samples.len() as f32 / sound.rate.max(1) as f32);
        self.spare()?.play(&sound.to_wav())?;
        self.spare_until = Some(Instant::now() + long);
        Ok(())
    }

    fn say(&mut self, text: &str) -> Result<()> {
        self.spare()?.start(text)?;
        self.spare_until = Some(Instant::now() + super::parts::reading_time(text));
        Ok(())
    }

    fn busy(&mut self) -> bool {
        if let Some(line) = &self.line
            && !line.shared.broken.load(Ordering::Relaxed)
            && line.shared.left() > 0
        {
            self.last_sound = Some(Instant::now());
        }
        self.last_sound.is_some_and(|at| at.elapsed() < LATE) || self.spare.as_mut().is_some_and(platform::Voice::busy)
    }

    fn left(&mut self) -> f32 {
        if let Some(line) = &self.line {
            let gone = line.shared.broken.load(Ordering::Relaxed);
            return if gone { 0. } else { line.shared.left() as f32 / line.rate as f32 };
        }
        // It may take longer than expected, and is over when it says so.
        let left = self.spare_until.map_or(0., |end| end.saturating_duration_since(Instant::now()).as_secs_f32());
        if self.busy() { left.max(0.05) } else { 0. }
    }

    fn stop(&mut self) {
        if let Some(line) = &self.line {
            line.shared.clear();
        }
        if let Some(spare) = &mut self.spare {
            spare.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tape() -> (Tape, Shared, mpsc::Sender<Part>, mpsc::Receiver<Part>) {
        let (parts, coming) = mpsc::channel();
        let (done, given_back) = mpsc::channel();
        let tape = Tape { coming, done, parts: VecDeque::new(), at: 0, round: 0, loud: 0., step: 1. / 288. };
        (tape, Shared::default(), parts, given_back)
    }

    #[test]
    fn it_fades_out_keeps_the_rest_and_goes_on() {
        let (mut tape, shared, parts, _back) = tape();
        shared.left.store(4000, Ordering::SeqCst);
        parts.send((0, vec![0.5; 1000])).unwrap();
        parts.send((0, vec![0.5; 3000])).unwrap();
        let mut out = [9f32; 960];
        tape.fill(&mut out, 2, &shared, true);
        assert!(out[0] < 0.01 && out[958] == 0.5 && out[959] == 0.5 && shared.left() == 3520);
        // Six milliseconds later it is silent, and nothing is lost after that.
        tape.fill(&mut out, 2, &shared, false);
        assert!(out[0] > 0.49 && out[2 * 289..].iter().all(|v| *v == 0.));
        let left = shared.left();
        tape.fill(&mut out, 2, &shared, false);
        assert!(shared.left() == left && left >= 3520 - 289);
        // On to the next part without a gap.
        tape.fill(&mut out, 2, &shared, true);
        tape.fill(&mut out, 2, &shared, true);
        assert!(out.iter().all(|v| *v == 0.5));
    }

    #[test]
    fn a_stop_fades_and_leaves_out_the_rest_but_not_what_comes_after_it() {
        let (mut tape, shared, parts, back) = tape();
        parts.send((0, vec![0.5; 4000])).unwrap();
        let mut out = [9f32; 960];
        tape.fill(&mut out, 2, &shared, true);
        shared.clear();
        shared.left.store(1, Ordering::SeqCst);
        parts.send((1, vec![0.25])).unwrap();
        tape.fill(&mut out, 2, &shared, true);
        assert!(out[0] > 0.49 && out[2 * 289..].iter().all(|v| *v == 0.) && shared.left() == 1);
        // Only the two in front, and silence when there is nothing more.
        let mut out = [9f32; 12];
        tape.fill(&mut out, 6, &shared, true);
        assert!(out[0] > 0. && out[0] == out[1] && out[2..].iter().all(|v| *v == 0.) && shared.left() == 0);
        assert_eq!(back.try_iter().count(), 2);
    }
}
