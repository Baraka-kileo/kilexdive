//! Tells the user's voice from what the computer itself is playing, such as a video.
//!
//! The sound sent to the speakers is subtracted from the microphone first. What is left is then
//! compared with how loud the speakers usually still are in each band. Only clearly more than that
//! counts as the user. While nothing plays, or nothing of it reaches the microphone (headphones),
//! the sound passes unchanged.
use std::collections::VecDeque;

pub(crate) const FRAME: usize = 512;
const FFT: usize = 2 * FRAME;
const BINS: usize = FRAME + 1;
/// 10 frames of 32 ms cover the delay of the speakers and the echo of the room.
const PARTS: usize = 10;
const BANDS: usize = 16;
const STEP: f32 = 0.6;

// Every limit below was chosen with simulated rooms and has not been tuned on real sound.
/// Mean square of the speaker signal below which nothing plays.
const SILENT: f32 = 1e-7;
const HISTORY: usize = 96;
const FEWEST: usize = 28;
/// How closely the microphone must follow the speakers to be hearing them, at once or after the wait.
const SURELY_HEARD: f32 = 0.75;
const LIKELY_HEARD: f32 = 0.6;
const NOT_HEARD: f32 = 0.3;
/// How long the first words are held back while it is not known yet whether the microphone hears the
/// speakers. Happens once per device, in frames.
const LONGEST_WAIT: usize = 47;
/// The user must be this much louder than the usual rest of the speakers, in this many bands.
const LOUDER: f32 = 2.5;
const USER_BANDS: usize = 4;
/// Frames that show the user before an utterance counts as theirs.
const USER_FRAMES: usize = 5;
/// Short gaps in the user's voice, in frames: for the end of the sentence, and for the recognizer.
const GAP: usize = 6;
const LONG_GAP: usize = 14;

struct Fft {
    cos: Vec<f32>,
    sin: Vec<f32>,
}

#[derive(Clone)]
struct Spectrum {
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Spectrum {
    fn new() -> Self {
        Self { re: vec![0.; FFT], im: vec![0.; FFT] }
    }

    fn clear(&mut self) {
        self.re.fill(0.);
        self.im.fill(0.);
    }

    /// The other half of the spectrum of a real signal.
    fn mirror(&mut self) {
        for k in 1..FRAME {
            self.re[FFT - k] = self.re[k];
            self.im[FFT - k] = -self.im[k];
        }
        self.im[0] = 0.;
        self.im[FRAME] = 0.;
    }
}

impl Fft {
    fn new() -> Self {
        let angle = |k: usize| std::f64::consts::TAU * k as f64 / FFT as f64;
        Self {
            cos: (0..FRAME).map(|k| angle(k).cos() as f32).collect(),
            sin: (0..FRAME).map(|k| -angle(k).sin() as f32).collect(),
        }
    }

    fn forward(&self, s: &mut Spectrum) {
        self.run(&mut s.re, &mut s.im);
    }

    fn inverse(&self, s: &mut Spectrum) {
        // Swapping the two parts runs it backwards.
        self.run(&mut s.im, &mut s.re);
        for v in s.re.iter_mut().chain(s.im.iter_mut()) {
            *v /= FFT as f32;
        }
    }

