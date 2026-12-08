mod audio;
mod launch;
mod modding;
mod mods;
mod ptb;
mod tts;

use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    path::PathBuf,
    time::Instant,
};
use tauri::{AppHandle, Emitter, Manager, path::BaseDirectory};

/// One step of an install, forwarded to the UI so a determinate progress bar
/// can be drawn. Stages are best-effort and always advance in the order the
/// backend reaches them; `current`/`total` are meaningful within one stage.
///
/// Stages emitted today: `load-voice`, `synthesize` (one per prompt),
/// `backup`, `artifacts` (one per generated folder), `indexes` (one per pool
/// index, or the single TMP2 question bank) and `finalize`.
#[derive(Debug, Clone, Serialize)]
pub struct InstallProgress {
    pub stage: &'static str,
    pub current: u32,
    pub total: u32,
}

/// Callback the install cores use to report progress. `lib.rs` turns it into
/// Tauri events; tests pass a no-op.
pub type ProgressFn<'a> = &'a dyn Fn(InstallProgress);

const MAX_PACK_FILE_BYTES: u64 = 10 * 1024 * 1024;
const INSTALLER_READY: bool = false;
const TEST_INSTALL_READY: bool = true;
const PTB_INSTALL_READY: bool = true;

#[tauri::command]
fn detect_tmp2_install(app: AppHandle) -> Result<Option<modding::InstallStatus>, String> {
    let app_data = app_data_dir(&app)?;
    modding::detect_game(&app_data)
}

#[tauri::command]
fn inspect_tmp2_install(app: AppHandle, path: String) -> Result<modding::InstallStatus, String> {
    let app_data = app_data_dir(&app)?;
    modding::inspect_game(&path, &app_data)
}

#[tauri::command]
fn load_question_pack(path: String) -> Result<modding::QuestionPack, String> {
    let metadata = fs::metadata(&path)
        .map_err(|error| format!("Could not inspect question pack {}: {error}", path))?;
    if metadata.len() > MAX_PACK_FILE_BYTES {
        return Err("This question pack is larger than the 10 MiB import limit.".into());
    }
    let contents = fs::read_to_string(&path)
        .map_err(|error| format!("Could not open question pack {}: {error}", path))?;
    modding::parse_pack(&contents)
}

#[tauri::command]
fn save_question_pack(path: String, pack: modding::QuestionPack) -> Result<(), String> {
    modding::export_pack(Path::new(&path), &pack)
}

#[tauri::command]
async fn apply_question_pack(
    app: AppHandle,
    path: String,
    pack: modding::QuestionPack,
    mode: Option<String>,
    sid: Option<i32>,
) -> Result<modding::InstallStatus, String> {
    if !INSTALLER_READY {
        return Err(
            "TMP2 installation is paused until the isolated in-game smoke test is verified.".into(),
        );
    }
    let replace_pool = match mode.as_deref() {
        None | Some("append") => false,
        Some("replace") => true,
        Some(other) => {
            return Err(format!(
                "Unknown install mode \"{other}\". Use \"append\" or \"replace\"."
            ));
        }
    };

    let sid = tts::validate_voice_id(sid.unwrap_or(tts::DEFAULT_VOICE_ID))?;
    let app_data = app_data_dir(&app)?;
    let model_dir = tts_model_dir(&app)?;

    tauri::async_runtime::spawn_blocking(move || {
        let progress = |update: InstallProgress| {
            let _ = app.emit("tmp2-install-progress", update);
        };
        progress(InstallProgress {
            stage: "load-voice",
            current: 0,
            total: 1,
        });
        let engine = tts::TtsEngine::load(&model_dir)?;
        progress(InstallProgress {
            stage: "load-voice",
            current: 1,
            total: 1,
        });
        let mut audio = HashMap::with_capacity(pack.questions.len());
        let total = pack.questions.len() as u32;
        for (index, prompt) in pack.questions.iter().enumerate() {
            let spoken = modding::spoken_text(prompt);
            audio.insert(prompt.id.clone(), engine.synthesize_question(&spoken, sid)?);
            progress(InstallProgress {
                stage: "synthesize",
                current: index as u32 + 1,
                total,
            });
        }
        if replace_pool {
            modding::apply_pack_replace_with_progress(&path, &pack, &audio, &app_data, &progress)
        } else {
            modding::apply_pack_with_progress(&path, &pack, &audio, &app_data, &progress)
        }
    })
    .await
    .map_err(|error| format!("The installer stopped unexpectedly: {error}"))?
}

