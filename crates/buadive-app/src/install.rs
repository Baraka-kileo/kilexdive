//! Per-user, pinned voice pack. Download to staging and verify before publishing.
use anyhow::{Context, Result, ensure};
use buadive_core::{SpeechModel, VoiceConfig, paths::{ONNX_LIB, TRANSCRIBE_LIB}};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

type PinnedFile = (&'static str, &'static str, u64, &'static str);
#[cfg(windows)]
const SPEECH: PinnedFile = ("speech.whl", "https://files.pythonhosted.org/packages/c1/f5/ec28c26e2b922bf108620beff7526b222820f6ed9608ab3216de38f7cb8f/transcribe_cpp_native-0.6.0-py3-none-win_amd64.whl", 18283895, "962831b15077339d2b2fbf3a70d8ade163e67941577f5ffbee3797e5a7d20d4f");
#[cfg(windows)]
const ONNX: PinnedFile = ("runtime.whl", "https://files.pythonhosted.org/packages/a9/3e/27039badc39a1b01628b6b40b1ff1bf4a886e6dfb2f311c483606b7c86f7/onnxruntime-1.32.0-cp312-cp312-win_amd64.whl", 16698767, "efe7456952c243a05a53d5b8732953625144642c2f3989094277f6217f0c0c40");
#[cfg(target_os = "macos")]
const SPEECH: PinnedFile = ("speech.whl", "https://files.pythonhosted.org/packages/83/61/045b4540cae41707f09c71b584cf2dfcca9662b874f48fe8ce8a082fba6d/transcribe_cpp_native-0.6.0-py3-none-macosx_11_0_arm64.whl", 2838179, "cd55e62b8f164acb44d2a097c1b45ae919d37d819f2b6d86150b08bef44595f8");
#[cfg(target_os = "macos")]
const ONNX: PinnedFile = ("runtime.whl", "https://files.pythonhosted.org/packages/6f/a4/480cd367bc135dd9951c89d461cc6af6be9302cd2ce91e231f6cb0e7ee1b/onnxruntime-1.32.0-cp312-cp312-macosx_14_0_arm64.whl", 22519308, "d52510bbbcc880c13b826f7d75cdf33ac5cf0bb864d960000fc29ce73f0cb83e");
const RUNTIME: [PinnedFile; 3] = [
    SPEECH,
    ONNX,
    ("silero_vad.onnx", "https://raw.githubusercontent.com/snakers4/silero-vad/v6.3/src/silero_vad/data/silero_vad.onnx", 2204103, "f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31"),
];

fn model_file(model: SpeechModel) -> PinnedFile {
    match model {
        SpeechModel::Cohere2Nano => (
            model.file_name(),
            "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q4_K_M.gguf",
            334728224,
            "96685bb54510d43e6cd7c729d02931a232466721cc4de3cec5d5d4f3438bcf81",
        ),
        SpeechModel::Moonshine => (model.file_name(), "https://huggingface.co/handy-computer/moonshine-streaming-medium-gguf/resolve/56302cde2ae162d1357a833d91775bcd06e91e1b/moonshine-streaming-medium-Q8_0.gguf", 295793568, "f7c9564249b508f6012927ec4f9e536087da53a7047f858ca9975bea5f75299e"),
        SpeechModel::GigaAm => (model.file_name(), "https://huggingface.co/handy-computer/gigaam-v4-e2e-rnnt-gguf/resolve/442d9ac7b0e71f6db48ad8021600a51bf48509c8/gigaam-v4-e2e-rnnt-Q8_0.gguf", 255076352, "debd6179b9948beba5c60c0944285e577f732610dd50dee1233884e4b46e3e29"),
        SpeechModel::Qwen3Asr => (model.file_name(), "https://huggingface.co/handy-computer/Qwen3-ASR-0.6B-gguf/resolve/7e7c69a577fa2725dfedbe34b5e999336e30a19b/Qwen3-ASR-0.6B-Q4_K_M.gguf", 589560480, "5b58f32a58ffa2c8783e0b0963485623e286e6272d953dfc9e28bc3447dee0c0"),
    }
}

/// Download size in MiB, with or without the speech runtime.
pub fn download_mb(model: SpeechModel, runtime_ready: bool) -> u64 {
    let runtime = if runtime_ready { 0 } else { RUNTIME.iter().map(|f| f.2).sum() };
    (model_file(model).2 + runtime) >> 20
}

/// Supertonic 3, a natural voice that runs without a graphics card. Its licence is downloaded with it.
const NATURAL_VOICE: [PinnedFile; 16] = [
    ("vector_estimator.onnx", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/onnx/vector_estimator.onnx", 256534781, "883ac868ea0275ef0e991524dc64f16b3c0376efd7c320af6b53f5b780d7c61c"),
    ("vocoder.onnx", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/onnx/vocoder.onnx", 101424195, "085de76dd8e8d5836d6ca66826601f615939218f90e519f70ee8a36ed2a4c4ba"),
    ("text_encoder.onnx", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/onnx/text_encoder.onnx", 36416150, "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff"),
    ("duration_predictor.onnx", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/onnx/duration_predictor.onnx", 3700147, "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db"),
    ("unicode_indexer.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/onnx/unicode_indexer.json", 277676, "9bf7346e43883a81f8645c81224f786d43c5b57f3641f6e7671a7d6c493cb24f"),
    ("LICENSE", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/LICENSE", 15007, "0d944a9110fed9a9602d60e0423a272903e7bd21ab060490774efc77c2275e9f"),
    ("F1.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/F1.json", 292046, "bbdec6ee00231c2c742ad05483df5334cab3b52fda3ba38e6a07059c4563dbc2"),
    ("F2.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/F2.json", 292423, "7c722c6a72707b1a77f035d67f0d1351ba187738e06f7683e8c72b1df3477fc6"),
    ("F3.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/F3.json", 290794, "12f6ef2573baa2defa1128069cb59f203e3ab67c92af77b42df8a0e3a2f7c6ab"),
    ("F4.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/F4.json", 291808, "c2fa764c1225a76dfc3e2c73e8aa4f70d9ee48793860eb34c295fff01c2e032b"),
    ("F5.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/F5.json", 291479, "45966e73316415626cf41a7d1c6f3b4c70dbc1ba2bee5c1978ef0ce33244fc8d"),
    ("M1.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/M1.json", 291748, "e35604687f5d23694b8e91593a93eec0e4eca6c0b02bb8ed69139ab2ea6b0a5b"),
    ("M2.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/M2.json", 292055, "b76cbf62bac707c710cf0ae5aba5e31eea1a6339a9734bfae33ab98499534a50"),
    ("M3.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/M3.json", 290198, "ea1ac35ccb91b0d7ecad533a2fbd0eec10c91513d8951e3b25fbba99954e159b"),
    ("M4.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/M4.json", 291522, "ca8eefad4fcd989c9379032ff3e50738adc547eeb5e221b82593a6d7b3bac303"),
    ("M5.json", "https://huggingface.co/Supertone/supertonic-3/resolve/3cadd1ee6394adea1bd021217a0e650ede09a323/voice_styles/M5.json", 291469, "dd22b92740314321f8ae11c5e87f8dd60d060f15dd3a632b5adf77f471f77af2"),
];

pub fn natural_voice_mb() -> u64 {
    NATURAL_VOICE.iter().map(|f| f.2).sum::<u64>() >> 20
}

fn natural_voice_root() -> Result<PathBuf> {
    Ok(buadive_core::paths::local_data_root().context("Missing local application folder")?
        .join("BUADive-Computer").join("natural-voice-3"))
}

/// Where the natural voice is, if all of it is there.
pub fn natural_voice_folder() -> Option<PathBuf> {
    let dir = natural_voice_root().ok()?;
    NATURAL_VOICE.iter()
        .all(|(name, _, size, _)| std::fs::metadata(dir.join(name)).is_ok_and(|m| m.len() == *size))
        .then_some(dir)
}

pub async fn download_natural_voice(progress: impl FnMut(u8)) -> Result<()> {
    download_natural_voice_to(&natural_voice_root()?, progress).await
}

async fn download_natural_voice_to(dir: &Path, mut progress: impl FnMut(u8)) -> Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    let client = reqwest::Client::builder().https_only(true)
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(45)).build()?;
    let total = NATURAL_VOICE.iter().map(|f| f.2).sum::<u64>();
    let mut before = 0;
    let mut percent = 0;
    for file in NATURAL_VOICE {
        // A download that was broken off goes on with the files that are still missing.
        if tokio::fs::metadata(dir.join(file.0)).await.is_ok_and(|m| m.len() == file.2) {
            before += file.2;
            continue;
        }
        fetch(&client, dir, file, |count| {
            let now = ((before + count) * 100 / total) as u8;
            if now != percent {
                progress(now);
                percent = now;
            }
        }).await?;
        before += file.2;
    }
    Ok(())
}

/// Downloads one file, checks it and only then gives it its name.
async fn fetch(client: &reqwest::Client, dir: &Path, (name, url, size, hash): PinnedFile, mut received: impl FnMut(u64)) -> Result<PathBuf> {
    let stage = dir.join(format!("{name}.part"));
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut file = tokio::fs::File::create(&stage).await?;
    let mut digest = Sha256::new();
    let mut count = 0;
    while let Some(bytes) = response.chunk().await? {
        count += bytes.len() as u64;
        ensure!(count <= size, "Unexpected size for {name}");
        digest.update(&bytes);
        file.write_all(&bytes).await?;
        received(count);
    }
    file.flush().await?;
    drop(file);
    ensure!(count == size && format!("{:x}", digest.finalize()) == hash, "Could not verify {name}. Retry the download.");
    let dest = dir.join(name);
    tokio::fs::rename(stage, &dest).await?;
    Ok(dest)
}

/// Makes a sample of every voice and says how long it took.
#[tokio::test]
#[ignore = "Downloads the natural voice (383 MB)"]
async fn natural_voice_samples() -> Result<()> {
    let dir = std::env::temp_dir().join("buadive-natural-voice-test");
    download_natural_voice_to(&dir, |_| {}).await?;
    let client = reqwest::Client::new();
    let runtime = fetch(&client, &dir, ONNX, |_| {}).await?;
    unpack(&runtime, &dir)?;
    let out = PathBuf::from(std::env::var("BUADIVE_PREVIEW_DIR")?);
    let short = "Done. YouTube is open.";
    let long = "Hey! I found three videos about Kilimanjaro. Should I play the newest one?";
    for voice in ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"] {
        let since = std::time::Instant::now();
        let mut natural = buadive_voice::NaturalVoice::load(&dir, voice, &dir.join("LICENSE"))?;
        let loaded = since.elapsed();
        for (name, text) in [("short", short), ("long", long)] {
            let since = std::time::Instant::now();
            let wav = natural.say(text, 1.12)?;
            let took = since.elapsed();
            let seconds = (wav.len() - 44) as f32 / 88_200.;
            println!("{voice} {name}: load {loaded:?}, made {seconds:.2} s of sound in {took:?}");
            assert!((0.8..12.).contains(&seconds));
            // Not silent, and not a constant loud noise.
            let loud = wav[44..].chunks_exact(2).map(|s| f64::from(i16::from_le_bytes([s[0], s[1]])).powi(2)).sum::<f64>();
            let level = (loud / ((wav.len() - 44) / 2) as f64).sqrt();
            assert!((300. ..12_000.).contains(&level), "{voice} {level}");
            std::fs::write(out.join(format!("voice-{voice}-{name}.wav")), wav)?;
        }
    }
    Ok(())
}

/// The time to the first sound, the old way and the new way, with different use of the processor.
#[cfg(windows)]
#[tokio::test]
#[ignore = "Downloads the natural voice (383 MB)"]
async fn natural_voice_speed() -> Result<()> {
    use buadive_voice::{Engine, Flow, NaturalVoice};
    use std::time::Instant;
    /// Words a model writes in a second.
    const WRITES: f64 = 30.;
    const RATE: f32 = 1.35;
    let dir = std::env::temp_dir().join("buadive-natural-voice-test");
    download_natural_voice_to(&dir, |_| {}).await?;
    // The other test may be using it already.
    if !dir.join(ONNX_LIB).is_file() {
        unpack(&fetch(&reqwest::Client::new(), &dir, ONNX, |_| {}).await?, &dir)?;
    }
    let runtime = dir.join("LICENSE");
    let answers = [
        "The shop closes at nine.",
        "The last train to the coast leaves at half past nine, from platform four this evening.",
        "The museum is open today, and the last visitors go in at five in the afternoon. Tickets cost twelve euros, or eight for students with a card. On Mondays it is closed, but the garden behind it can be visited every day for free. The bus stops in front of the door, and the walk from the station takes about fifteen minutes in good weather.",
    ];
    let cores = std::thread::available_parallelism()?.get();
    println!("{cores} logical processors");
    let usual = Engine::usual();
    let quiet = Engine { spin: false, ..usual };
    let settings = [
        ("as before", Engine { spin: true, fine: false, ..usual }),
        ("no spinning", Engine { fine: false, ..quiet }),
        ("no spinning, fine", Engine { fine: true, ..quiet }),
        ("no spinning, fine, more threads", Engine { threads: cores.min(6), fine: true, ..quiet }),
        ("spinning, more threads", Engine { threads: cores.min(6), spin: true, fine: false }),
    ];
    let seconds = |wav: &[u8]| (wav.len() - 44) as f64 / 88_200.;
    for (name, engine) in settings {
        let since = Instant::now();
        let mut voice = NaturalVoice::load_with(&dir, "F1", &runtime, engine)?;
        let load = since.elapsed().as_secs_f64();
        let since = Instant::now();
        voice.say("I am ready now.", 1.)?;
        let first = since.elapsed().as_secs_f64();
        let since = Instant::now();
        voice.use_voice("F4")?;
        println!("{name} ({engine:?}): load {load:.2} s, first words ever {first:.2} s, change of voice {:?}", since.elapsed());
        for text in answers {
            let words = text.split_whitespace().count();
            // The old way: the whole answer is written, then the first sentence is made.
            let sentence = text.split_inclusive(". ").next().unwrap_or(text).trim();
            let mut make = |text: &str| -> Result<(f64, f64, f64)> {
                let mut all = Vec::new();
                let mut long = 0.;
                let busy = processor_seconds();
                for _ in 0..5 {
                    let since = Instant::now();
                    long = seconds(&voice.say(text, RATE)?);
                    all.push(since.elapsed().as_secs_f64());
                }
                let busy = (processor_seconds() - busy) / 5.;
                all.sort_by(f64::total_cmp);
                Ok((all[2], long, busy))
            };
            let (old, _, _) = make(sentence)?;
            let written = words as f64 / WRITES;
            // The new way: pieces of the answer while it is written.
            let mut flow = Flow::default();
            let (mut free, mut ends, mut heard, mut gaps, mut work, mut sound) = (0f64, 0f64, None, 0f64, 0f64, 0f64);
            let mut shown = Vec::new();
            for n in 1..=words + 1 {
                let whole = n > words;
                let so_far = if whole { text.to_owned() } else { text.split_whitespace().take(n).collect::<Vec<_>>().join(" ") + " " };
                for piece in flow.more(&so_far, whole).context("the text only grows")? {
                    let (took, long, busy) = make(&piece)?;
                    let at = (n.min(words) as f64 / WRITES).max(free) + took;
                    free = at;
                    if heard.is_some() { gaps += (at - ends).max(0.) }
                    heard.get_or_insert(at);
                    ends = ends.max(at) + long;
                    work += busy;
                    sound += long;
                    shown.push(piece.split_whitespace().count());
                }
            }
            println!("  {words} words: before {:.2} s ({:.2} s when not loaded), now {:.2} s, waiting between pieces {gaps:.2} s, pieces of {shown:?} words, {:.0}% of one core while speaking",
                written + old, written + load + first + old, heard.unwrap_or(0.), work / sound * 100.);
        }
    }
    Ok(())
}

/// How long all processors together worked for this program.
#[cfg(all(test, windows))]
fn processor_seconds() -> f64 {
    use windows::Win32::{Foundation::FILETIME, System::Threading::{GetCurrentProcess, GetProcessTimes}};
    let mut t = [FILETIME::default(); 4];
    let [made, ended, kernel, user] = &mut t;
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), made, ended, kernel, user) };
    [t[2], t[3]].iter().map(|t| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7).sum()
}