    fn run(&self, re: &mut [f32], im: &mut [f32]) {
        let mut j = 0;
        for i in 1..FFT {
            let mut bit = FFT >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j ^= bit;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= FFT {
            let half = len / 2;
            let stride = FFT / len;
            for from in (0..FFT).step_by(len) {
                for k in 0..half {
                    let (c, s) = (self.cos[k * stride], self.sin[k * stride]);
                    let (a, b) = (from + k, from + k + half);
                    let r = re[b] * c - im[b] * s;
                    let i = re[b] * s + im[b] * c;
                    re[b] = re[a] - r;
                    im[b] = im[a] - i;
                    re[a] += r;
                    im[a] += i;
                }
            }
            len *= 2;
        }
    }
}

/// Subtracts the speakers from the microphone with a filter that learns the room. `trial` keeps
/// learning. `used` takes it over only when it is better, so the user's voice can't spoil it.
struct Canceller {
    played: VecDeque<Spectrum>,
    last: Vec<f32>,
    used: Vec<Spectrum>,
    trial: Vec<Spectrum>,
    mic_power: f32,
    used_power: f32,
    trial_power: f32,
    better: usize,
}

fn echo_of(fft: &Fft, filter: &[Spectrum], played: &VecDeque<Spectrum>) -> Spectrum {
    let mut y = Spectrum::new();
    for (w, x) in filter.iter().zip(played) {
        for k in 0..BINS {
            y.re[k] += w.re[k] * x.re[k] - w.im[k] * x.im[k];
            y.im[k] += w.re[k] * x.im[k] + w.im[k] * x.re[k];
        }
    }
    y.mirror();
    fft.inverse(&mut y);
    y
}

impl Canceller {
    fn new() -> Self {
        Self {
            played: (0..PARTS).map(|_| Spectrum::new()).collect(),
            last: vec![0.; FRAME],
            used: vec![Spectrum::new(); PARTS],
            trial: vec![Spectrum::new(); PARTS],
            mic_power: 0.,
            used_power: 0.,
            trial_power: 0.,
            better: 0,
        }
    }

    /// Forgets what was played but keeps what it knows about the room.
    fn pause(&mut self) {
        self.played.iter_mut().for_each(Spectrum::clear);
        self.last.fill(0.);
    }

    fn process(&mut self, fft: &Fft, mic: &[f32], speakers: &[f32]) -> Vec<f32> {
        let mut x = self.played.pop_back().unwrap_or_else(Spectrum::new);
        x.im.fill(0.);
        x.re[..FRAME].copy_from_slice(&self.last);
        x.re[FRAME..].copy_from_slice(speakers);
        self.last.copy_from_slice(speakers);
        fft.forward(&mut x);
        self.played.push_front(x);

        let used = echo_of(fft, &self.used, &self.played);
        let trial = echo_of(fft, &self.trial, &self.played);
        let mut out = vec![0.; FRAME];
        let mut error = Spectrum::new();
        let (mut m, mut u, mut t) = (0f32, 0f32, 0f32);
        for i in 0..FRAME {
            out[i] = mic[i] - used.re[FRAME + i];
            let e = mic[i] - trial.re[FRAME + i];
            error.re[FRAME + i] = e;
            m += mic[i] * mic[i];
            u += out[i] * out[i];
            t += e * e;
        }
        if !(m + u + t).is_finite() {
            *self = Self::new();
            return mic.to_vec();
        }
        self.mic_power = 0.85 * self.mic_power + 0.15 * m;
        self.used_power = 0.85 * self.used_power + 0.15 * u;
        self.trial_power = 0.85 * self.trial_power + 0.15 * t;

        fft.forward(&mut error);
        for k in 0..BINS {
            let power: f32 = self.played.iter().map(|x| x.re[k] * x.re[k] + x.im[k] * x.im[k]).sum();
            let step = STEP / (power + (PARTS * FFT) as f32 * 1e-6);
            error.re[k] *= step;
            error.im[k] *= step;
        }
        for (w, x) in self.trial.iter_mut().zip(&self.played) {
            for k in 0..BINS {
                w.re[k] += x.re[k] * error.re[k] + x.im[k] * error.im[k];
                w.im[k] += x.re[k] * error.im[k] - x.im[k] * error.re[k];
            }
            w.mirror();
            fft.inverse(w);
            w.re[FRAME..].fill(0.);
            w.im.fill(0.);
            fft.forward(w);
        }

        if self.trial_power < self.used_power * 0.8 {
            self.better += 1;
            if self.better >= 3 {
                self.used.clone_from(&self.trial);
                self.used_power = self.trial_power;
                self.better = 0;
            }
        } else {
            self.better = 0;
        }
        if self.trial_power > self.used_power * 4. {
            self.trial.clone_from(&self.used);
            self.trial_power = self.used_power;
        }
        if self.used_power > self.mic_power * 1.3 {
            // The room changed and the filter only adds noise.
            self.used.iter_mut().chain(self.trial.iter_mut()).for_each(Spectrum::clear);
            self.used_power = self.mic_power;
            self.trial_power = self.mic_power;
            return mic.to_vec();
        }
        out
    }
}

type Bands = [f32; BANDS];

struct Past {
    /// Powers of the microphone, of what is left without the speakers, and of the speakers.
    mic: Bands,
    rest: Bands,
    speakers: Bands,
    /// The same as logarithms.
    log_mic: Bands,
    log_rest: Bands,
    log_speakers: Bands,
    /// Only the speakers were heard.
    only_speakers: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    User,
    Speakers,
    /// Not known yet whether the microphone hears the speakers at all.
    Unknown,
}

pub(crate) struct Heard {
    /// The microphone without the speakers.
    pub samples: Vec<f32>,
    pub who: Who,
    /// Something is playing.
    pub playing: bool,
    /// Far enough from the user's words to be left out of what the recognizer hears.
    pub leave_out: bool,
    /// This frame itself shows the user.
    shows_user: bool,
    /// The user is heard over a sound whose echo is known, so there is no doubt.
    pub surely: bool,
}

/// Whose utterance it is so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    User,
    Speakers,
    Unsure,
}

pub(crate) struct EchoGate {
    fft: Fft,
    canceller: Canceller,
    edges: [usize; BANDS + 1],
    devices: (String, String),
    /// Newest first.
    past: VecDeque<Past>,
    noise: VecDeque<Bands>,
    /// Per band, the most that usually remains of the speakers. `None` until the microphone is known
    /// to hear them.
    remains: Option<Bands>,
    ratios: VecDeque<Bands>,
    delay: usize,
    follows: f32,
    not_heard: bool,
    waited: usize,
    silent_for: usize,
    ticks: usize,
    streak: usize,
    open: usize,
    open_for: usize,
    wide_open: usize,
    // The current utterance.
    user_frames: usize,
    unknown_frames: usize,
    over_voice: usize,
}

impl EchoGate {
    pub fn new() -> Self {
        Self {
            fft: Fft::new(),
            canceller: Canceller::new(),
            // 200 Hz to 6 kHz
            edges: std::array::from_fn(|b| {
                (200. * 30f64.powf(b as f64 / BANDS as f64) / 16_000. * FFT as f64).round() as usize
            }),
            devices: Default::default(),
            past: VecDeque::new(),
            noise: VecDeque::new(),
            remains: None,
            ratios: VecDeque::new(),
            delay: 0,
            follows: 0.,
            not_heard: false,
            waited: 0,
            silent_for: usize::MAX / 2,
            ticks: 0,
            streak: 0,
            open: 0,
            open_for: 0,
            wide_open: 0,
            user_frames: 0,
            unknown_frames: 0,
            over_voice: 0,
        }
    }

