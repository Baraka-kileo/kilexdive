//! A piece of sound with one channel.
use anyhow::{Context, Result, ensure};

/// Taps of the filter on each side.
const REACH: usize = 12;
/// Quieter than this counts as silence.
const SILENT: f32 = 0.008;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Sound {
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Sound {
    #[cfg(test)]
    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / self.rate.max(1) as f32
    }

    /// Voices put silence of any length around a sentence. This leaves out what is in front, and makes
    /// the pause at the end fit the last sign.
    pub fn trimmed(mut self, text: &str, speed: f32) -> Self {
        let ms = |ms: f32| (self.rate as f32 * ms / 1000.) as usize;
        let Some(first) = self.samples.iter().position(|v| v.abs() > SILENT) else { return self };
        let last = self.samples.iter().rposition(|v| v.abs() > SILENT).unwrap_or(first);
        let pause = match text.trim_end_matches(['"', '\'', ')']).chars().last() {
            Some('.' | '!' | '?') => 260.,
            Some(':' | ';') => 180.,
            _ => 90.,
        };
        let (from, to) = (first.saturating_sub(ms(12.)), (last + ms(40.)).min(self.samples.len()));
        let whole = to - from + ms(pause / speed.max(0.5));
        self.samples.truncate(to);
        self.samples.drain(..from);
        self.samples.resize(whole, 0.);
        self
    }

    /// The same sound for speakers with another rate.
    pub fn at(self, rate: u32) -> Vec<f32> {
        if self.rate == rate || self.rate == 0 || self.samples.is_empty() {
            return self.samples;
        }
        let shared = (1..=self.rate.min(rate)).rev().find(|d| self.rate % d == 0 && rate % d == 0).unwrap_or(1);
        let (up, down) = ((rate / shared) as usize, (self.rate / shared) as usize);
        // Going down, everything above the new limit has to go.
        let limit = (up as f64 / down as f64).min(1.);
        let reach = (REACH as f64 / limit).ceil() as usize;
        let filters: Vec<Vec<f32>> = (0..up).map(|phase| {
            let taps: Vec<f64> = (0..2 * reach).map(|k| {
                let x = k as f64 - (reach - 1) as f64 - phase as f64 / up as f64;
                let window = (std::f64::consts::FRAC_PI_2 * x / reach as f64).cos().max(0.).powi(2);
                let turn = std::f64::consts::PI * x * limit;
                window * if turn.abs() < 1e-9 { 1. } else { turn.sin() / turn }
            }).collect();
            let sum: f64 = taps.iter().sum();
            taps.iter().map(|t| (t / sum) as f32).collect()
        }).collect();
        let mut wide = vec![0f32; reach - 1];
        wide.extend_from_slice(&self.samples);
        wide.resize(wide.len() + reach + 1, 0.);
        (0..self.samples.len() * up / down).map(|n| {
            let at = n * down;
            wide[at / up..].iter().zip(&filters[at % up]).map(|(s, t)| s * t).sum()
        }).collect()
    }

    pub fn to_wav(&self) -> Vec<u8> {
        let size = self.samples.len() as u32 * 2;
        let mut out = Vec::with_capacity(44 + size as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + size).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&[1, 0, 1, 0]);
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&(self.rate * 2).to_le_bytes());
        out.extend_from_slice(&[2, 0, 16, 0]);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&size.to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&((s.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
        }
        out
    }

    /// Reads a WAV file with 16-bit samples. Of several channels it takes the first.
    pub fn from_wav(file: &[u8]) -> Result<Self> {
        ensure!(file.len() > 12 && &file[..4] == b"RIFF" && &file[8..12] == b"WAVE", "not a WAV file");
        let number = |at: usize, len: usize| -> Option<u32> {
            Some(file.get(at..at + len)?.iter().rev().fold(0, |n, b| n << 8 | u32::from(*b)))
        };
        let (mut at, mut format) = (12, None);
        while let Some(size) = number(at + 4, 4) {
            let start = at + 8;
            match &file[at..at + 4] {
                b"fmt " => {
                    let channels = number(start + 2, 2).context("broken WAV file")?;
                    let rate = number(start + 4, 4).context("broken WAV file")?;
                    ensure!(number(start + 14, 2) == Some(16) && channels > 0 && rate > 0, "unknown kind of WAV file");
                    format = Some((channels as usize, rate));
                }
                b"data" => {
                    let (channels, rate) = format.context("broken WAV file")?;
                    let end = start.saturating_add(size as usize).min(file.len());
                    let samples = file[start..end].chunks_exact(2 * channels)
                        .map(|s| f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.).collect();
                    return Ok(Self { rate, samples });
                }
                _ => {}
            }
            at = start.saturating_add(size as usize).saturating_add(size as usize % 2);
        }
        anyhow::bail!("no sound in the WAV file")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize).map(|i| (std::f32::consts::TAU * 440. * i as f32 / rate as f32).sin() * 0.5).collect()
    }

    #[test]
    fn a_wav_file_goes_there_and_back() {
        let sound = Sound { rate: 22_050, samples: vec![0., 0.5, -0.5] };
        let mut file = sound.to_wav();
        assert!(file.len() == 50 && file[40..44] == 6u32.to_le_bytes());
        let back = Sound::from_wav(&file).unwrap();
        assert!(back.rate == 22_050 && back.samples.iter().zip(&sound.samples).all(|(a, b)| (a - b).abs() < 1e-3));
        // Other parts may come before the sound, and a size may be wrong.
        file.splice(36..36, *b"LIST\x03\0\0\0abc\0");
        assert_eq!(Sound::from_wav(&file).unwrap(), back);
        file[52..56].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Sound::from_wav(&file).unwrap(), back);
        assert!(Sound::from_wav(b"RIFF").is_err() && Sound::from_wav(&file[..50]).is_err());
    }

    #[test]
    fn another_rate_sounds_the_same() {
        for (from, to) in [(44_100, 48_000), (16_000, 48_000), (44_100, 16_000)] {
            let out = Sound { rate: from, samples: tone(from, 0.2) }.at(to);
            let want = tone(to, 0.2);
            assert!(out.len().abs_diff(want.len()) < 2);
            let worst = out.iter().zip(&want).skip(200).take(2500).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
            assert!(worst < 0.01, "{from} {to}: {worst}");
        }
    }

    #[test]
    fn silence_in_front_goes_and_the_pause_fits_the_sign() {
        let mut samples = vec![0.; 4800];
        samples.extend(tone(48_000, 0.5));
        samples.extend(vec![0.; 48_000]);
        let long = |text: &str, speed| Sound { rate: 48_000, samples: samples.clone() }.trimmed(text, speed).seconds();
        assert!((0.62..0.67).contains(&long("today,", 1.)), "{}", long("today,", 1.));
        assert!((0.78..0.84).contains(&long("today.", 1.)));
        assert!(long("today.", 1.35) < long("today.", 1.));
        let quiet = Sound { rate: 48_000, samples: vec![0.; 10] };
        assert_eq!(quiet.clone().trimmed("a", 1.), quiet);
    }
}
