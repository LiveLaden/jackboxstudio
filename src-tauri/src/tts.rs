use std::{
    fs,
    io::Cursor,
    num::{NonZeroU8, NonZeroU32},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Instant,
};

use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKittenModelConfig,
    OfflineTtsModelConfig,
};
use vorbis_rs::{VorbisDecoder, VorbisEncoderBuilder};

/// The voice used when no choice has been made (the first of the eight
/// speakers in `voices.bin`).
pub const DEFAULT_VOICE_ID: i32 = 0;
/// Number of speakers bundled in `voices.bin` (4 female, 4 male). Valid voice
/// numbers are `0..VOICE_COUNT`.
pub const VOICE_COUNT: i32 = 8;
const MAX_SPOKEN_SECONDS: f64 = 10.0;
const MAX_OGG_BYTES: usize = 1_000_000;

/// Longest text a voice preview reads, matching the spoken-version field cap.
pub const MAX_PREVIEW_CHARS: usize = 500;
/// Folder under the launcher data directory holding the last voice preview.
pub const PREVIEW_DIR: &str = "voice-preview";

/// The preview engine is loaded once and reused between previews, so only the
/// first preview pays the model load (~2 s).
static PREVIEW_ENGINE: OnceLock<Mutex<Option<TtsEngine>>> = OnceLock::new();

pub struct TtsEngine {
    inner: OfflineTts,
}

impl TtsEngine {
    pub fn load(model_dir: &Path) -> Result<Self, String> {
        let required = [
            "model.fp16.onnx",
            "voices.bin",
            "tokens.txt",
            "lexicon-en-us.txt",
        ];
        for file in required {
            let path = model_dir.join(file);
            if !path.is_file() {
                return Err(format!(
                    "Missing offline speech resource: {}",
                    path.display()
                ));
            }
        }

        let config = OfflineTtsConfig {
            model: OfflineTtsModelConfig {
                kitten: OfflineTtsKittenModelConfig {
                    model: Some(path_string(&model_dir.join("model.fp16.onnx"))),
                    voices: Some(path_string(&model_dir.join("voices.bin"))),
                    tokens: Some(path_string(&model_dir.join("tokens.txt"))),
                    lexicon: Some(path_string(&model_dir.join("lexicon-en-us.txt"))),
                    length_scale: 1.0,
                    ..Default::default()
                },
                num_threads: 2,
                debug: false,
                ..Default::default()
            },
            ..Default::default()
        };

        let inner = OfflineTts::create(&config)
            .ok_or_else(|| "Could not load the offline English voice.".to_string())?;
        Ok(Self { inner })
    }

    pub fn synthesize_question(&self, spoken_text: &str, sid: i32) -> Result<Vec<u8>, String> {
        self.synthesize_question_inner(spoken_text, sid, false)
    }

    /// Same synthesis as [`Self::synthesize_question`], with an opt-in trail of
    /// stage timings on stderr for the voice preview's diagnostics.
    fn synthesize_question_inner(
        &self,
        spoken_text: &str,
        sid: i32,
        trace: bool,
    ) -> Result<Vec<u8>, String> {
        let sid = validate_voice_id(sid)?;
        let clean_text = strip_game_markup(spoken_text);
        if clean_text.trim().is_empty() {
            return Err("The spoken version is empty after formatting tags are removed.".into());
        }

        let generation = GenerationConfig {
            sid,
            speed: 1.0,
            silence_scale: 0.2,
            ..Default::default()
        };
        let synth_started = Instant::now();
        let audio = self
            .inner
            .generate_with_config(
                &clean_text,
                &generation,
                Some(|_samples: &[f32], _progress: f32| true),
            )
            .ok_or_else(|| "Speech generation failed.".to_string())?;
        if trace {
            eprintln!(
                "[voice-preview] synthesis done ms={} samples={}",
                synth_started.elapsed().as_millis(),
                audio.samples().len()
            );
        }

        let sample_rate = u32::try_from(audio.sample_rate())
            .map_err(|_| "Speech generator returned an invalid sample rate.".to_string())?;
        let encode_started = Instant::now();
        let ogg = encode_mono_vorbis(audio.samples(), sample_rate)?;
        if trace {
            eprintln!(
                "[voice-preview] vorbis encode done ms={} bytes={}",
                encode_started.elapsed().as_millis(),
                ogg.len()
            );
        }
        let validate_started = Instant::now();
        validate_mono_vorbis(&ogg, MAX_SPOKEN_SECONDS)?;
        if trace {
            eprintln!(
                "[voice-preview] validate done ms={}",
                validate_started.elapsed().as_millis()
            );
        }
        Ok(ogg)
    }
}