    /// Somebody talks while the app speaks, so it should wait. One loud echo is not enough, and until it is
    /// known how the speakers sound in this room only words can tell.
    pub fn talks_over(&mut self, heard: &Heard, voiced: bool) -> bool {
        self.over_voice = if voiced && heard.who == Who::User { self.over_voice + 1 } else { 0 };
        heard.surely && self.over_voice >= 3
    }

    /// Another microphone or other speakers have another echo.
    pub fn use_devices(&mut self, microphone: &str, speakers: &str) {
        if speakers.is_empty() || (self.devices.0 == microphone && self.devices.1 == speakers) {
            return;
        }
        // The user may be in the middle of a sentence.
        let utterance = (self.user_frames, self.unknown_frames);
        *self = Self::new();
        (self.user_frames, self.unknown_frames) = utterance;
        self.devices = (microphone.to_owned(), speakers.to_owned());
    }

    /// The microphone starts again after a break. What is known about the room stays.
    pub fn resume(&mut self) {
        self.canceller.pause();
        self.past.clear();
        self.noise.clear();
        self.silent_for = usize::MAX / 2;
        (self.streak, self.open, self.open_for, self.wide_open) = (0, 0, 0, 0);
        self.new_utterance();
    }

    pub fn new_utterance(&mut self) {
        self.user_frames = 0;
        self.unknown_frames = 0;
    }

    /// Counts a frame towards the current utterance.
    pub fn note(&mut self, heard: &Heard, voiced: bool) {
        if !voiced {
            return;
        }
        if !heard.playing {
            self.user_frames = self.user_frames.max(USER_FRAMES);
        } else if heard.who == Who::Unknown {
            self.unknown_frames += 1;
        } else if heard.shows_user {
            self.user_frames += 1 + std::mem::take(&mut self.unknown_frames);
        }
    }

