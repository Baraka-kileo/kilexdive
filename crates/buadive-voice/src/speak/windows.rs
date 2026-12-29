//! The voices that come with Windows.
use anyhow::Result;
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING};
use windows::Foundation::IAsyncOperation;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlaybackState, MediaPlayer, MediaPlayerAudioCategory};
use windows::Media::SpeechSynthesis::{SpeechAppendedSilence, SpeechSynthesizer, VoiceInformation};
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};

pub(super) const PLAYS_SOUND: bool = true;

/// Must be used only on the thread that created it.
pub(super) struct Voice {
    synthesizer: SpeechSynthesizer,
    player: MediaPlayer,
    /// When this text was handed over, and whether its sound was seen playing.
    asked: Instant,
    playing: bool,
}

impl Voice {
    pub fn new() -> Result<Self> {
        let synthesizer = SpeechSynthesizer::new()?;
        if let Some(best) = best_voice() {
            synthesizer.SetVoice(&best)?;
        }
        if let Ok(options) = synthesizer.Options() {
            // An old Windows may not have it.
            let _ = options.SetAppendedSilence(SpeechAppendedSilence::Min);
        }
        let player = MediaPlayer::new()?;
        // Otherwise it would take over the keyboard's play and pause keys from the user's music.
        let _ = player.CommandManager().and_then(|m| m.SetIsEnabled(false));
        let _ = player.SetAudioCategory(MediaPlayerAudioCategory::Speech);
        Ok(Self { synthesizer, player, asked: Instant::now(), playing: false })
    }

    pub fn start(&mut self, text: &str) -> Result<()> {
        if let Ok(options) = self.synthesizer.Options() {
            let _ = options.SetSpeakingRate(f64::from(super::speaking_rate()));
        }
        let sound = self.synthesizer.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.get()?;
        let source = MediaSource::CreateFromStream(&sound, &sound.ContentType()?)?;
        self.begin(&source)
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

#[test]
fn a_natural_english_voice_is_preferred() {
    let natural = rank("Microsoft Aria (Natural)", "en-us");
    assert!(natural > rank("Microsoft Zira", "en-us"));
    assert!(rank("Microsoft Zira", "en-us") > rank("Microsoft David", "en-us"));
    assert_eq!(rank("Microsoft Katja (Natural)", "de-de"), 0);
}

#[test]
#[ignore = "speaks aloud"]
fn says_a_sentence() {
    let mut voice = Voice::new().unwrap();
    voice.start("Here it is. YouTube is open.").unwrap();
    let since = Instant::now();
    while voice.busy() && since.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(voice.playing && since.elapsed() > Duration::from_millis(800));
}