/// Checks a zero-based voice number against the speakers bundled in
/// `voices.bin`. The UI numbers them 1-8, so the message counts from one.
pub fn validate_voice_id(sid: i32) -> Result<i32, String> {
    if (0..VOICE_COUNT).contains(&sid) {
        Ok(sid)
    } else {
        Err("Voice number must be between 1 and 8.".into())
    }
}

/// Checks text typed into a prompt before it is sent to the preview voice.
/// Returns the trimmed text that should be synthesized.
pub fn validate_preview_text(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type a prompt before previewing the voice.".into());
    }
    if text.chars().any(char::is_control) {
        return Err("The preview text contains characters the voice cannot read.".into());
    }
    if text.chars().count() > MAX_PREVIEW_CHARS {
        return Err(format!(
            "Voice previews are limited to {MAX_PREVIEW_CHARS} characters."
        ));
    }
    Ok(text)
}

/// Synthesizes a voice preview with the shared engine, loading it on first use.
pub fn synthesize_preview(model_dir: &Path, text: &str, sid: i32) -> Result<Vec<u8>, String> {
    let text = validate_preview_text(text)?;
    let sid = validate_voice_id(sid)?;
    let engine = PREVIEW_ENGINE.get_or_init(|| Mutex::new(None));
    let mut engine = engine
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if engine.is_none() {
        let load_started = Instant::now();
        let loaded = TtsEngine::load(model_dir)?;
        eprintln!(
            "[voice-preview] engine load done ms={}",
            load_started.elapsed().as_millis()
        );
        *engine = Some(loaded);
    }
    engine
        .as_ref()
        .expect("the preview engine was just loaded")
        .synthesize_question_inner(text, sid, true)
}

/// Runs [`synthesize_preview`] on the blocking thread pool. Model loading and
/// ONNX inference take seconds, so they must never run on the async runtime or
/// they freeze every other command (and the UI that waits on them). The
/// engine's mutex serializes concurrent previews.
pub async fn synthesize_preview_async(
    model_dir: PathBuf,
    text: String,
    sid: i32,
) -> Result<Vec<u8>, String> {
    tauri::async_runtime::spawn_blocking(move || synthesize_preview(&model_dir, &text, sid))
        .await
        .map_err(|error| format!("The voice preview stopped unexpectedly: {error}"))?
}

/// Writes the preview Ogg into the launcher data folder, replacing the last
/// one. The webview plays it back through the `asset:` protocol.
pub fn write_preview(app_data: &Path, ogg: &[u8]) -> Result<PathBuf, String> {
    let folder = app_data.join(PREVIEW_DIR);
    fs::create_dir_all(&folder)
        .map_err(|error| format!("Could not create the voice preview folder: {error}"))?;
    let path = folder.join("preview.ogg");
    let temp = folder.join("preview.ogg.tmp");
    fs::write(&temp, ogg).map_err(|error| format!("Could not save the voice preview: {error}"))?;
    // Rename over the last preview so the webview never reads a half-written file.
    if fs::rename(&temp, &path).is_err() {
        // Windows refuses to rename over an existing file.
        let _ = fs::remove_file(&path);
        fs::rename(&temp, &path)
            .map_err(|error| format!("Could not save the voice preview: {error}"))?;
    }
    Ok(path)
}

pub fn validate_mono_vorbis(data: &[u8], max_duration_seconds: f64) -> Result<(), String> {
    if data.len() < 64 || data.len() > MAX_OGG_BYTES || !data.starts_with(b"OggS") {
        return Err("Generated speech is not a valid-sized Ogg file.".into());
    }

    let mut decoder = VorbisDecoder::new(Cursor::new(data))
        .map_err(|error| format!("Generated speech is not valid Ogg Vorbis: {error}"))?;
    if decoder.channels().get() != 1 {
        return Err("Generated speech must be mono.".into());
    }

    let sample_rate = decoder.sampling_frequency().get();
    let mut sample_count = 0_u64;
    while let Some(block) = decoder
        .decode_audio_block()
        .map_err(|error| format!("Could not verify generated speech: {error}"))?
    {
        if let Some(channel) = block.samples().first() {
            sample_count += channel.len() as u64;
        }
    }

    let duration = sample_count as f64 / sample_rate as f64;
    if duration < 0.1 {
        return Err("Generated speech is empty or too short.".into());
    }
    if duration > max_duration_seconds {
        return Err(format!(
            "Spoken versions must be under {:.0} seconds (this one is {:.1}).",
            max_duration_seconds, duration
        ));
    }
    Ok(())
}