    pub fn verdict(&self) -> Verdict {
        if self.user_frames >= USER_FRAMES {
            Verdict::User
        } else if self.unknown_frames > 0 {
            Verdict::Unsure
        } else {
            Verdict::Speakers
        }
    }

    /// Takes one frame of the microphone and what the speakers played at that time.
    pub fn hear(&mut self, mic: Vec<f32>, speakers: &[f32]) -> Heard {
        let power = speakers.iter().map(|v| v * v).sum::<f32>() / FRAME as f32;
        self.silent_for = if power > SILENT { 0 } else { self.silent_for.saturating_add(1) };
        if mic.len() != FRAME || speakers.len() != FRAME || self.silent_for > PARTS + 4 {
            (self.streak, self.open, self.open_for, self.wide_open) = (0, 0, 0, 0);
            return Heard { samples: mic, who: Who::User, playing: false, leave_out: false, shows_user: true, surely: false };
        }

        let samples = self.canceller.process(&self.fft, &mic, speakers);
        let (mic, rest, speakers) = (self.bands(&mic), self.bands(&samples), self.bands(speakers));
        let log = |bands: &Bands| bands.map(|v| (v + 1e-8).ln());
        self.past.push_front(Past {
            log_mic: log(&mic),
            log_rest: log(&rest),
            log_speakers: log(&speakers),
            mic,
            rest,
            speakers,
            only_speakers: false,
        });
        self.past.truncate(HISTORY + PARTS + 4);
        self.noise.push_front(rest);
        self.noise.truncate(94);
        self.ticks += 1;
        if self.ticks % 4 == 0 {
            self.learn();
        }

        let Some(remains) = self.remains else {
            self.waited += 1;
            let known = self.not_heard || self.waited > LONGEST_WAIT;
            let who = if known { Who::User } else { Who::Unknown };
            return Heard { samples, who, playing: true, leave_out: false, shows_user: known, surely: self.not_heard };
        };

        let played = self.played_with_echo(0);
        // Once the user is talking, less is enough to stay with them.
        let louder = if self.open > 0 && self.user_frames >= USER_FRAMES { LOUDER / 2. } else { LOUDER };
        let (mut bands, mut more) = (0usize, 0f32);
        for b in 0..BANDS {
            let quietest = self.noise.iter().map(|n| n[b]).fold(1f32, f32::min);
            if rest[b] > louder * remains[b] * played[b] + 6. * quietest + 1e-9 {
                bands += 1;
                more += rest[b];
            }
        }
        let shows_user = bands >= USER_BANDS && more > 0.3 * rest.iter().sum::<f32>();
        self.streak = if shows_user { self.streak + 1 } else { 0 };
        let needed = if self.open > 0 { 1 } else { 2 };
        if self.streak >= needed {
            self.open = GAP;
        } else {
            self.open = self.open.saturating_sub(1);
        }
        self.open_for = if self.open > 0 { self.open_for + 1 } else { 0 };
        if self.open_for > 32 && self.follows > 0.7 {
            // It still follows the speakers after a second: they were turned up.
            (self.open, self.streak, self.open_for, self.wide_open) = (0, 0, 0, 0);
            self.recall(32);
        }
        let open = self.open > 0;
        self.wide_open = if open { LONG_GAP } else { self.wide_open.saturating_sub(1) };
        self.past[0].only_speakers = !open;
        if !open || self.follows > 0.7 {
            self.ratios.push_front(ratio(&rest, &played));
            self.ratios.truncate(64);
        }
        Heard {
            samples,
            who: if open { Who::User } else { Who::Speakers },
            playing: true,
            leave_out: self.wide_open == 0,
            shows_user: shows_user && open,
            surely: shows_user && open,
        }
    }

    fn bands(&self, samples: &[f32]) -> Bands {
        let mut s = Spectrum::new();
        s.re[..FRAME].copy_from_slice(samples);
        self.fft.forward(&mut s);
        std::array::from_fn(|b| {
            let power: f32 = (self.edges[b]..self.edges[b + 1]).map(|k| s.re[k] * s.re[k] + s.im[k] * s.im[k]).sum();
            power / (FFT * FRAME) as f32
        })
    }

