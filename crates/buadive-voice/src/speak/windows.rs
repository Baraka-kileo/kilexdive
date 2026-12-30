//! The voices that come with Windows.
use super::sound::Sound;
use anyhow::Result;
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING};
use windows::Foundation::IAsyncOperation;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlaybackState, MediaPlayer, MediaPlayerAudioCategory};
use windows::Media::SpeechSynthesis::{SpeechAppendedSilence, SpeechSynthesizer, VoiceInformation};
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};

pub(super) const PLAYS_SOUND: bool = true;

/// Makes the sound. Must be used only on the thread that created it.
pub(super) struct Basic(SpeechSynthesizer);

impl Basic {
    pub fn new() -> Result<Self> {
        let synthesizer = SpeechSynthesizer::new()?;
        if let Some(best) = best_voice() {
            synthesizer.SetVoice(&best)?;
        }
        if let Ok(options) = synthesizer.Options() {
            // An old Windows may not have it.
            let _ = options.SetAppendedSilence(SpeechAppendedSilence::Min);
        }
        Ok(Self(synthesizer))
    }

    pub fn sound(&mut self, text: &str, rate: f32) -> Result<Sound> {
        if let Ok(options) = self.0.Options() {
            let _ = options.SetSpeakingRate(f64::from(rate));
        }
        let sound = self.0.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.get()?;
        let size = u32::try_from(sound.Size()?)?;
        let reader = DataReader::CreateDataReader(&sound.GetInputStreamAt(0)?)?;
        reader.LoadAsync(size)?.cast::<IAsyncOperation<u32>>()?.get()?;
        let mut wav = vec![0; size as usize];
        reader.ReadBytes(&mut wav)?;
        Sound::from_wav(&wav)
    }
}

/// Plays through Windows' own player, when the speakers can't be used directly. Must be used only on
/// the thread that created it.
pub(super) struct Voice {
    player: MediaPlayer,
    /// When this sound was handed over, and whether it was seen playing.
    asked: Instant,
    playing: bool,
}

impl Voice {
    pub fn new() -> Result<Self> {
        let player = MediaPlayer::new()?;
        // Otherwise it would take over the keyboard's play and pause keys from the user's music.
        let _ = player.CommandManager().and_then(|m| m.SetIsEnabled(false));
        let _ = player.SetAudioCategory(MediaPlayerAudioCategory::Speech);
        Ok(Self { player, asked: Instant::now(), playing: false })
    }

    pub fn start(&mut self, _text: &str) -> Result<()> {
        anyhow::bail!("it only plays sounds")
    }

    /// Plays a whole WAV file.
    pub fn play(&mut self, wav: &[u8]) -> Result<()> {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(wav)?;
        writer.StoreAsync()?.cast::<IAsyncOperation<u32>>()?.get()?;
        writer.DetachStream()?;
        stream.Seek(0)?;
        self.begin(&MediaSource::CreateFromStream(&stream, &HSTRING::from("audio/wav"))?)
    }

    fn begin(&mut self, source: &MediaSource) -> Result<()> {
        self.player.SetSource(source)?;
        self.player.Play()?;
        (self.asked, self.playing) = (Instant::now(), false);
        Ok(())
    }

    pub fn busy(&mut self) -> bool {
        let state = self.player.PlaybackSession().and_then(|s| s.PlaybackState());
        match state {
            Ok(MediaPlaybackState::Playing) => {
                self.playing = true;
                true
            }
            Ok(MediaPlaybackState::Opening | MediaPlaybackState::Buffering) => true,
            // The end of the sound counts as paused. Before it begins there is a short wait.
            Ok(_) => !self.playing && self.asked.elapsed() < Duration::from_millis(1500),
            Err(_) => false,
        }
    }

    pub fn stop(&mut self) {
        let _ = self.player.Pause();
    }
}

/// An English voice, the most natural one there is.
fn best_voice() -> Option<VoiceInformation> {
    let score = |voice: &VoiceInformation| {
        let name = voice.DisplayName().map(|n| n.to_string()).unwrap_or_default();
        let language = voice.Language().map(|l| l.to_string().to_lowercase()).unwrap_or_default();
        rank(&name, &language)
    };
    SpeechSynthesizer::AllVoices().ok()?.into_iter()
        .filter(|v| score(v) > 0)
        .max_by_key(|v| score(v))
}

fn rank(name: &str, language: &str) -> u32 {
    if !language.starts_with("en") {
        return 0;
    }
    if name.contains("Natural") {
        return 10;
    }
    // Of the older ones these sound the least like a machine.
    if name.contains("Zira") || name.contains("Hazel") || name.contains("Susan") { 3 } else if name.contains("Mark") { 2 } else { 1 }
}

pub(super) fn escape_down() -> bool {
    unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) < 0 }
}

/// So that loading the voice in the background slows nothing down.
pub(super) fn low_priority(on: bool) {
    let priority = if on { THREAD_PRIORITY_BELOW_NORMAL } else { THREAD_PRIORITY_NORMAL };
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), priority) };
}

/// For the thread that hands the sound to the speakers. It does almost nothing, but must never be late.
pub(super) fn high_priority() {
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
}

/// Little memory is left, so the voice should not keep what it does not need.
pub(super) fn memory_is_short() -> bool {
    let mut now = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut now) }.is_ok() && (now.dwMemoryLoad >= 85 || now.ullAvailPhys < 1 << 30)
}

#[test]
fn a_natural_english_voice_is_preferred() {
    let natural = rank("Microsoft Aria (Natural)", "en-us");
    assert!(natural > rank("Microsoft Zira", "en-us"));
    assert!(rank("Microsoft Zira", "en-us") > rank("Microsoft David", "en-us"));
    assert_eq!(rank("Microsoft Katja (Natural)", "de-de"), 0);
}

#[test]
#[ignore = "needs a voice of Windows"]
fn windows_makes_the_sound_of_a_sentence() {
    let mut voice = Basic::new().unwrap();
    for text in ["Here it is.", "The shop closes at nine.", "The last train to the coast leaves at half past nine,"] {
        let since = Instant::now();
        let sound = voice.sound(text, 1.35).unwrap();
        println!("Windows voice: {:.2} s of sound in {:?}, {} Hz", sound.seconds(), since.elapsed(), sound.rate);
        assert!((0.3..8.).contains(&sound.seconds()) && sound.samples.iter().any(|v| v.abs() > 0.05));
    }
}
