//! Plays pieces of sound one after the other without a gap, and falls silent within a hundredth of a second.
use super::sound::Sound;
use super::{Plays, HOLD, TURN, platform};
use anyhow::{Context, Result, anyhow, ensure};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// The next piece is handed over when less than this is left, so that a changed text can still be left out.
const AHEAD: f32 = 0.25;
/// What the speakers still play after they took the last sample.
const LATE: Duration = Duration::from_millis(60);

#[derive(Default)]
struct Shared {
    queue: Mutex<VecDeque<f32>>,
    /// The turn that these sounds belong to.
    turn: AtomicU64,
    broken: AtomicBool,
}

/// The speakers, open until it is dropped.
struct Line {
    shared: Arc<Shared>,
    rate: u32,
    _stop: mpsc::Sender<()>,
}

impl Line {
    fn open() -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (stop, stopped) = mpsc::channel::<()>();
        let (tell, told) = mpsc::channel();
        let theirs = Arc::clone(&shared);
        // The stream must stay on the thread that opened it.
        std::thread::Builder::new().name("buadive-loudspeaker".into()).spawn(move || match stream(&theirs) {
            Ok((_stream, rate)) => {
                let _ = tell.send(Ok(rate));
                let _ = stopped.recv();
            }
            Err(e) => {
                let _ = tell.send(Err(e));
            }
        })?;
        let rate = told.recv_timeout(Duration::from_secs(2)).context("the speakers do not answer")??;
        Ok(Self { shared, rate, _stop: stop })
    }
}

fn stream(shared: &Arc<Shared>) -> Result<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_output_device().ok_or_else(|| anyhow!("no speakers found"))?;
    let format = device.default_output_config()?;
    ensure!(format.sample_format() == cpal::SampleFormat::F32, "unknown kind of speakers");
    let (rate, channels) = (format.sample_rate().0, usize::from(format.channels()));
    let (sound, failed) = (Arc::clone(shared), Arc::clone(shared));
    let step = 1. / (rate as f32 * 0.006);
    let mut loud = 0f32;
    let stream = device.build_output_stream(
        &format.config(),
        move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let on = TURN.load(Ordering::SeqCst) == sound.turn.load(Ordering::SeqCst) && !HOLD.load(Ordering::SeqCst);
            fill(out, channels, &mut sound.queue.lock(), &mut loud, on, step);
        },
        move |_| failed.broken.store(true, Ordering::Relaxed),
        None,
    )?;
    stream.play()?;
    Ok((stream, rate))
}

/// Takes the next samples. When it is not `on` it fades out in a few milliseconds and then keeps the rest.
fn fill(out: &mut [f32], channels: usize, queue: &mut VecDeque<f32>, loud: &mut f32, on: bool, step: f32) {
    for frame in out.chunks_mut(channels.max(1)) {
        *loud = if on { (*loud + step).min(1.) } else { (*loud - step).max(0.) };
        let sample = if *loud > 0. { queue.pop_front().unwrap_or(0.) * *loud } else { 0. };
        // More than two speakers get it in front only.
        for (i, v) in frame.iter_mut().enumerate() {
            *v = if i < 2 { sample } else { 0. };
        }
    }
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
            line.shared.queue.lock().clear();
            line.shared.turn.store(turn, Ordering::SeqCst);
        }
    }

    fn has_room(&mut self) -> bool {
        match &self.line {
            // Unplugged: the next sound goes another way.
            Some(line) if line.shared.broken.load(Ordering::Relaxed) => true,
            Some(line) => (line.shared.queue.lock().len() as f32) < line.rate as f32 * AHEAD,
            None => !self.busy(),
        }
    }

    fn play(&mut self, sound: Sound) -> Result<()> {
        if let Some(line) = &self.line
            && !line.shared.broken.load(Ordering::Relaxed)
        {
            let samples = sound.at(line.rate);
            line.shared.queue.lock().extend(samples);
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
            && !line.shared.queue.lock().is_empty()
        {
            self.last_sound = Some(Instant::now());
        }
        self.last_sound.is_some_and(|at| at.elapsed() < LATE) || self.spare.as_mut().is_some_and(platform::Voice::busy)
    }

    fn left(&mut self) -> f32 {
        if let Some(line) = &self.line {
            let gone = line.shared.broken.load(Ordering::Relaxed);
            return if gone { 0. } else { line.shared.queue.lock().len() as f32 / line.rate as f32 };
        }
        // It may take longer than expected, and is over when it says so.
        let left = self.spare_until.map_or(0., |end| end.saturating_duration_since(Instant::now()).as_secs_f32());
        if self.busy() { left.max(0.05) } else { 0. }
    }

    fn stop(&mut self) {
        if let Some(line) = &self.line {
            line.shared.queue.lock().clear();
        }
        if let Some(spare) = &mut self.spare {
            spare.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_fades_out_keeps_the_rest_and_goes_on() {
        let mut queue: VecDeque<f32> = vec![0.5; 4000].into();
        let (mut loud, step) = (0., 1. / 288.);
        let mut out = [9f32; 960];
        fill(&mut out, 2, &mut queue, &mut loud, true, step);
        assert!(out[0] < 0.01 && out[958] == 0.5 && out[959] == 0.5 && queue.len() == 3520);
        // Six milliseconds later it is silent, and nothing is lost after that.
        fill(&mut out, 2, &mut queue, &mut loud, false, step);
        assert!(out[0] > 0.49 && out[2 * 288..].iter().all(|v| *v == 0.));
        let left = queue.len();
        fill(&mut out, 2, &mut queue, &mut loud, false, step);
        assert!(queue.len() == left && left >= 3520 - 288);
        fill(&mut out, 2, &mut queue, &mut loud, true, step);
        assert_eq!(out[958], 0.5);
        // Only the two in front, and silence when there is nothing more.
        queue.truncate(1);
        let mut out = [9f32; 12];
        fill(&mut out, 6, &mut queue, &mut loud, true, step);
        assert!(out[..2] == [0.5, 0.5] && out[2..].iter().all(|v| *v == 0.));
    }
}