    /// What the speakers played `ago` frames ago, as late and as long as the microphone hears it.
    fn played_with_echo(&self, ago: usize) -> Bands {
        let mut out = [0f32; BANDS];
        let at = ago + self.delay;
        let mut fades = 1f32;
        for (i, from) in [at.checked_sub(1), Some(at), Some(at + 1), Some(at + 2), Some(at + 3)].into_iter().enumerate() {
            if let Some(past) = from.and_then(|t| self.past.get(t)) {
                for b in 0..BANDS {
                    out[b] = out[b].max(past.speakers[b] * fades);
                }
            }
            if i > 0 {
                fades *= 0.55;
            }
        }
        // Small speakers distort, which puts some sound into bands that were not played.
        let all: f32 = out.iter().sum();
        out.map(|v| v + 0.03 * all)
    }

    /// How closely loudness follows the speakers, from about 0 to 1. `None` if there is too little sound.
    fn likeness(&self, of: impl Fn(&Past) -> &Bands, delay: usize, span: usize, only_speakers: bool) -> Option<f32> {
        let frames: Vec<(&Bands, &Bands)> = self
            .past
            .iter()
            .take(span)
            .zip(self.past.iter().skip(delay))
            .filter(|(now, _)| !only_speakers || now.only_speakers)
            .map(|(now, then)| (&then.log_speakers, of(now)))
            .collect();
        if frames.len() < FEWEST {
            return None;
        }
        let n = frames.len() as f32;
        let (mut sum, mut used) = (0f32, 0usize);
        // The lowest band is mostly hum.
        for b in 1..BANDS {
            let (mx, my) = frames.iter().fold((0f32, 0f32), |(x, y), f| (x + f.0[b] / n, y + f.1[b] / n));
            let (mut xx, mut yy, mut xy) = (0f32, 0f32, 0f32);
            for f in &frames {
                let (x, y) = (f.0[b] - mx, f.1[b] - my);
                xx += x * x / n;
                yy += y * y / n;
                xy += x * y / n;
            }
            if xx < 0.5 {
                continue;
            }
            used += 1;
            if yy > 0.05 {
                sum += xy / (xx * yy).sqrt();
            }
        }
        (used >= 6).then(|| sum / used as f32)
    }

    fn learn(&mut self) {
        let active = self.past.iter().filter(|p| p.speakers.iter().sum::<f32>() > 1e-6).count();
        if self.remains.is_none() {
            if active < FEWEST {
                return;
            }
            let (mut best, mut delay) = (0f32, 0usize);
            for d in 0..PARTS {
                let like = self.likeness(|p| &p.log_mic, d, HISTORY, false).unwrap_or(0.);
                if like > best {
                    (best, delay) = (like, d);
                }
            }
            if best > SURELY_HEARD || (best > LIKELY_HEARD && self.waited > LONGEST_WAIT) {
                // Less than sure may be the user talking at the same time.
                if best <= SURELY_HEARD {
                    self.user_frames += self.unknown_frames;
                }
                self.unknown_frames = 0;
                self.delay = delay;
                self.remains = Some([0.; BANDS]);
                self.recall(64);
            } else {
                self.not_heard = active > 45 && best < NOT_HEARD;
            }
            return;
        }
        self.follows = self.likeness(|p| &p.log_rest, self.delay, 40, false).unwrap_or(0.);
        if active >= 40 && self.likeness(|p| &p.log_mic, self.delay, HISTORY, true).is_some_and(|l| l < 0.2) {
            // The microphone does not hear them any more, as with headphones or no volume.
            self.remains = None;
            self.not_heard = true;
            return;
        }
        self.set_remains();
    }

    /// Learns what remains of the speakers from the last frames.
    fn recall(&mut self, frames: usize) {
        let frames = frames.min(self.past.len().saturating_sub(self.delay + 4));
        self.ratios = (0..frames).map(|t| ratio(&self.past[t].rest, &self.played_with_echo(t))).collect();
        self.set_remains();
    }

