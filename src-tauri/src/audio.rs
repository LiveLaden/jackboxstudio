//! Plays generated voice previews from the Rust process with rodio.
//!
//! WebKit's sandboxed web process cannot find the GStreamer `appsink` /
//! `autoaudiosink` elements, so its `<audio>` pipeline wedges and freezes the
//! window. Playing the same Ogg from here removes WebKit (and GStreamer) from
//! the audio path entirely.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

use rodio::{Decoder, OutputStream, Sink};
use tauri::{AppHandle, Emitter};

use crate::tts;

/// Event the UI listens for to clear its "playing" state once the line is over.
pub const ENDED_EVENT: &str = "voice-preview-ended";

/// Work for the audio thread, which owns the output device for the app's life.
enum AudioCommand {
    Play {
        generation: u64,
        data: Vec<u8>,
        app: AppHandle,
    },
    Stop,
}

/// Sender to the lazily spawned audio thread; `None` until the first play.
static AUDIO_TX: Mutex<Option<Sender<AudioCommand>>> = Mutex::new(None);
/// Generation of the play request still allowed to report its end; `0` = idle.
static PLAYING: AtomicU64 = AtomicU64::new(0);
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Returns the audio thread's sender, starting the thread and opening the
/// output device on first use.
fn sender() -> Result<Sender<AudioCommand>, String> {
    let mut guard = AUDIO_TX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(tx) = guard.as_ref() {
        return Ok(tx.clone());
    }

    let (tx, commands) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    std::thread::Builder::new()
        .name("voice-preview-audio".into())
        .spawn(move || audio_thread(commands, ready_tx))
        .map_err(|error| format!("Could not start the audio thread: {error}"))?;

    match ready_rx.recv() {
        Ok(Ok(())) => {
            *guard = Some(tx.clone());
            Ok(tx)
        }
        Ok(Err(message)) => Err(message),
        Err(_) => Err("Could not open an audio output device.".into()),
    }
}

/// Owns the rodio `OutputStream` (which is not `Send`) and plays one line at a
/// time, so a new preview replaces the previous one. While a line plays, the
/// thread wakes up ten times a second to notice that it finished; the sink is
/// not cloneable, so a separate watcher thread cannot report the end.
fn audio_thread(commands: Receiver<AudioCommand>, ready: Sender<Result<(), String>>) {
    let (stream, handle) = match OutputStream::try_default() {
        Ok(pair) => pair,
        Err(error) => {
            let _ = ready.send(Err(format!(
                "Could not open an audio output device: {error}"
            )));
            return;
        }
    };
    // The stream must outlive every sink, so it is held for the thread's life.
    let _stream = stream;
    if ready.send(Ok(())).is_err() {
        return;
    }

    let mut current: Option<(u64, Sink, AppHandle)> = None;
    loop {
        let command = if current.is_some() {
            match commands.recv_timeout(Duration::from_millis(100)) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match commands.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            }
        };

        let finished = current.as_ref().is_some_and(|(_, sink, _)| sink.empty());
        if finished {
            if let Some((generation, _, app)) = current.take() {
                finish(generation, &app);
            }
        }

        match command {
            None => continue,
            Some(AudioCommand::Stop) => {
                if let Some((_, sink, _)) = current.take() {
                    sink.stop();
                }
            }
            Some(AudioCommand::Play {
                generation,
                data,
                app,
            }) => {
                if let Some((_, sink, _)) = current.take() {
                    sink.stop();
                }
                let bytes = data.len();
                let decoder = match Decoder::new(Cursor::new(data)) {
                    Ok(decoder) => decoder,
                    Err(error) => {
                        eprintln!("[voice-preview] playback decode failed error={error}");
                        finish(generation, &app);
                        continue;
                    }
                };
                let sink = match Sink::try_new(&handle) {
                    Ok(sink) => sink,
                    Err(error) => {
                        eprintln!("[voice-preview] playback could not start error={error}");
                        finish(generation, &app);
                        continue;
                    }
                };
                sink.append(decoder);
                eprintln!("[voice-preview] playback started bytes={bytes} generation={generation}");
                current = Some((generation, sink, app));
            }
        }
    }
}

/// Emits [`ENDED_EVENT`] when `generation` is still the active playback. A
/// stopped or superseded line leaves `PLAYING` at another value and stays quiet.
fn finish(generation: u64, app: &AppHandle) {
    if PLAYING.load(Ordering::SeqCst) != generation {
        return;
    }
    PLAYING.store(0, Ordering::SeqCst);
    eprintln!("[voice-preview] playback ended generation={generation}");
    // The UI may already be gone during shutdown, which is not an error.
    let _ = app.emit(ENDED_EVENT, generation);
}

/// Synthesizes `text` with `sid`, saves it like the old preview command did and
/// plays it from the Rust process. Returns once playback has started.
pub async fn play_preview(
    app: AppHandle,
    model_dir: PathBuf,
    app_data: PathBuf,
    text: String,
    sid: i32,
) -> Result<(), String> {
    let text = tts::validate_preview_text(&text)?.to_string();
    let sid = tts::validate_voice_id(sid)?;
    let text_len = text.chars().count();

    let ogg = tts::synthesize_preview_async(model_dir, text, sid).await?;
    let path: PathBuf =
        tauri::async_runtime::spawn_blocking(move || tts::write_preview(&app_data, &ogg))
            .await
            .map_err(|error| format!("The voice preview stopped unexpectedly: {error}"))??;

    let read_started = Instant::now();
    let data = tauri::async_runtime::spawn_blocking(move || read_preview(&path))
        .await
        .map_err(|error| format!("The voice preview stopped unexpectedly: {error}"))??;
    eprintln!(
        "[voice-preview] preview ready bytes={} chars={text_len} sid={sid} read_ms={}",
        data.len(),
        read_started.elapsed().as_millis()
    );

    let generation = NEXT_GENERATION.fetch_add(1, Ordering::SeqCst);
    // Claim the slot before sending, so the previous line's end cannot be
    // reported as this one's.
    PLAYING.store(generation, Ordering::SeqCst);
    let tx = match sender() {
        Ok(tx) => tx,
        Err(message) => {
            PLAYING.store(0, Ordering::SeqCst);
            return Err(message);
        }
    };
    if tx
        .send(AudioCommand::Play {
            generation,
            data,
            app,
        })
        .is_err()
    {
        PLAYING.store(0, Ordering::SeqCst);
        return Err("Could not reach the audio output device.".into());
    }
    Ok(())
}

/// Stops the line that is playing, if any.
pub fn stop_preview() -> Result<(), String> {
    PLAYING.store(0, Ordering::SeqCst);
    let tx = AUDIO_TX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if let Some(tx) = tx {
        let _ = tx.send(AudioCommand::Stop);
    }
    Ok(())
}

fn read_preview(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("Could not read the voice preview: {error}"))
}