#[tauri::command]
async fn apply_test_question(
    app: AppHandle,
    path: String,
    source_pack_id: String,
    source_pack_name: String,
    prompt: modding::Prompt,
    sid: Option<i32>,
) -> Result<modding::InstallStatus, String> {
    if !TEST_INSTALL_READY {
        return Err(
            "The isolated test install is not enabled yet. The TTS and rollback checks must pass first."
                .into(),
        );
    }

    let sid = tts::validate_voice_id(sid.unwrap_or(tts::DEFAULT_VOICE_ID))?;
    let app_data = app_data_dir(&app)?;
    let model_dir = tts_model_dir(&app)?;

    tauri::async_runtime::spawn_blocking(move || {
        let progress = |update: InstallProgress| {
            let _ = app.emit("tmp2-install-progress", update);
        };
        progress(InstallProgress {
            stage: "load-voice",
            current: 0,
            total: 1,
        });
        let engine = tts::TtsEngine::load(&model_dir)?;
        progress(InstallProgress {
            stage: "load-voice",
            current: 1,
            total: 1,
        });
        let spoken = modding::spoken_text(&prompt);
        let audio = engine.synthesize_question(&spoken, sid)?;
        progress(InstallProgress {
            stage: "synthesize",
            current: 1,
            total: 1,
        });
        modding::apply_test_question_with_progress(
            &path,
            &source_pack_id,
            &source_pack_name,
            &prompt,
            &audio,
            &app_data,
            &progress,
        )
    })
    .await
    .map_err(|error| format!("The test install stopped unexpectedly: {error}"))?
}

/// Synthesizes the offline voice reading `text` and returns the absolute path
/// of the Ogg file the UI plays through the `asset:` protocol. `sid` is the
/// zero-based speaker number (0-7); the UI labels them "Voice 1" to "Voice 8".
#[tauri::command]
async fn preview_voice(app: AppHandle, text: String, sid: Option<i32>) -> Result<String, String> {
    let received_at = Instant::now();
    let char_count = text.chars().count();
    let app_data = app_data_dir(&app)?;
    let model_dir = tts_model_dir(&app)?;
    let sid = sid.unwrap_or(tts::DEFAULT_VOICE_ID);
    eprintln!("[voice-preview] command received chars={char_count} sid={sid}");

    // Model loading and ONNX inference are CPU-bound for seconds, so they run
    // on the blocking pool; doing them inline would stall the whole runtime.
    eprintln!("[voice-preview] before spawn_blocking synthesize");
    let synth_started = Instant::now();
    let ogg = tts::synthesize_preview_async(model_dir, text, sid).await?;
    eprintln!(
        "[voice-preview] after spawn_blocking synthesize resolved ms={}",
        synth_started.elapsed().as_millis()
    );
    let ogg_bytes = ogg.len();
    let write_started = Instant::now();
    let path = tauri::async_runtime::spawn_blocking(move || tts::write_preview(&app_data, &ogg))
        .await
        .map_err(|error| format!("The voice preview stopped unexpectedly: {error}"))??;
    eprintln!(
        "[voice-preview] write_preview done path={} bytes={} ms={} total_ms={}",
        path.display(),
        ogg_bytes,
        write_started.elapsed().as_millis(),
        received_at.elapsed().as_millis()
    );
    Ok(path.to_string_lossy().into_owned())
}

