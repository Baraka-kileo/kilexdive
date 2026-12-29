//! A natural voice that runs on this computer: Supertonic 3 (code MIT, model OpenRAIL-M), downloaded
//! by the user in Settings. The steps follow Supertone's own Rust example.
use crate::silero::ensure_ort_env;
use anyhow::{Result, anyhow, ensure};
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;

const RATE: usize = 44_100;
/// Samples that one step of the model stands for, and the numbers it uses for each.
const FRAME: usize = 512 * 6;
const DEPTH: usize = 24 * 6;
/// More steps sound cleaner and take longer.
const STEPS: usize = 6;
/// The model's own usual speed, and ours.
const USUAL: (f32, f32) = (1.05, 1.12);

struct Style {
    shape: [usize; 3],
    data: Vec<f32>,
}

impl Style {
    fn read(all: &serde_json::Value, name: &str) -> Result<Self> {
        fn flat(value: &serde_json::Value, out: &mut Vec<f32>) {
            match value {
                serde_json::Value::Array(all) => all.iter().for_each(|v| flat(v, out)),
                other => out.extend(other.as_f64().map(|n| n as f32)),
            }
        }
        let part = &all[name];
        let dims: Vec<usize> = part["dims"].as_array().into_iter().flatten().filter_map(|d| d.as_u64()).map(|d| d as usize).collect();
        let shape: [usize; 3] = dims.try_into().map_err(|_| anyhow!("unknown voice file"))?;
        let mut data = Vec::new();
        flat(&part["data"], &mut data);
        ensure!(data.len() == shape.iter().product::<usize>(), "broken voice file");
        Ok(Self { shape, data })
    }

    fn tensor(&self) -> Result<Tensor<f32>> {
        Ok(Tensor::from_array((self.shape, self.data.clone()))?)
    }
}

pub struct NaturalVoice {
    lengths: Session,
    words: Session,
    sound: Session,
    wave: Session,
    letters: Vec<i64>,
    tone: Style,
    pace: Style,
}

impl NaturalVoice {
    /// `folder` holds the downloaded files, `voice` is "F1" to "F5" or "M1" to "M5". The runtime lies
    /// beside `beside_runtime`.
    pub fn load(folder: &Path, voice: &str, beside_runtime: &Path) -> Result<Self> {
        let env = ensure_ort_env(beside_runtime)?;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(2, 6);
        let open = |name: &str| -> Result<Session> {
            Session::builder(&env).map_err(|e| anyhow!("Session::builder: {e}"))?
                .with_intra_threads(threads).map_err(|e| anyhow!("with_intra_threads: {e}"))?
                .commit_from_file(folder.join(name)).map_err(|e| anyhow!("{name}: {e}"))
        };
        let style: serde_json::Value = serde_json::from_slice(&std::fs::read(folder.join(format!("{voice}.json")))?)?;
        Ok(Self {
            lengths: open("duration_predictor.onnx")?,
            words: open("text_encoder.onnx")?,
            sound: open("vector_estimator.onnx")?,
            wave: open("vocoder.onnx")?,
            letters: serde_json::from_slice(&std::fs::read(folder.join("unicode_indexer.json"))?)?,
            tone: Style::read(&style, "style_ttl")?,
            pace: Style::read(&style, "style_dp")?,
        })
    }

    /// One sentence as a WAV file. `rate` is the speed from Settings.
    pub fn say(&mut self, text: &str, rate: f32) -> Result<Vec<u8>> {
        let ids: Vec<i64> = prepared(text).chars()
            .map(|c| self.letters.get(c as usize).copied().unwrap_or(-1))
            .filter(|id| *id >= 0)
            .collect();
        ensure!(ids.len() > 9, "nothing to say");
        let count = ids.len();
        let ids = || Tensor::from_array(([1usize, count], ids.clone()));
        let mask = || Tensor::from_array(([1usize, 1, count], vec![1f32; count]));

        let seconds = {
            let out = self.lengths.run(ort::inputs![
                "text_ids" => ids()?, "style_dp" => self.pace.tensor()?, "text_mask" => mask()?,
            ])?;
            let (_, seconds) = out[0].try_extract_tensor::<f32>()?;
            seconds.first().copied().unwrap_or(0.) / (rate / USUAL.1 * USUAL.0)
        };
        ensure!(seconds.is_finite() && (0.05..60.).contains(&seconds), "unusable length {seconds}");
        let samples = (seconds * RATE as f32) as usize;
        let frames = samples.div_ceil(FRAME);

        let (shape, meaning) = {
            let out = self.words.run(ort::inputs![
                "text_ids" => ids()?, "style_ttl" => self.tone.tensor()?, "text_mask" => mask()?,
            ])?;
            let (shape, meaning) = out[0].try_extract_tensor::<f32>()?;
            (shape.iter().map(|d| *d as usize).collect::<Vec<_>>(), meaning.to_vec())
        };
        let mut latent = noise(DEPTH * frames);
        for step in 0..STEPS {
            let out = self.sound.run(ort::inputs![
                "noisy_latent" => Tensor::from_array(([1usize, DEPTH, frames], latent.clone()))?,
                "text_emb" => Tensor::from_array((shape.clone(), meaning.clone()))?,
                "style_ttl" => self.tone.tensor()?,
                "latent_mask" => Tensor::from_array(([1usize, 1, frames], vec![1f32; frames]))?,
                "text_mask" => mask()?,
                "current_step" => Tensor::from_array(([1usize], vec![step as f32]))?,
                "total_step" => Tensor::from_array(([1usize], vec![STEPS as f32]))?,
            ])?;
            latent = out[0].try_extract_tensor::<f32>()?.1.to_vec();
        }
        let out = self.wave.run(ort::inputs![
            "latent" => Tensor::from_array(([1usize, DEPTH, frames], latent))?,
        ])?;
        let (_, wave) = out[0].try_extract_tensor::<f32>()?;
        Ok(wav(&wave[..samples.min(wave.len())]))
    }
}

