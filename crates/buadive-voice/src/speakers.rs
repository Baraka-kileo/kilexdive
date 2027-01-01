//! What the speakers of this computer are playing, on the same clock as the microphone.
use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const RATE: f64 = 16_000.;
/// The recognizer can fall seconds behind the microphone on a slow computer.
const KEPT: usize = 16_000 * 12;
/// 30 ms. Smaller differences between two clocks are not gaps.
const SLACK: i64 = 480;

/// Now, in samples of 16 kHz since the start.
pub(crate) fn now() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    (START.get_or_init(Instant::now).elapsed().as_secs_f64() * RATE) as i64
}

/// Gives each piece of a stream its place in time. Speakers send nothing while nothing plays, so
/// counting samples is not enough, and the time of arrival alone is too uneven.
#[derive(Default)]
pub(crate) struct Placer {
    first: Option<cpal::StreamInstant>,
    zero: i64,
    next: i64,
}

impl Placer {
    pub fn place(&mut self, captured: cpal::StreamInstant, samples: usize) -> i64 {
        let since = match &self.first {
            Some(first) => captured.duration_since(first),
            None => {
                self.first = Some(captured);
                None
            }
        };
        self.at(since, now(), samples)
    }

    /// The same for a stream that knows the time since its first piece.
    #[cfg(windows)]
    pub fn place_since(&mut self, since_first: Option<Duration>, samples: usize) -> i64 {
        self.at(since_first, now(), samples)
    }

    fn at(&mut self, since_first: Option<Duration>, now: i64, samples: usize) -> i64 {
        let arrived = now - samples as i64;
        if self.next == 0 {
            self.zero = arrived;
            self.next = arrived;
        }
        let since = since_first.map(|d| (d.as_secs_f64() * RATE).round() as i64);
        let mut start = since.map_or(self.next, |s| self.zero + s);
        if (start - self.next).abs() <= SLACK {
            start = self.next;
        }
        if arrived + 160 < start {
            // It can't arrive before it was heard, so the first piece was late.
            start = arrived;
            if let Some(since) = since {
                self.zero = arrived - since;
            }
        }
        self.next = start + samples as i64;
        start
    }
}

/// The last seconds of what was played.
#[derive(Default)]
struct Recent {
    device: String,
    start: i64,
    samples: VecDeque<f32>,
    written: Option<Instant>,
}

impl Recent {
    fn end(&self) -> i64 {
        self.start + self.samples.len() as i64
    }

    fn write(&mut self, at: i64, samples: &[f32]) {
        if self.samples.is_empty() || at < self.start || at > self.end() + KEPT as i64 {
            self.samples.clear();
            self.start = at;
        }
        // Fills a gap with silence, or replaces an overlap.
        self.samples.resize((at - self.start) as usize, 0.);
        self.samples.extend(samples);
        let old = self.samples.len().saturating_sub(KEPT);
        self.samples.drain(..old);
        self.start += old as i64;
        self.written = Some(Instant::now());
    }

    fn read(&self, at: i64, len: usize) -> Vec<f32> {
        (at..at + len as i64)
            .map(|i| usize::try_from(i - self.start).ok().and_then(|i| self.samples.get(i)).copied().unwrap_or(0.))
            .collect()
    }

    /// Whether the sound at `end` is still on its way.
    fn waits_for(&self, end: i64) -> bool {
        self.end() < end && self.written.is_some_and(|w| w.elapsed() < Duration::from_millis(40))
    }
}

#[cfg(windows)]
pub(crate) use live::Speakers;

#[cfg(windows)]
mod live {
    use super::Recent;
    use anyhow::{anyhow, Result};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use parking_lot::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    /// Listens to the default speakers until it is dropped. Without speakers it hears silence.
    pub(crate) struct Speakers {
        recent: Arc<Mutex<Recent>>,
        /// Dropping it ends the thread.
        _stop: mpsc::Sender<()>,
    }