/// Synthesizes the offline voice reading `text` and plays it from the Rust
/// process: WebKit's sandboxed web process cannot run the GStreamer audio
/// pipeline, so `<audio>` freezes the window. `sid` is the zero-based speaker
/// number (0-7); the UI labels them "Voice 1" to "Voice 8".
#[tauri::command]
async fn play_voice_preview(app: AppHandle, text: String, sid: Option<i32>) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    let model_dir = tts_model_dir(&app)?;
    let sid = sid.unwrap_or(tts::DEFAULT_VOICE_ID);
    eprintln!(
        "[voice-preview] command received action=play chars={} sid={sid}",
        text.chars().count()
    );
    audio::play_preview(app, model_dir, app_data, text, sid).await
}

/// Stops the voice preview that is playing, if any.
#[tauri::command]
fn stop_voice_preview() -> Result<(), String> {
    eprintln!("[voice-preview] command received action=stop");
    audio::stop_preview()
}

#[tauri::command]
fn restore_tmp2_questions(app: AppHandle, path: String) -> Result<modding::InstallStatus, String> {
    let app_data = app_data_dir(&app)?;
    modding::restore_game(&path, &app_data)
}

#[tauri::command]
fn detect_ptb_install(app: AppHandle) -> Result<Option<ptb::PtbInstallStatus>, String> {
    let app_data = app_data_dir(&app)?;
    ptb::detect_ptb_install(&app_data)
}

#[tauri::command]
fn inspect_ptb_install(app: AppHandle, path: String) -> Result<ptb::PtbInstallStatus, String> {
    let app_data = app_data_dir(&app)?;
    ptb::inspect_ptb_install(&path, &app_data)
}

#[tauri::command]
fn load_ptb_pack(path: String) -> Result<ptb::PtbPack, String> {
    let metadata = fs::metadata(&path)
        .map_err(|error| format!("Could not inspect prompt pack {}: {error}", path))?;
    if metadata.len() > MAX_PACK_FILE_BYTES {
        return Err("This prompt pack is larger than the 10 MiB import limit.".into());
    }
    let contents = fs::read_to_string(&path)
        .map_err(|error| format!("Could not open prompt pack {}: {error}", path))?;
    ptb::parse_ptb_pack(&contents)
}

#[tauri::command]
fn save_ptb_pack(path: String, pack: ptb::PtbPack) -> Result<(), String> {
    ptb::export_ptb_pack(Path::new(&path), &pack)
}

#[tauri::command]
async fn apply_ptb_pack(
    app: AppHandle,
    path: String,
    pack: ptb::PtbPack,
    sid: Option<i32>,
) -> Result<ptb::PtbInstallStatus, String> {
    if !PTB_INSTALL_READY {
        return Err(
            "Push the Button installation is paused until the isolated in-game smoke test is verified."
                .into(),
        );
    }

    let sid = tts::validate_voice_id(sid.unwrap_or(tts::DEFAULT_VOICE_ID))?;
    let app_data = app_data_dir(&app)?;
    let model_dir = tts_model_dir(&app)?;

    tauri::async_runtime::spawn_blocking(move || {
        let progress = |update: InstallProgress| {
            let _ = app.emit("ptb-install-progress", update);
        };
        progress(InstallProgress {
            stage: "load-voice",
            current: 0,
            total: 1,
        });
        let engine = tts::TtsEngine::load(&model_dir)?;
        progress(InstallProgress {
            stage: "load-voice",
            current: 1,
            total: 1,
        });
        let mut audio = HashMap::with_capacity(pack.prompts.len());
        let total = pack.prompts.len() as u32;
        for (index, prompt) in pack.prompts.iter().enumerate() {
            let spoken = ptb::spoken_text(prompt);
            audio.insert(prompt.id.clone(), engine.synthesize_question(&spoken, sid)?);
            progress(InstallProgress {
                stage: "synthesize",
                current: index as u32 + 1,
                total,
            });
        }
        ptb::apply_ptb_pack_with_progress(&path, &pack, &audio, &app_data, &progress)
    })
    .await
    .map_err(|error| format!("The installer stopped unexpectedly: {error}"))?
}