#[cfg(windows)]
const REQUIRED: [&str; 4] = [TRANSCRIBE_LIB, ONNX_LIB, "ggml.dll", "ggml-cpu-x64.dll"];
#[cfg(target_os = "macos")]
const REQUIRED: [&str; 6] = [TRANSCRIBE_LIB, ONNX_LIB, "libggml.dylib", "libggml-base.dylib", "libggml-cpu.dylib", "libggml-metal.dylib"];

pub fn folder() -> Result<PathBuf> {
    Ok(buadive_core::paths::local_data_root().context("Missing local application folder")?
        .join("BUADive-Computer").join("voice-0.6"))
}

pub fn models_folder() -> Result<PathBuf> {
    Ok(buadive_core::paths::local_data_root().context("Missing local application folder")?
        .join("BUADive-Computer").join("models"))
}

pub fn configure(cfg: &mut VoiceConfig, dir: &Path, model: SpeechModel) {
    cfg.enabled = true;
    cfg.transcribe_dll_path = dir.join(TRANSCRIBE_LIB).to_string_lossy().into_owned();
    cfg.stt_model_path = dir.join(model.file_name()).to_string_lossy().into_owned();
    cfg.vad_model_path = dir.join("silero_vad.onnx").to_string_lossy().into_owned();
}