    impl Speakers {
        pub fn listen() -> Self {
            let recent = Arc::new(Mutex::new(Recent::default()));
            let (stop, stopped) = mpsc::channel();
            let shared = Arc::clone(&recent);
            if let Err(e) = std::thread::Builder::new().name("buadive-speakers".into()).spawn(move || run(&shared, &stopped)) {
                tracing::warn!("The computer's own sound can't be left out: {e}");
            }
            Self { recent, _stop: stop }
        }

        /// For tests: nothing plays and no device is opened.
        #[cfg(test)]
        pub fn silent() -> Self {
            Self { recent: Arc::default(), _stop: mpsc::channel().0 }
        }

        pub fn device(&self) -> String {
            self.recent.lock().device.clone()
        }

        /// What was played at that time. Waits a few milliseconds if it is just arriving.
        pub fn played(&self, at: i64, len: usize) -> Vec<f32> {
            for _ in 0..5 {
                if !self.recent.lock().waits_for(at + len as i64) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            self.recent.lock().read(at, len)
        }
    }

    fn default_name() -> Option<String> {
        cpal::default_host().default_output_device()?.name().ok()
    }

    fn run(recent: &Arc<Mutex<Recent>>, stopped: &mpsc::Receiver<()>) {
        let mut warned = false;
        loop {
            let opened = open(recent);
            if let Err(e) = &opened
                && !std::mem::replace(&mut warned, true)
            {
                tracing::warn!("The computer's own sound can't be left out of the microphone: {e:#}");
            }
            loop {
                match stopped.recv_timeout(Duration::from_secs(2)) {
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    _ => return,
                }
                match &opened {
                    Ok((_stream, name, broken)) if !broken.load(Ordering::Relaxed) && default_name().as_ref() == Some(name) => {}
                    _ => break,
                }
            }
        }
    }

    fn open(recent: &Arc<Mutex<Recent>>) -> Result<(cpal::Stream, String, Arc<AtomicBool>)> {
        let device = cpal::default_host().default_output_device().ok_or_else(|| anyhow!("no speakers found"))?;
        let name = device.name()?;
        *recent.lock() = Recent { device: name.clone(), ..Default::default() };
        let format = device.default_output_config()?;
        let broken = Arc::new(AtomicBool::new(false));
        let (sound, failed) = (Arc::clone(recent), Arc::clone(&broken));
        // On Windows an input stream on an output device records what it plays.
        let stream = crate::capture::build_resampled_input_stream(
            &device,
            &format.config(),
            format.sample_format(),
            move |at, samples| sound.lock().write(at, &samples),
            move |_| failed.store(true, Ordering::Relaxed),
        )?;
        stream.play()?;
        Ok((stream, name, broken))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_keep_their_place_over_gaps_and_late_arrival() {
        let ms = |ms| Some(Duration::from_millis(ms));
        let mut p = Placer::default();
        assert_eq!(p.at(None, 10_160, 160), 10_000);
        assert_eq!(p.at(ms(10), 10_330, 160), 10_160, "uneven arrival does not matter");
        assert_eq!(p.at(ms(1010), 26_320, 160), 26_160, "a second without sound");
        assert_eq!(p.at(ms(1020), 28_000, 160), 26_320, "a late arrival is not a gap");

        let mut p = Placer::default();
        assert_eq!(p.at(None, 10_960, 160), 10_800, "the first one was late");
        assert_eq!(p.at(ms(10), 10_320, 160), 10_160);
        assert_eq!(p.at(ms(20), 10_480, 160), 10_320);
    }

    #[test]
    fn what_was_played_is_found_by_time() {
        let mut r = Recent::default();
        assert_eq!(r.read(5, 2), [0., 0.]);
        r.write(100, &[1., 2.]);
        r.write(104, &[3.]);
        assert_eq!(r.read(99, 7), [0., 1., 2., 0., 0., 3., 0.]);
        assert!(r.waits_for(106) && !r.waits_for(105));
        r.write(104, &[4., 5.]);
        assert_eq!(r.read(103, 3), [0., 4., 5.]);
        r.write(1_000_000, &[6.]);
        assert_eq!((r.start, r.samples.len()), (1_000_000, 1));
        r.write(1_000_001, &vec![7.; KEPT]);
        assert_eq!((r.start, r.samples.len()), (1_000_001, KEPT));
    }
}