#[tauri::command]
async fn apply_ptb_pack_replace(
    app: AppHandle,
    path: String,
    pack: ptb::PtbPack,
    sid: Option<i32>,
) -> Result<ptb::PtbInstallStatus, String> {
    if !PTB_INSTALL_READY {
        return Err(
            "Push the Button installation is paused until the isolated in-game smoke test is verified."
                .into(),
        );
    }

    let sid = tts::validate_voice_id(sid.unwrap_or(tts::DEFAULT_VOICE_ID))?;
    let app_data = app_data_dir(&app)?;
    let model_dir = tts_model_dir(&app)?;

    tauri::async_runtime::spawn_blocking(move || {
        let progress = |update: InstallProgress| {
            let _ = app.emit("ptb-install-progress", update);
        };
        progress(InstallProgress {
            stage: "load-voice",
            current: 0,
            total: 1,
        });
        let engine = tts::TtsEngine::load(&model_dir)?;
        progress(InstallProgress {
            stage: "load-voice",
            current: 1,
            total: 1,
        });
        let mut audio = HashMap::with_capacity(pack.prompts.len());
        let total = pack.prompts.len() as u32;
        for (index, prompt) in pack.prompts.iter().enumerate() {
            let spoken = ptb::spoken_text(prompt);
            audio.insert(prompt.id.clone(), engine.synthesize_question(&spoken, sid)?);
            progress(InstallProgress {
                stage: "synthesize",
                current: index as u32 + 1,
                total,
            });
        }
        ptb::apply_ptb_pack_replace_with_progress(&path, &pack, &audio, &app_data, &progress)
    })
    .await
    .map_err(|error| format!("The replace installer stopped unexpectedly: {error}"))?
}

#[tauri::command]
fn restore_ptb_pack(app: AppHandle, path: String) -> Result<ptb::PtbInstallStatus, String> {
    let app_data = app_data_dir(&app)?;
    ptb::restore_ptb_pack(&path, &app_data)
}

/// Start Trivia Murder Party 2 directly from the pack's loader.
#[tauri::command]
fn launch_tmp2(app: AppHandle) -> Result<String, String> {
    let app_data = app_data_dir(&app)?;
    let status = modding::detect_game(&app_data)?.ok_or_else(|| {
        "Could not find The Jackbox Party Pack 6. Install it from Steam before launching."
            .to_string()
    })?;
    launch::launch_game(
        Path::new(&status.game_root),
        "TriviaDeath2",
        &app_data.join("logs"),
    )
    .map(|outcome| outcome.message().to_string())
}

/// Start Push the Button directly from the pack's loader.
#[tauri::command]
fn launch_ptb(app: AppHandle) -> Result<String, String> {
    let app_data = app_data_dir(&app)?;
    let status = ptb::detect_ptb_install(&app_data)?.ok_or_else(|| {
        "Could not find The Jackbox Party Pack 6. Install it from Steam before launching."
            .to_string()
    })?;
    launch::launch_game(
        Path::new(&status.game_root),
        "PushTheButton",
        &app_data.join("logs"),
    )
    .map(|outcome| outcome.message().to_string())
}

/// True when the intro video has been renamed away and the loader skips it.
#[tauri::command]
fn mods_intro_skip_active(path: String) -> Result<bool, String> {
    Ok(mods::intro_skip_active(Path::new(&path)))
}

/// Skip (or re-enable) the intro video by renaming the file.
#[tauri::command]
fn mods_set_intro_skip(path: String, skipped: bool) -> Result<(), String> {
    mods::set_intro_skip(Path::new(&path), skipped)
}

/// The current Push the Button round timer, in minutes per player count.
#[tauri::command]
fn mods_ptb_timer(path: String) -> Result<BTreeMap<String, u32>, String> {
    mods::get_ptb_game_timer(Path::new(&path))
}

/// Change the Push the Button round timer. The first write backs up the
/// original file under the launcher data folder.
#[tauri::command]
async fn mods_set_ptb_timer(
    app: AppHandle,
    path: String,
    timer: BTreeMap<String, u32>,
) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        mods::set_ptb_game_timer(Path::new(&path), &timer, &app_data)
    })
    .await
    .map_err(|error| format!("The timer change stopped unexpectedly: {error}"))?
}