    fn set_remains(&mut self) {
        let Some(mut remains) = self.remains else { return };
        for (b, remain) in remains.iter_mut().enumerate() {
            let mut seen: Vec<f32> = self.ratios.iter().map(|r| r[b]).filter(|r| *r >= 0.).collect();
            if seen.len() >= 8 {
                seen.sort_by(f32::total_cmp);
                *remain = seen[seen.len() * 9 / 10];
            }
        }
        self.remains = Some(remains);
    }
}

/// Negative where the speakers were silent.
fn ratio(rest: &Bands, played: &Bands) -> Bands {
    std::array::from_fn(|b| if played[b] > 1e-7 { rest[b] / played[b] } else { -1. })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    const SECONDS: usize = 12;

    struct Rng(u32);

    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            f64::from(self.0) / 4_294_967_296.
        }
    }

    /// Syllables with their own pitch and formants, some of them hissing, and pauses.
    fn voice(seed: u32, seconds: f64, pitch: f64) -> Vec<f32> {
        let mut r = Rng(seed);
        let mut out = vec![0f32; (seconds * 16_000.) as usize];
        let (mut i, mut phase) = (0, 0f64);
        while i < out.len() {
            let len = 1600 + (r.next() * 3200.) as usize;
            let gap = if r.next() < 0.3 { 800 + (r.next() * 3200.) as usize } else { 0 };
            let formants = [300. + r.next() * 600., 900. + r.next() * 1500., 2500. + r.next() * 2000.];
            let hiss = r.next() < 0.3;
            let loud = 0.3 + 0.7 * r.next();
            let p = pitch * (0.85 + 0.3 * r.next());
            for k in 0..len {
                if i >= out.len() {
                    break;
                }
                phase += p / 16_000.;
                let mut v = 0f64;
                if hiss {
                    v = (r.next() - 0.5) * 1.5;
                } else {
                    for h in 1..=30i32 {
                        let hz = f64::from(h) * p;
                        let g: f64 = formants.iter().map(|f| 1. / (1. + ((hz - f) / 150.).powi(2))).sum();
                        v += g * (TAU * f64::from(h) * phase).sin();
                    }
                }
                out[i] = (v * (PI * k as f64 / len as f64).sin() * loud * 0.1) as f32;
                i += 1;
            }
            i += gap;
        }
        out
    }

    /// The same sound as the microphone hears it: later, quieter and with echoes.
    fn in_the_room(sound: &[f32], delay: usize, level: f32, seed: u32) -> Vec<f32> {
        let mut r = Rng(seed);
        let mut echoes = vec![(delay, 1f32)];
        for i in 1..60 {
            echoes.push((delay + i * 37, ((r.next() - 0.5) * 0.9 * 0.93f64.powi(i as i32)) as f32));
        }
        let mut out = vec![0f32; sound.len()];
        for (late, gain) in echoes {
            for i in late..sound.len() {
                out[i] += sound[i - late] * gain * level;
            }
        }
        out
    }

    fn add(to: &mut [f32], sound: &[f32], at: usize, level: f32) {
        for (t, s) in to[at..].iter_mut().zip(sound) {
            *t += s * level;
        }
    }

    fn silence() -> Vec<f32> {
        vec![0.; SECONDS * 16_000]
    }

    /// Runs it like the microphone loop and returns the kept utterances as start and end in seconds.
    fn kept(mut mic: Vec<f32>, speakers: &[f32]) -> Vec<(f32, f32)> {
        let mut r = Rng(9);
        mic.iter_mut().for_each(|m| *m += ((r.next() - 0.5) * 0.002) as f32);
        let mut gate = EchoGate::new();
        let (mut from, mut quiet, mut out) = (None, 0, Vec::new());
        for (k, (m, s)) in mic.chunks_exact(FRAME).zip(speakers.chunks_exact(FRAME)).enumerate() {
            let heard = gate.hear(m.to_vec(), s);
            let rms = (heard.samples.iter().map(|v| v * v).sum::<f32>() / FRAME as f32).sqrt();
            let voiced = rms > 0.0025 && heard.who != Who::Speakers;
            if from.is_none() && voiced {
                from = Some(k);
                quiet = 0;
                gate.new_utterance();
            }
            if let Some(start) = from {
                gate.note(&heard, voiced);
                quiet = if voiced { 0 } else { quiet + 1 };
                if quiet >= 16 {
                    if gate.verdict() != Verdict::Speakers {
                        out.push((start as f32 * 0.032, k as f32 * 0.032));
                    }
                    from = None;
                    gate.new_utterance();
                }
            }
        }
        out
    }

    #[test]
    fn a_video_from_the_speakers_is_ignored() {
        for seed in [13, 14] {
            let film = voice(seed, SECONDS as f64, 110.);
            let kept = kept(in_the_room(&film, 700, 0.5, 5), &film);
            assert!(kept.is_empty(), "{seed}: {kept:?}");
        }
    }

    #[test]
    fn a_late_and_quiet_copy_of_the_video_is_ignored() {
        for seed in [13, 14] {
            let film = voice(seed, SECONDS as f64, 110.);
            let kept = kept(in_the_room(&film, 3200, 0.12, 6), &film);
            assert!(kept.is_empty(), "{seed}: {kept:?}");
        }
    }

    #[test]
    fn the_user_alone_is_kept_and_unchanged() {
        let me = voice(113, 2.5, 190.);
        let mut mic = silence();
        add(&mut mic, &me, 64_000, 1.);
        assert_eq!(kept(mic, &silence()).len(), 1);

        let mut gate = EchoGate::new();
        let heard = gate.hear(me[..FRAME].to_vec(), &[0.; FRAME]);
        assert_eq!(heard.samples, me[..FRAME]);
        assert!(heard.who == Who::User && !heard.playing && !heard.leave_out);
        gate.note(&heard, true);
        assert_eq!(gate.verdict(), Verdict::User, "no wait while nothing plays");
    }

    #[test]
    fn the_user_is_kept_when_the_video_is_only_in_headphones() {
        let film = voice(13, SECONDS as f64, 110.);
        let mut mic = silence();
        add(&mut mic, &voice(113, 2.5, 190.), 64_000, 1.);
        assert_eq!(kept(mic, &film).len(), 1);
    }

    #[test]
    fn the_user_talking_over_the_video_is_kept() {
        for seed in [13, 14] {
            let film = voice(seed, SECONDS as f64, 110.);
            let mut mic = in_the_room(&film, 700, 0.5, 5);
            add(&mut mic, &voice(seed + 100, 2.5, 190.), 96_000, 0.6);
            let kept = kept(mic, &film);
            assert_eq!(kept.len(), 1, "{seed}: {kept:?}");
            assert!((5.9..6.6).contains(&kept[0].0) && kept[0].1 > 8., "{seed}: {kept:?}");
        }
    }

    #[test]
    fn only_the_user_makes_the_voice_wait() {
        let first = |mic: Vec<f32>, speakers: &[f32]| {
            let mut gate = EchoGate::new();
            mic.chunks_exact(FRAME).zip(speakers.chunks_exact(FRAME)).position(|(m, s)| {
                let heard = gate.hear(m.to_vec(), s);
                let rms = (heard.samples.iter().map(|v| v * v).sum::<f32>() / FRAME as f32).sqrt();
                gate.talks_over(&heard, rms > 0.0025)
            }).map(|frame| frame as f32 * 0.032)
        };
        for seed in [13, 14] {
            let own = voice(seed, SECONDS as f64, 110.);
            let mut mic = in_the_room(&own, 700, 0.5, 5);
            assert_eq!(first(mic.clone(), &own), None, "{seed}: it hears itself");
            add(&mut mic, &voice(seed + 100, 2.5, 190.), 96_000, 0.6);
            let at = first(mic, &own);
            assert!(at.is_some_and(|at| (5.9..6.8).contains(&at)), "{seed}: {at:?}");
        }
    }

    #[test]
    fn the_transform_goes_there_and_back() {
        let fft = Fft::new();
        let mut s = Spectrum::new();
        for (i, v) in s.re.iter_mut().enumerate() {
            *v = (TAU * 8. * i as f64 / FFT as f64).cos() as f32;
        }
        let before = s.re.clone();
        fft.forward(&mut s);
        assert!((s.re[8] - FRAME as f32).abs() < 0.1 && s.re[9].abs() < 0.1);
        fft.inverse(&mut s);
        assert!(s.re.iter().zip(&before).all(|(a, b)| (a - b).abs() < 1e-4));
    }
}