/// Fast one-click download of just the pinned speech model
/// when transcribe.cpp and Silero VAD are already available on this machine.
pub async fn download_model(model: SpeechModel, mut progress: impl FnMut(u8)) -> Result<PathBuf> {
    let dir = models_folder()?;
    tokio::fs::create_dir_all(&dir).await?;
    let (name, url, size, hash) = model_file(model);
    let stage = dir.join(format!("{name}.part"));
    let dest = dir.join(name);

    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(45))
        .build()?;
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut file = tokio::fs::File::create(&stage).await?;
    let mut digest = Sha256::new();
    let mut count = 0u64;
    let mut percent = 0u8;
    while let Some(bytes) = response.chunk().await? {
        count += bytes.len() as u64;
        ensure!(count <= size, "Unexpected size for {name}");
        digest.update(&bytes);
        file.write_all(&bytes).await?;
        let current = ((count * 100) / size) as u8;
        if current != percent {
            progress(current);
            percent = current;
        }
    }
    file.flush().await?;
    drop(file);
    ensure!(
        count == size && format!("{:x}", digest.finalize()) == hash,
        "Could not verify {name}. Retry the download."
    );
    tokio::fs::rename(stage, &dest).await?;
    Ok(dest)
}

#[cfg(windows)]
fn library_name(name: &str) -> Option<&str> {
    (name == ONNX_LIB || name == TRANSCRIBE_LIB
        || (name.starts_with("ggml") && name.ends_with(".dll"))).then_some(name)
}