/// Put the original Push the Button timer file back.
#[tauri::command]
async fn mods_restore_ptb_timer(app: AppHandle, path: String) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        mods::restore_ptb_game_timer(Path::new(&path), &app_data)
    })
    .await
    .map_err(|error| format!("The timer restore stopped unexpectedly: {error}"))?
}

/// True when a launcher-made Push the Button timer backup exists.
#[tauri::command]
fn mods_ptb_timer_backup_available(app: AppHandle, path: String) -> Result<bool, String> {
    let app_data = app_data_dir(&app)?;
    Ok(mods::ptb_timer_backup_available(
        Path::new(&path),
        &app_data,
    ))
}

/// The current Push the Button aliens per player count.
#[tauri::command]
fn mods_ptb_aliens(path: String) -> Result<BTreeMap<String, u32>, String> {
    mods::get_ptb_aliens(Path::new(&path))
}

/// Change the aliens per player count; shares the tuneables backup with the timer.
#[tauri::command]
async fn mods_set_ptb_aliens(
    app: AppHandle,
    path: String,
    aliens: BTreeMap<String, u32>,
) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        mods::set_ptb_aliens(Path::new(&path), &aliens, &app_data)
    })
    .await
    .map_err(|error| format!("The aliens change stopped unexpectedly: {error}"))?
}

/// The current Push the Button traps per alien per player count.
#[tauri::command]
fn mods_ptb_traps(path: String) -> Result<BTreeMap<String, u32>, String> {
    mods::get_ptb_traps(Path::new(&path))
}

/// Change the traps per alien per player count; shares the tuneables backup.
#[tauri::command]
async fn mods_set_ptb_traps(
    app: AppHandle,
    path: String,
    traps: BTreeMap<String, u32>,
) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        mods::set_ptb_traps(Path::new(&path), &traps, &app_data)
    })
    .await
    .map_err(|error| format!("The traps change stopped unexpectedly: {error}"))?
}

/// The Bioscanner (CodeWord) cooldown per player count.
#[tauri::command]
fn mods_ptb_cooldown(path: String) -> Result<BTreeMap<String, u32>, String> {
    mods::get_ptb_cooldown(Path::new(&path))
}

/// Change the Bioscanner cooldown; shares the tuneables backup with the timer.
#[tauri::command]
async fn mods_set_ptb_cooldown(
    app: AppHandle,
    path: String,
    cooldown: BTreeMap<String, u32>,
) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        mods::set_ptb_cooldown(Path::new(&path), &cooldown, &app_data)
    })
    .await
    .map_err(|error| format!("The scanner cooldown change stopped unexpectedly: {error}"))?
}

/// The current testers per player count, keyed by test pod.
#[tauri::command]
fn mods_ptb_testers(path: String) -> Result<BTreeMap<String, BTreeMap<String, u32>>, String> {
    mods::get_ptb_testers(Path::new(&path))
}

/// Change testers for the given pods; shares the tuneables backup.
#[tauri::command]
async fn mods_set_ptb_testers(
    app: AppHandle,
    path: String,
    testers: BTreeMap<String, BTreeMap<String, u32>>,
) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        mods::set_ptb_testers(Path::new(&path), &testers, &app_data)
    })
    .await
    .map_err(|error| format!("The testers change stopped unexpectedly: {error}"))?
}

/// Whether TMP2's built-in extended timers are enabled in the game's save data.
#[tauri::command]
fn mods_tmp2_extended_timers(app: AppHandle) -> Result<bool, String> {
    let prefix = tmp2_prefix(&app)?;
    mods::get_tmp2_extended_timers(&prefix)
}

/// Turn TMP2's built-in extended timers on or off (the game's own setting).
#[tauri::command]
async fn mods_set_tmp2_extended_timers(app: AppHandle, enabled: bool) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    let prefix = tmp2_prefix(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        mods::set_tmp2_extended_timers(&prefix, enabled, &app_data)
    })
    .await
    .map_err(|error| format!("The timer change stopped unexpectedly: {error}"))?
}