/// Cleans the text the way the model was taught, and marks it as English.
fn prepared(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '–' | '—' | '‑' => out.push('-'),
            '“' | '”' => out.push('"'),
            '‘' | '’' | '´' | '`' => out.push('\''),
            '_' | '[' | ']' | '|' | '/' | '#' | '→' | '←' | '<' | '>' | '\\' => out.push(' '),
            '@' => out.push_str(" at "),
            '&' => out.push_str(" and "),
            _ => match "àáâãäåèéêëìíîïòóôõöùúûüçñ".chars().position(|a| a == c) {
                // The model knows accents as a letter followed by a sign.
                Some(at) => {
                    let base = "aaaaaaeeeeiiiiooooouuuucn".as_bytes()[at] as char;
                    let sign = "\u{300}\u{301}\u{302}\u{303}\u{308}\u{30a}\u{300}\u{301}\u{302}\u{308}\u{300}\u{301}\u{302}\u{308}\u{300}\u{301}\u{302}\u{303}\u{308}\u{300}\u{301}\u{302}\u{308}\u{327}\u{303}"
                        .chars().nth(at);
                    out.push(base);
                    out.extend(sign);
                }
                None => out.push(c),
            },
        }
    }
    let mut out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for sign in [",", ".", "!", "?", ";", ":"] {
        out = out.replace(&format!(" {sign}"), sign);
    }
    if !out.ends_with(['.', '!', '?', ';', ':', ',', '\'', '"', ')']) {
        out.push('.');
    }
    format!("<en>{out}</en>")
}

/// Sentences, so that the first one can be heard while the next is made.
pub(super) fn sentences(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match all.last_mut() {
            // A very short one ("Done.") sounds better together with the next.
            Some(now) if !(now.ends_with(['.', '!', '?']) && now.len() > 12) => {
                now.push(' ');
                now.push_str(word);
            }
            _ => all.push(word.to_owned()),
        }
    }
    all
}

/// The same noise every time, so that a sentence always sounds the same.
fn noise(count: usize) -> Vec<f32> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut unit = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
    };
    (0..count).map(|_| ((-2. * unit().ln()).sqrt() * (std::f64::consts::TAU * unit()).cos()) as f32).collect()
}

fn wav(samples: &[f32]) -> Vec<u8> {
    let size = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + size as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&[1, 0, 1, 0]);
    out.extend_from_slice(&(RATE as u32).to_le_bytes());
    out.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    out.extend_from_slice(&[2, 0, 16, 0]);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_prepared_the_way_the_model_expects() {
        assert_eq!(prepared("Ready – shall I send it ?"), "<en>Ready - shall I send it?</en>");
        assert_eq!(prepared("YouTube is open"), "<en>YouTube is open.</en>");
        assert_eq!(prepared("Café"), "<en>Cafe\u{301}.</en>");
        assert_eq!(sentences("Done. YouTube is open. Shall I play it?"), ["Done. YouTube is open.", "Shall I play it?"]);
        assert!(sentences(" ").is_empty());
    }

    #[test]
    fn noise_is_even_and_a_wav_has_its_size() {
        let n = noise(20_000);
        let mean = n.iter().sum::<f32>() / n.len() as f32;
        let spread = n.iter().map(|v| v * v).sum::<f32>() / n.len() as f32;
        assert!(mean.abs() < 0.03 && (spread - 1.).abs() < 0.05, "{mean} {spread}");
        let file = wav(&[0., 1., -1.]);
        assert!(file.len() == 50 && file[40..44] == 6u32.to_le_bytes());
    }
}