/// The ONNX Runtime wheel puts its version in the file name.
#[cfg(target_os = "macos")]
fn library_name(name: &str) -> Option<&str> {
    if name.starts_with("libonnxruntime.") && name.ends_with(".dylib") { return Some(ONNX_LIB); }
    (name == TRANSCRIBE_LIB || (name.starts_with("libggml") && name.ends_with(".dylib"))).then_some(name)
}

fn unpack(archive: &Path, root: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let Some(path) = file.enclosed_name() else { continue };
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if let Some(name) = library_name(name) {
            std::io::copy(&mut file, &mut std::fs::File::create(root.join(name))?)?;
        }
    }
    Ok(())
}

pub async fn download(dir: &Path, model: SpeechModel, mut progress: impl FnMut(u8)) -> Result<()> {
    let client = reqwest::Client::builder().https_only(true)
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(45)).build()?;
    tokio::fs::create_dir_all(dir).await?;
    let files: Vec<PinnedFile> = RUNTIME.into_iter().chain([model_file(model)]).collect();
    let total = files.iter().map(|f| f.2).sum::<u64>();
    let mut received = 0;
    let mut percent = 0;
    for (name, url, size, hash) in files {
        let stage = dir.join(format!("{name}.part"));
        let dest = dir.join(name);
        let mut response = client.get(url).send().await?.error_for_status()?;
        let mut file = tokio::fs::File::create(&stage).await?;
        let mut digest = Sha256::new();
        let mut count = 0;
        while let Some(bytes) = response.chunk().await? {
            count += bytes.len() as u64;
            ensure!(count <= size, "Unexpected size for {name}");
            digest.update(&bytes);
            file.write_all(&bytes).await?;
            let current = ((received + count) * 100 / total) as u8;
            if current != percent { progress(current); percent = current; }
        }
        file.flush().await?;
        drop(file);
        ensure!(count == size && format!("{:x}", digest.finalize()) == hash,
            "Could not verify {name}. Retry the download.");
        if name.ends_with(".whl") {
            let (source, root) = (stage.clone(), dir.to_owned());
            tokio::task::spawn_blocking(move || unpack(&source, &root)).await??;
            tokio::fs::remove_file(stage).await?;
        } else {
            tokio::fs::rename(stage, dest).await?;
        }
        received += size;
    }
    for name in REQUIRED {
        ensure!(dir.join(name).is_file(), "Missing {name} in voice pack");
    }
    Ok(())
}