/// Put the original TMP2 save file back.
#[tauri::command]
async fn mods_restore_tmp2_extended_timers(app: AppHandle) -> Result<(), String> {
    let app_data = app_data_dir(&app)?;
    let prefix = tmp2_prefix(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        mods::restore_tmp2_extended_timers(&prefix, &app_data)
    })
    .await
    .map_err(|error| format!("The timer restore stopped unexpectedly: {error}"))?
}

/// True when a launcher-made TMP2 save file backup exists.
#[tauri::command]
fn mods_tmp2_timer_backup_available(app: AppHandle) -> Result<bool, String> {
    let app_data = app_data_dir(&app)?;
    let prefix = tmp2_prefix(&app)?;
    Ok(mods::tmp2_timer_backup_available(&prefix, &app_data))
}

fn app_data_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map_err(|error| format!("Could not locate the launcher data folder: {error}"))
}

/// Proton prefix of the detected install, where the TMP2 save data lives.
fn tmp2_prefix(app: &AppHandle) -> Result<PathBuf, String> {
    let app_data = app_data_dir(app)?;
    let status = modding::detect_game(&app_data)?.ok_or_else(|| {
        "Could not find The Jackbox Party Pack 6. Install it from Steam before changing its timers."
            .to_string()
    })?;
    mods::tmp2_prefix_for_game(Path::new(&status.game_root))
}

fn tts_model_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let development_dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/kitten-nano-en-v0_1-fp16");
    if cfg!(debug_assertions) && development_dir.join("model.fp16.onnx").is_file() {
        return Ok(development_dir);
    }

    app.path()
        .resolve("kitten-nano-en-v0_1-fp16", BaseDirectory::Resource)
        .map_err(|error| format!("Could not locate the bundled offline voice: {error}"))
}

/// The AppImage bundles GStreamer libraries but no plugins, so WebKit's audio
/// pipeline cannot find `appsink`/`autoaudiosink` and its web process wedges
/// (freezing voice preview); point GStreamer at the host plugin directories.
fn ensure_system_gst_plugin_path() {
    const SYSTEM_PLUGIN_DIRS: &str = "/usr/lib/gstreamer-1.0:/usr/lib64/gstreamer-1.0";

    let existing = std::env::var("GST_PLUGIN_SYSTEM_PATH").unwrap_or_default();
    let already_contains_dirs = existing.contains("/usr/lib/gstreamer-1.0")
        && existing.contains("/usr/lib64/gstreamer-1.0");
    if !already_contains_dirs {
        let value = if existing.is_empty() {
            SYSTEM_PLUGIN_DIRS.to_string()
        } else {
            format!("{SYSTEM_PLUGIN_DIRS}:{existing}")
        };
        // SAFETY: called on the main thread before the async runtime and any
        // other thread exist, so no concurrent reader of the environment.
        unsafe { std::env::set_var("GST_PLUGIN_SYSTEM_PATH", value) };
    }

    // Inherited registries can be stale inside the sandboxed AppImage mount;
    // refreshing them avoids serving plugin entries that no longer resolve.
    if std::env::var_os("GST_REGISTRY_UPDATE").is_none() {
        // SAFETY: as above, single-threaded startup path.
        unsafe { std::env::set_var("GST_REGISTRY_UPDATE", "1") };
    }

    // WebKit's bubblewrap sandbox spawns WebKitWebProcess with a whitelisted
    // environment, which drops GST_PLUGIN_SYSTEM_PATH and leaves the audio
    // pipeline without appsink/autoaudiosink, crashing the web process and
    // freezing the window. The app renders only bundled local content, so the
    // sandbox is disabled deliberately to keep that environment intact.
    if std::env::var_os("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS").is_none() {
        // SAFETY: as above, single-threaded startup path.
        unsafe { std::env::set_var("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS", "1") };
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    ensure_system_gst_plugin_path();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // Release builds used to drop every log line, which hid launch
            // failures; keep warnings and errors there too.
            let level = if cfg!(debug_assertions) {
                log::LevelFilter::Info
            } else {
                log::LevelFilter::Warn
            };
            app.handle()
                .plugin(tauri_plugin_log::Builder::default().level(level).build())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            detect_tmp2_install,
            inspect_tmp2_install,
            load_question_pack,
            save_question_pack,
            apply_question_pack,
            apply_test_question,
            preview_voice,
            play_voice_preview,
            stop_voice_preview,
            restore_tmp2_questions,
            detect_ptb_install,
            inspect_ptb_install,
            load_ptb_pack,
            save_ptb_pack,
            apply_ptb_pack,
            apply_ptb_pack_replace,
            restore_ptb_pack,
            launch_tmp2,
            launch_ptb,
            mods_intro_skip_active,
            mods_set_intro_skip,
            mods_ptb_timer,
            mods_set_ptb_timer,
            mods_restore_ptb_timer,
            mods_ptb_timer_backup_available,
            mods_ptb_aliens,
            mods_set_ptb_aliens,
            mods_ptb_traps,
            mods_set_ptb_traps,
            mods_ptb_testers,
            mods_set_ptb_testers,
            mods_ptb_cooldown,
            mods_set_ptb_cooldown,
            mods_tmp2_extended_timers,
            mods_set_tmp2_extended_timers,
            mods_restore_tmp2_extended_timers,
            mods_tmp2_timer_backup_available
        ])
        .run(tauri::generate_context!())
        .expect("error while building Tauri application");
}