fn encode_mono_vorbis(samples: &[f32], sample_rate: u32) -> Result<Vec<u8>, String> {
    if samples.is_empty() {
        return Err("Speech generation returned no audio.".into());
    }

    let frequency = NonZeroU32::new(sample_rate)
        .ok_or_else(|| "Speech generator returned an invalid sample rate.".to_string())?;
    let channels = NonZeroU8::new(1).expect("one is nonzero");
    let mut output = Vec::new();
    let mut encoder = VorbisEncoderBuilder::new(frequency, channels, &mut output)
        .map_err(|error| format!("Could not initialize Ogg Vorbis encoder: {error}"))?
        .build()
        .map_err(|error| format!("Could not initialize Ogg Vorbis encoder: {error}"))?;

    for block in samples.chunks(8192) {
        encoder
            .encode_audio_block([block])
            .map_err(|error| format!("Could not encode spoken question: {error}"))?;
    }
    let _ = encoder
        .finish()
        .map_err(|error| format!("Could not finish spoken question audio: {error}"))?;

    if output.len() > MAX_OGG_BYTES {
        return Err("Generated speech exceeded the 1 MB per-question limit.".into());
    }
    Ok(output)
}

fn strip_game_markup(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut inside_tag = false;

    for character in input.chars() {
        match character {
            '[' if !inside_tag => inside_tag = true,
            ']' if inside_tag => inside_tag = false,
            _ if !inside_tag => output.push(character),
            _ => {}
        }
    }

    output.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn removes_jackbox_style_tags_before_synthesis() {
        assert_eq!(
            strip_game_markup("Which is [i]not[/i] the answer? [sfx: laugh]"),
            "Which is not the answer?"
        );
    }

    #[test]
    fn voice_numbers_are_limited_to_the_bundled_speakers() {
        for sid in 0..VOICE_COUNT {
            assert_eq!(validate_voice_id(sid).unwrap(), sid);
        }
        assert_eq!(
            validate_voice_id(VOICE_COUNT).unwrap_err(),
            "Voice number must be between 1 and 8."
        );
        assert!(validate_voice_id(-1).is_err());
        assert!(validate_voice_id(i32::MAX).is_err());
    }

    #[test]
    fn preview_text_is_trimmed_and_capped() {
        assert_eq!(
            validate_preview_text("  Hello there  ").unwrap(),
            "Hello there"
        );
        assert!(validate_preview_text("   ").is_err());
        assert!(validate_preview_text("line\nbreak").is_err());
        assert!(validate_preview_text(&"a".repeat(MAX_PREVIEW_CHARS)).is_ok());
        assert!(validate_preview_text(&"a".repeat(MAX_PREVIEW_CHARS + 1)).is_err());
    }

    #[test]
    fn preview_audio_is_written_and_replaced_in_the_data_folder() {
        let temp = tempfile::tempdir().unwrap();
        let path = write_preview(temp.path(), b"OggS-preview").unwrap();
        assert_eq!(path, temp.path().join(PREVIEW_DIR).join("preview.ogg"));
        assert_eq!(fs::read(&path).unwrap(), b"OggS-preview");

        write_preview(temp.path(), b"OggS-second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"OggS-second");
        assert!(
            !temp
                .path()
                .join(PREVIEW_DIR)
                .join("preview.ogg.tmp")
                .exists()
        );
    }

    #[test]
    fn rejects_non_ogg_and_oversized_audio() {
        assert!(validate_mono_vorbis(b"not an ogg", MAX_SPOKEN_SECONDS).is_err());
        assert!(validate_mono_vorbis(&vec![0; MAX_OGG_BYTES + 1], MAX_SPOKEN_SECONDS).is_err());
    }

    #[test]
    #[ignore = "requires the pinned offline Kitten voice resources"]
    fn bundled_voice_generates_mono_vorbis_audio() {
        let model_dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/kitten-nano-en-v0_1-fp16");
        let engine = TtsEngine::load(&model_dir).unwrap();
        let audio = engine
            .synthesize_question("Which answer is correct? The green one.", DEFAULT_VOICE_ID)
            .unwrap();
        validate_mono_vorbis(&audio, MAX_SPOKEN_SECONDS).unwrap();
    }
}