#[tokio::test]
#[ignore = "Downloads the pinned voice pack (333 MB)"]
async fn verify_voice_pack() -> Result<()> {
    let path = std::env::temp_dir().join(format!("buadive-voice-test-{}", std::process::id()));
    std::fs::create_dir(&path)?;
    download(&path, SpeechModel::Moonshine, |p| if p % 10 == 0 { println!("{p}%"); }).await?;
    check_pack(&path, SpeechModel::Moonshine)
}

#[cfg(test)]
fn check_pack(path: &Path, model: SpeechModel) -> Result<()> {
    let mut cfg = VoiceConfig::default();
    configure(&mut cfg, path, model);
    let engine = buadive_voice::TranscribeEngine::load(Path::new(&cfg.transcribe_dll_path),
        Path::new(&cfg.stt_model_path), 2, false)?;
    println!("Loaded transcribe {}", engine.version());
    drop(engine);
    let vad = buadive_voice::VadEngine::load_or_fallback(Path::new(&cfg.vad_model_path), 512, 32);
    assert_eq!(vad.label(), "Silero Neural VAD");
    Ok(())
}


#[test]
#[ignore = "Requires a local BUA_DIVE_TEST_PACK directory"]
fn verify_existing_pack() -> Result<()> {
    let path = PathBuf::from(std::env::var("BUA_DIVE_TEST_PACK")?);
    let model = SpeechModel::ALL.into_iter().find(|m| path.join(m.file_name()).is_file())
        .context("No speech model in BUA_DIVE_TEST_PACK")?;
    check_pack(&path, model)
}

#[test]
fn every_speech_model_has_a_pinned_download() {
    for model in SpeechModel::ALL {
        let (name, url, size, hash) = model_file(model);
        assert!(url.starts_with("https://huggingface.co/") && url.ends_with(name) && !url.contains("/main/"));
        assert!(size > 100 << 20 && hash.len() == 64);
        assert_eq!(SpeechModel::from_path(name), model);
    }
    assert_eq!(download_mb(SpeechModel::Moonshine, true), 282);
    assert_eq!(download_mb(SpeechModel::GigaAm, true), 243);
    assert_eq!(download_mb(SpeechModel::Qwen3Asr, true), 562);
}