#[cfg(test)]
mod tts_install_smoke_tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    #[ignore = "requires the pinned offline Kitten voice model resources"]
    fn generated_speech_installs_and_restores_on_a_temporary_game_copy() {
        let temp = tempdir().unwrap();
        let game_root = temp.path().join("The Jackbox Party Pack 6");
        let question_file = game_root.join("games/TriviaDeath2/content/TDQuestion.jet");
        fs::create_dir_all(question_file.parent().unwrap()).unwrap();

        let original = br#"{"content":[{"id":"100","text":"Original?","questionAudio":"Original?","choices":[{"text":"A","correct":true},{"text":"B","correct":false},{"text":"C","correct":false},{"text":"D","correct":false}],"introAudio":null,"outro":null}]}"#;
        fs::write(&question_file, original).unwrap();

        let pack = modding::parse_pack(
            &json!({
                "format": "tmp2-question-pack",
                "version": 1,
                "game": "trivia-murder-party-2",
                "packId": "tts-smoke-pack",
                "name": "Offline TTS smoke test",
                "author": "Jackbox Studio",
                "questions": [{
                    "id": "tts-smoke-question",
                    "text": "Which answer is the custom one?",
                    "questionAudio": "Which answer is the custom one?",
                    "choices": [
                        {"text":"The custom answer","correct":true},
                        {"text":"Wrong answer two","correct":false},
                        {"text":"Wrong answer three","correct":false},
                        {"text":"Wrong answer four","correct":false}
                    ]
                }]
            })
            .to_string(),
        )
        .unwrap();

        let model_dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/kitten-nano-en-v0_1-fp16");
        let engine = tts::TtsEngine::load(&model_dir).unwrap();
        let spoken = modding::spoken_text(&pack.questions[0]);
        let audio: modding::PromptAudioMap = [(
            pack.questions[0].id.clone(),
            engine
                .synthesize_question(&spoken, tts::DEFAULT_VOICE_ID)
                .unwrap(),
        )]
        .into_iter()
        .collect();

        let app_data = temp.path().join("launcher-data");
        let installed =
            modding::apply_pack(&game_root.to_string_lossy(), &pack, &audio, &app_data).unwrap();
        assert!(installed.installed);
        assert_eq!(installed.question_count, 2);

        let installed_bank: serde_json::Value =
            serde_json::from_slice(&fs::read(&question_file).unwrap()).unwrap();
        let custom = &installed_bank["content"][1];
        assert_eq!(custom["text"], "Which answer is the custom one?");
        assert_eq!(custom["questionAudio"], spoken);

        let audio_path =
            game_root.join("games/TriviaDeath2/content/TDQuestion/101/questionAudio.ogg");
        tts::validate_mono_vorbis(&fs::read(audio_path).unwrap(), 10.0).unwrap();
        assert!(
            game_root
                .join("games/TriviaDeath2/content/TDQuestion/101/data.jet")
                .is_file()
        );

        let restored = modding::restore_game(&game_root.to_string_lossy(), &app_data).unwrap();
        assert!(!restored.installed);
        assert_eq!(fs::read(&question_file).unwrap(), original);
        assert!(
            !game_root
                .join("games/TriviaDeath2/content/TDQuestion/101")
                .exists()
        );
    }

    #[test]
    #[ignore = "requires the pinned offline Kitten voice model resources"]
    fn generated_speech_force_test_pool_installs_and_restores_on_a_temporary_copy() {
        let temp = tempdir().unwrap();
        let game_root = temp.path().join("The Jackbox Party Pack 6");
        let question_file = game_root.join("games/TriviaDeath2/content/TDQuestion.jet");
        fs::create_dir_all(question_file.parent().unwrap()).unwrap();

        let original = br#"{"content":[{"id":"100","text":"Original?","questionAudio":"Original?","choices":[{"text":"A","correct":true},{"text":"B","correct":false},{"text":"C","correct":false},{"text":"D","correct":false}],"introAudio":null,"outro":null}]}"#;
        fs::write(&question_file, original).unwrap();

        let source = modding::parse_pack(
            &json!({
                "format": "tmp2-question-pack",
                "version": 1,
                "game": "trivia-murder-party-2",
                "packId": "tts-force-smoke-pack",
                "name": "Force test smoke",
                "author": "Jackbox Studio",
                "questions": [{
                    "id": "tts-force-smoke-question",
                    "text": "This is a test question. Which answer should be correct?",
                    "questionAudio": "This is a test question. Which answer should be correct?",
                    "choices": [
                        {"text":"This is the correct test answer","correct":true},
                        {"text":"Incorrect answer two","correct":false},
                        {"text":"Incorrect answer three","correct":false},
                        {"text":"Incorrect answer four","correct":false}
                    ]
                }]
            })
            .to_string(),
        )
        .unwrap();

        let prompt = source.questions.first().unwrap();
        let model_dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/kitten-nano-en-v0_1-fp16");
        let engine = tts::TtsEngine::load(&model_dir).unwrap();
        let spoken = modding::spoken_text(prompt);
        let audio = engine
            .synthesize_question(&spoken, tts::DEFAULT_VOICE_ID)
            .unwrap();

        let app_data = temp.path().join("launcher-data");
        let installed = modding::apply_test_question(
            &game_root.to_string_lossy(),
            &source.pack_id,
            &source.name,
            prompt,
            &audio,
            &app_data,
        )
        .unwrap();
        assert!(installed.installed);
        assert!(installed.test_mode);
        assert_eq!(installed.question_count, 24);
        assert_eq!(installed.managed_question_count, 24);

        let installed_bank: serde_json::Value =
            serde_json::from_slice(&fs::read(&question_file).unwrap()).unwrap();
        let questions = installed_bank["content"].as_array().unwrap();
        assert_eq!(questions.len(), 24);
        assert!(
            questions
                .iter()
                .all(|question| question["text"] == prompt.text)
        );
        assert!(
            questions
                .iter()
                .all(|question| question["questionAudio"] == spoken)
        );

        let first_id = questions[0]["id"].as_str().unwrap();
        let audio_path = game_root.join(format!(
            "games/TriviaDeath2/content/TDQuestion/{first_id}/questionAudio.ogg"
        ));
        tts::validate_mono_vorbis(&fs::read(audio_path).unwrap(), 10.0).unwrap();

        let restored = modding::restore_game(&game_root.to_string_lossy(), &app_data).unwrap();
        assert!(!restored.installed);
        assert!(!restored.test_mode);
        assert_eq!(fs::read(&question_file).unwrap(), original);
    }
}
