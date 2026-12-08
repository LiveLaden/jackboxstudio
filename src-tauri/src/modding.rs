//! Cross-platform core for installing shareable Trivia Murder Party 2 question
//! packs.
//!
//! The flow is deliberately conservative:
//!
//! * a package is plain JSON with a versioned format and stable prompt IDs;
//! * one launcher-managed pack may be active per canonical game install;
//! * the original question bank is copied into the launcher data folder;
//! * every multi-file change is journaled before it starts;
//! * the game's `TDQuestion.jet` is written last, through an atomic rename;
//! * recovery compares hashes and either completes or rolls back;
//! * generated question folders are only ever removed when they still match
//!   exactly what the launcher wrote; edits are quarantined instead.
//!
//! Steam discovery lives in [`steam`], durable launcher state in [`store`].
//! The public surface is intentionally small so `lib.rs` only has to forward
//! command arguments.

pub(crate) mod steam;
pub(crate) mod store;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use store::{Faults, InstallLock, InstallState, Journal, JournalKind, OwnedArtifact};

use crate::{InstallProgress, ProgressFn};

/// Folder name Steam uses inside `steamapps/common`.
pub(crate) const GAME_DIR_NAME: &str = "The Jackbox Party Pack 6";
const PACK_FORMAT: &str = "tmp2-question-pack";
const PACK_VERSION: u32 = 1;
const GAME_ID: &str = "trivia-murder-party-2";
const QUESTION_FILE: &str = "TDQuestion.jet";
const ASSET_DIR: &str = "TDQuestion";
const SIDECAR_FILE: &str = "data.jet";
const QUESTION_AUDIO_FILE: &str = "questionAudio.ogg";
const MIN_OGG_BYTES: usize = 27;
const MAX_PACK_BYTES: usize = 10 * 1024 * 1024;
const MAX_QUESTIONS: usize = 300;
const MAX_VISIBLE_CHARS: usize = 300;
const MAX_SPOKEN_CHARS: usize = 500;
const MAX_CHOICE_CHARS: usize = 150;
const MAX_ID_CHARS: usize = 128;
/// The built-in test-mode pool repeats one prompt this many times so it is the
/// entire normal-trivia pool for a single test session.
const TEST_POOL_SIZE: usize = 24;
const TEST_PACK_NAME_LIMIT: usize = 96;

/// A shareable question pack. `packId` is stable identity for the pack (it is
/// never used as a filesystem path); `questions[].id` is the key the TTS stage
/// uses when handing audio to [`apply_pack`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionPack {
    pub format: String,
    pub version: u32,
    pub game: String,
    pub pack_id: String,
    pub name: String,
    pub author: String,
    pub questions: Vec<Prompt>,
    /// Forward-compatible package fields, preserved through import/edit/export.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub id: String,
    /// Text shown by the game.
    pub text: String,
    /// Text spoken by the game. Empty means "speak `text`".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_audio: Option<String>,
    pub choices: Vec<Choice>,
    /// Forward-compatible prompt fields, preserved through import/edit/export.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub text: String,
    pub correct: bool,
    /// Forward-compatible choice fields, preserved through import/edit/export.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// OGG Vorbis bytes keyed by `QuestionPack.questions[].id`. The caller
/// synthesises these before install; the core writes them as
/// `questionAudio.ogg` next to each generated sidecar.
pub type PromptAudioMap = HashMap<String, Vec<u8>>;

/// Result handed to the UI after detection, inspection, install or restore.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallStatus {
    pub game_root: String,
    pub question_count: usize,
    pub installed: bool,
    pub pack_name: Option<String>,
    pub needs_attention: bool,
    /// Stable package identity of the active pack, when installed.
    pub pack_id: Option<String>,
    /// True while the active launcher pool is the built-in test-mode pool.
    pub test_mode: bool,
    /// Number of question folders this launcher manages for the install.
    pub managed_question_count: usize,
    pub backup_available: bool,
    pub game_build_id: Option<String>,
    /// Human-readable notes that do not by themselves block an action.
    pub warnings: Vec<String>,
}

/// Parsed and validated game install.
pub(crate) struct GameInstall {
    pub root: PathBuf,
    pub question_file: PathBuf,
    pub assets_dir: PathBuf,
    pub build_id: Option<String>,
    pub state_flags: Option<u32>,
}

struct PendingArtifact<'a> {
    prompt_id: String,
    game_id: u64,
    dir: PathBuf,
    sidecar_bytes: Vec<u8>,
    audio_bytes: &'a [u8],
}

pub fn parse_pack(contents: &str) -> Result<QuestionPack, String> {
    if contents.len() > MAX_PACK_BYTES {
        return Err(format!(
            "This question pack is larger than the {} MiB import limit.",
            MAX_PACK_BYTES / (1024 * 1024)
        ));
    }
    let mut value: Value = serde_json::from_str(contents)
        .map_err(|error| format!("This file is not a valid TMP2 package: {error}"))?;
    migrate_legacy_pack_identity(&mut value)?;
    let pack: QuestionPack = serde_json::from_value(value)
        .map_err(|error| format!("This file is not a valid TMP2 package: {error}"))?;
    validate_pack(&pack)?;
    Ok(pack)
}

/// Early `.tmp2pack` drafts were written before package identity existed. Give
/// such a file a deterministic, safe `legacy-<hash>` ID from its own contents
/// so the current importer can open it; every other field, including unknown
/// ones, still round-trips untouched.
fn migrate_legacy_pack_identity(value: &mut Value) -> Result<(), String> {
    if !value.is_object() {
        return Ok(());
    }
    let missing = match value.get("packId") {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.trim().is_empty(),
        Some(_) => false,
    };
    if !missing {
        return Ok(());
    }
    let canonical = serde_json::to_vec(value)
        .map_err(|error| format!("Could not read the question pack identity: {error}"))?;
    let digest = store::hash_bytes(&canonical);
    let legacy_id = format!("legacy-{}", &digest[..16]);
    if let Some(object) = value.as_object_mut() {
        object.insert("packId".into(), Value::String(legacy_id));
    }
    Ok(())
}

pub fn export_pack(path: &Path, pack: &QuestionPack) -> Result<(), String> {
    validate_pack(pack)?;
    let contents = serde_json::to_vec_pretty(pack)
        .map_err(|error| format!("Could not encode the question pack: {error}"))?;
    if contents.len() > MAX_PACK_BYTES {
        return Err(format!(
            "This question pack is larger than the {} MiB package limit.",
            MAX_PACK_BYTES / (1024 * 1024)
        ));
    }
    store::atomic_write(path, &contents)
}

pub fn validate_pack(pack: &QuestionPack) -> Result<(), String> {
    if pack.format != PACK_FORMAT {
        return Err("This is not a Trivia Murder Party 2 question pack.".into());
    }
    if pack.version != PACK_VERSION {
        return Err(format!(
            "This package uses format version {}. This launcher supports version {}.",
            pack.version, PACK_VERSION
        ));
    }
    if pack.game != GAME_ID {
        return Err("This question pack is for a different game.".into());
    }
    if !valid_safe_id(&pack.pack_id) {
        return Err(format!(
            "This question pack needs a package ID of at most {MAX_ID_CHARS} letters, numbers, dots, dashes or underscores."
        ));
    }
    if pack.name.trim().is_empty() {
        return Err("Give the question pack a name before exporting or installing it.".into());
    }
    if !valid_text(&pack.name) {
        return Err("The question pack name contains unsupported control characters.".into());
    }
    if !valid_text(&pack.author) {
        return Err("The question pack author contains unsupported control characters.".into());
    }
    if pack.questions.is_empty() {
        return Err("Add at least one question before exporting or installing the pack.".into());
    }
    if pack.questions.len() > MAX_QUESTIONS {
        return Err(format!(
            "A question pack may contain at most {MAX_QUESTIONS} questions."
        ));
    }

    let mut ids = HashSet::new();
    for (index, question) in pack.questions.iter().enumerate() {
        let label = format!("Question {}", index + 1);
        validate_prompt(question, &label)?;
        if !ids.insert(question.id.as_str()) {
            return Err(format!("{label} has a duplicate package ID."));
        }
    }

    Ok(())
}

/// Shape and text checks for one prompt. Used both for whole packs and for the
/// single prompt selected for a test-mode install.
fn validate_prompt(question: &Prompt, label: &str) -> Result<(), String> {
    if !valid_safe_id(&question.id) {
        return Err(format!(
            "{label} needs a package ID of at most {MAX_ID_CHARS} letters, numbers, dots, dashes or underscores."
        ));
    }
    if question.text.trim().is_empty() {
        return Err(format!("{label} needs a prompt."));
    }
    if !valid_text(&question.text) || question.text.chars().count() > MAX_VISIBLE_CHARS {
        return Err(format!(
            "{label} has visible text longer than {MAX_VISIBLE_CHARS} characters or containing control characters."
        ));
    }
    if let Some(spoken) = &question.question_audio {
        if !valid_text(spoken) || spoken.chars().count() > MAX_SPOKEN_CHARS {
            return Err(format!(
                "{label} has spoken text longer than {MAX_SPOKEN_CHARS} characters or containing control characters."
            ));
        }
    }
    if question.choices.len() != 4 {
        return Err(format!("{label} needs exactly four answer choices."));
    }
    for choice in &question.choices {
        if choice.text.trim().is_empty() {
            return Err(format!("{label} needs text for all four answer choices."));
        }
        if !valid_text(&choice.text) || choice.text.chars().count() > MAX_CHOICE_CHARS {
            return Err(format!(
                "{label} has an answer choice longer than {MAX_CHOICE_CHARS} characters or containing control characters."
            ));
        }
    }
    if question
        .choices
        .iter()
        .filter(|choice| choice.correct)
        .count()
        != 1
    {
        return Err(format!("{label} needs exactly one correct answer."));
    }
    Ok(())
}

fn valid_safe_id(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_ID_CHARS
        || trimmed != value
        || trimmed == "."
        || trimmed == ".."
    {
        return false;
    }
    trimmed
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'))
}

fn valid_text(value: &str) -> bool {
    !value.chars().any(char::is_control)
}

pub fn detect_game(app_data_dir: &Path) -> Result<Option<InstallStatus>, String> {
    detect_in_roots(&steam::steam_roots(), app_data_dir)
}

pub(crate) fn detect_in_roots(
    steam_roots: &[PathBuf],
    app_data_dir: &Path,
) -> Result<Option<InstallStatus>, String> {
    let mut first_valid = None;
    let mut failures = Vec::new();
    for candidate in steam::install_candidates(steam_roots) {
        match inspect_game(&candidate.to_string_lossy(), app_data_dir) {
            Ok(status) => {
                if status.installed {
                    return Ok(Some(status));
                }
                if first_valid.is_none() {
                    first_valid = Some(status);
                }
            }
            Err(error) => failures.push(format!("{}: {error}", candidate.display())),
        }
    }

    if let Some(status) = first_valid {
        return Ok(Some(status));
    }
    if !failures.is_empty() {
        return Err(format!(
            "Found TMP2 install folders but none could be read safely. {}",
            failures.join(" | ")
        ));
    }
    Ok(None)
}

pub fn inspect_game(path: &str, app_data_dir: &Path) -> Result<InstallStatus, String> {
    let game = resolve_game(path)?;
    let key = store::install_key(&game.root);
    let _lock = InstallLock::acquire(app_data_dir, &key)?;

    let mut warnings = Vec::new();
    let mut recovery_failed = false;
    if let Err(error) = recover_pending(&game, app_data_dir, &key) {
        recovery_failed = true;
        warnings.push(error);
    }
    inspect_resolved(&game, app_data_dir, &key, warnings, recovery_failed)
}

/// How a successful install writes the question bank's `content` array.
///
/// `Append` is the default pack install: new rows are added and vanilla rows
/// are untouched. `ReplacePool` clears `content` so the generated rows are the
/// entire normal-trivia pool; it backs both the built-in test mode and
/// [`apply_pack_replace`]. Both write through the same
/// journal/backup/TOCTOU transaction, and restore always writes the original
/// backup byte-for-byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BankWrite {
    Append,
    ReplacePool,
}

pub fn apply_pack(
    path: &str,
    pack: &QuestionPack,
    audio_ogg_by_prompt_id: &PromptAudioMap,
    app_data_dir: &Path,
) -> Result<InstallStatus, String> {
    apply_pack_with_faults(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        Faults::default(),
    )
}

/// Install a normal pack and report progress to `progress`.
pub fn apply_pack_with_progress(
    path: &str,
    pack: &QuestionPack,
    audio_ogg_by_prompt_id: &PromptAudioMap,
    app_data_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<InstallStatus, String> {
    apply_pack_mode(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        Faults::default(),
        BankWrite::Append,
        progress,
    )
}

/// Install `pack` by replacing the normal-trivia pool with the pack's prompts.
///
/// The question bank's `content` array is cleared first, so vanilla rows and
/// any other mod's rows are gone from the pool; every other top-level field,
/// including unknown future ones, is preserved. Sidecars and audio are written
/// for every prompt exactly like an append install, and [`restore_game`] puts
/// the original bank back byte-for-byte.
pub fn apply_pack_replace(
    path: &str,
    pack: &QuestionPack,
    audio_ogg_by_prompt_id: &PromptAudioMap,
    app_data_dir: &Path,
) -> Result<InstallStatus, String> {
    apply_pack_mode(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        Faults::default(),
        BankWrite::ReplacePool,
        &|_| {},
    )
}

/// Replace-pool install that reports progress to `progress`.
pub fn apply_pack_replace_with_progress(
    path: &str,
    pack: &QuestionPack,
    audio_ogg_by_prompt_id: &PromptAudioMap,
    app_data_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<InstallStatus, String> {
    apply_pack_mode(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        Faults::default(),
        BankWrite::ReplacePool,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_pack_mode(
    path: &str,
    pack: &QuestionPack,
    audio_ogg_by_prompt_id: &PromptAudioMap,
    app_data_dir: &Path,
    faults: Faults,
    bank_write: BankWrite,
    progress: ProgressFn<'_>,
) -> Result<InstallStatus, String> {
    validate_pack(pack)?;
    validate_audio(pack, audio_ogg_by_prompt_id)?;
    let game = resolve_game(path)?;
    let key = store::install_key(&game.root);
    let _lock = InstallLock::acquire(app_data_dir, &key)?;

    let result = apply_locked(
        &game,
        &key,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        faults,
        bank_write,
        false,
        progress,
    );
    if let Err(error) = &result {
        if !faults.simulated_crash() {
            if let Err(recovery_error) = recover_pending(&game, app_data_dir, &key) {
                return Err(format!("{error} Recovery also failed: {recovery_error}"));
            }
        }
    }
    result
}

pub fn restore_game(path: &str, app_data_dir: &Path) -> Result<InstallStatus, String> {
    restore_game_with_faults(path, app_data_dir, Faults::default())
}

/// Install the built-in test-mode pool for one selected prompt.
///
/// Only that prompt is validated; the rest of the user's draft pack may be
/// incomplete. The prompt is duplicated into a 24-entry pool with fresh prompt
/// and game IDs, and the already-synthesised OGG bytes are reused for every
/// copy, so a test session does not synthesise audio 24 times.
pub fn apply_test_question(
    path: &str,
    source_pack_id: &str,
    source_pack_name: &str,
    prompt: &Prompt,
    audio_ogg: &[u8],
    app_data_dir: &Path,
) -> Result<InstallStatus, String> {
    apply_test_question_with_faults(
        path,
        source_pack_id,
        source_pack_name,
        prompt,
        audio_ogg,
        app_data_dir,
        Faults::default(),
    )
}

/// Test-mode install that reports progress to `progress`.
pub fn apply_test_question_with_progress(
    path: &str,
    source_pack_id: &str,
    source_pack_name: &str,
    prompt: &Prompt,
    audio_ogg: &[u8],
    app_data_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<InstallStatus, String> {
    apply_test_question_inner(
        path,
        source_pack_id,
        source_pack_name,
        prompt,
        audio_ogg,
        app_data_dir,
        Faults::default(),
        progress,
    )
}

pub(crate) fn apply_test_question_with_faults(
    path: &str,
    source_pack_id: &str,
    source_pack_name: &str,
    prompt: &Prompt,
    audio_ogg: &[u8],
    app_data_dir: &Path,
    faults: Faults,
) -> Result<InstallStatus, String> {
    apply_test_question_inner(
        path,
        source_pack_id,
        source_pack_name,
        prompt,
        audio_ogg,
        app_data_dir,
        faults,
        &|_| {},
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_test_question_inner(
    path: &str,
    source_pack_id: &str,
    source_pack_name: &str,
    prompt: &Prompt,
    audio_ogg: &[u8],
    app_data_dir: &Path,
    faults: Faults,
    progress: ProgressFn<'_>,
) -> Result<InstallStatus, String> {
    validate_prompt(prompt, "This test question")?;
    let pack = test_question_pack(source_pack_id, source_pack_name, prompt);
    validate_pack(&pack)?;
    if !audio_ogg.starts_with(b"OggS") || audio_ogg.len() < MIN_OGG_BYTES {
        return Err(
            "The test question has invalid OGG audio. Expected a mono Ogg Vorbis file.".into(),
        );
    }
    let audio: PromptAudioMap = pack
        .questions
        .iter()
        .map(|question| (question.id.clone(), audio_ogg.to_vec()))
        .collect();

    let game = resolve_game(path)?;
    let key = store::install_key(&game.root);
    let _lock = InstallLock::acquire(app_data_dir, &key)?;

    let result = apply_locked(
        &game,
        &key,
        &pack,
        &audio,
        app_data_dir,
        faults,
        BankWrite::ReplacePool,
        true,
        progress,
    );
    if let Err(error) = &result {
        if !faults.simulated_crash() {
            if let Err(recovery_error) = recover_pending(&game, app_data_dir, &key) {
                return Err(format!("{error} Recovery also failed: {recovery_error}"));
            }
        }
    }
    result
}

pub(crate) fn apply_pack_with_faults(
    path: &str,
    pack: &QuestionPack,
    audio_ogg_by_prompt_id: &PromptAudioMap,
    app_data_dir: &Path,
    faults: Faults,
) -> Result<InstallStatus, String> {
    apply_pack_mode(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        faults,
        BankWrite::Append,
        &|_| {},
    )
}

pub(crate) fn restore_game_with_faults(
    path: &str,
    app_data_dir: &Path,
    faults: Faults,
) -> Result<InstallStatus, String> {
    let game = resolve_game(path)?;
    let key = store::install_key(&game.root);
    let _lock = InstallLock::acquire(app_data_dir, &key)?;

    let result = restore_locked(&game, &key, app_data_dir, faults);
    if let Err(error) = &result {
        if !faults.simulated_crash() {
            if let Err(recovery_error) = recover_pending(&game, app_data_dir, &key) {
                return Err(format!("{error} Recovery also failed: {recovery_error}"));
            }
        }
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn apply_locked(
    game: &GameInstall,
    key: &str,
    pack: &QuestionPack,
    audio: &PromptAudioMap,
    app_data_dir: &Path,
    faults: Faults,
    bank_write: BankWrite,
    test_mode: bool,
    progress: ProgressFn<'_>,
) -> Result<InstallStatus, String> {
    recover_pending(game, app_data_dir, key)?;

    if let Some(flags) = game.state_flags {
        if flags & 4 == 0 {
            return Err(format!(
                "Steam reports that The Jackbox Party Pack 6 is not fully installed (StateFlags {flags}). Finish any update before applying a pack."
            ));
        }
    }

    let mut current_bytes = fs::read(&game.question_file).map_err(|error| {
        format!(
            "Could not read the TMP2 question bank {}: {error}",
            game.question_file.display()
        )
    })?;
    let current_hash = store::hash_bytes(&current_bytes);
    let mut warnings = Vec::new();

    if let Some(state) = store::read_state(app_data_dir, key)? {
        if !store::paths_match(&state.question_file, &game.question_file) {
            return Err(
                "The launcher record points at a different TMP2 question file. Nothing was changed."
                    .into(),
            );
        }
        if build_changed(&state, game) {
            return Err(
                "The game was updated since this pack was applied. The launcher will not overwrite it; verify the game files first."
                    .into(),
            );
        }

        if current_hash == state.installed_hash {
            if state.test_mode != test_mode {
                return Err(if test_mode {
                    "A normal question pack is already applied. Restore the game before installing a test question."
                        .into()
                } else {
                    "A test question pool is active. Restore the game before applying a normal question pack."
                        .into()
                });
            }
            let same_pack = state.pack_id == pack.pack_id
                && state.pack_hash == pack_fingerprint(pack)?
                && state.test_mode == test_mode;
            if same_pack && artifacts_all_match(&game.assets_dir, &state.artifacts)? {
                return inspect_resolved(game, app_data_dir, key, warnings, false);
            }
            if !test_mode && state.pack_id != pack.pack_id {
                if !artifacts_all_match(&game.assets_dir, &state.artifacts)? {
                    return Err(
                        "The launcher-generated question files were changed outside the launcher. Restore the game before applying another pack."
                            .into(),
                    );
                }
                return Err(
                    "A different question pack is already applied. Restore the game before applying another pack."
                        .into(),
                );
            }
            // Re-applying the same pack (edited prompts, another prompt count
            // or changed generated files) or another test prompt: undo the
            // previous install exactly like Restore would (bank from the
            // verified backup, only recorded folders removed, changed ones
            // quarantined), then install fresh below with its own journal.
            let restored = restore_locked(game, key, app_data_dir, Faults::default())?;
            warnings.extend(restored.warnings);
            current_bytes = fs::read(&game.question_file).map_err(|error| {
                format!(
                    "Could not read the TMP2 question bank {}: {error}",
                    game.question_file.display()
                )
            })?;
        } else if current_hash == state.original_hash {
            // The bank is already original (for example a manual restore), but
            // launcher folders may remain. Clean our own folders and continue.
            warnings.extend(store::cleanup_artifacts(
                app_data_dir,
                key,
                &game.assets_dir,
                &state.artifacts,
            )?);
            store::remove_state(app_data_dir, key)?;
        } else {
            return Err(
                "The TMP2 question bank changed outside the launcher. It was left untouched so another mod or a game update is not overwritten."
                    .into(),
            );
        }
    }

    let mut bank: Value = serde_json::from_slice(&current_bytes)
        .map_err(|error| format!("The TMP2 question bank is not valid JSON: {error}"))?;
    validate_bank(&bank)?;

    let used_ids = used_question_ids(&bank, &game.assets_dir)?;
    let allocated = allocate_ids(&used_ids, pack.questions.len())?;
    let content = bank
        .get_mut("content")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "The TMP2 question bank has an unexpected format.".to_string())?;
    // ReplacePool clears the pool (test mode and replace-mode normal packs).
    // Every other top-level field, including unknown future ones, is kept;
    // restore puts the original bytes back.
    if bank_write == BankWrite::ReplacePool {
        content.clear();
    }

    let mut pending = Vec::with_capacity(pack.questions.len());
    for (index, prompt) in pack.questions.iter().enumerate() {
        let game_id = allocated[index];
        let spoken = spoken_text(prompt);
        let audio_bytes = audio
            .get(&prompt.id)
            .map(Vec::as_slice)
            .ok_or_else(|| format!("Question {} is missing generated audio.", index + 1))?;

        content.push(main_question(prompt, game_id, &spoken));

        let directory = game.assets_dir.join(game_id.to_string());
        if directory.exists() {
            return Err(format!(
                "The game already has a question folder named {game_id}. Nothing was changed."
            ));
        }
        let sidecar_bytes = serde_json::to_vec_pretty(&sidecar(&spoken))
            .map_err(|error| format!("Could not encode a question sidecar: {error}"))?;
        pending.push(PendingArtifact {
            prompt_id: prompt.id.clone(),
            game_id,
            dir: directory,
            sidecar_bytes,
            audio_bytes,
        });
    }

    let new_contents = serde_json::to_vec_pretty(&bank)
        .map_err(|error| format!("Could not build the TMP2 question bank: {error}"))?;
    let target_hash = store::hash_bytes(&new_contents);
    progress(InstallProgress {
        stage: "backup",
        current: 0,
        total: 1,
    });
    let (backup_file, original_hash) = store::ensure_backup(app_data_dir, key, &current_bytes)?;

    let artifacts: Vec<OwnedArtifact> = pending
        .iter()
        .map(|item| OwnedArtifact {
            prompt_id: item.prompt_id.clone(),
            game_id: item.game_id.to_string(),
            dir: store::path_string(&item.dir),
            dir_created: true,
            jet_hash: store::hash_bytes(&item.sidecar_bytes),
            audio_hash: store::hash_bytes(item.audio_bytes),
        })
        .collect();

    let journal = Journal {
        schema: store::STATE_SCHEMA,
        kind: JournalKind::Install,
        install_key: key.to_string(),
        game_root: store::path_string(&game.root),
        question_file: store::path_string(&game.question_file),
        assets_dir: store::path_string(&game.assets_dir),
        backup_file: store::path_string(&backup_file),
        original_hash,
        target_hash,
        modded_hash: None,
        pack_id: Some(pack.pack_id.clone()),
        pack_name: Some(pack.name.clone()),
        pack_hash: Some(pack_fingerprint(pack)?),
        build_id: game.build_id.clone(),
        artifacts,
        conservative_cleanup: false,
        test_mode,
        created_at: store::unix_now(),
    };
    store::write_journal(app_data_dir, key, &journal)?;

    fs::create_dir_all(&game.assets_dir).map_err(|error| {
        format!(
            "Could not create the TMP2 question folder {}: {error}",
            game.assets_dir.display()
        )
    })?;

    for (index, item) in pending.iter().enumerate() {
        fs::create_dir_all(&item.dir).map_err(|error| {
            format!(
                "Could not create the question folder {}: {error}",
                item.dir.display()
            )
        })?;
        store::atomic_write(&item.dir.join(SIDECAR_FILE), &item.sidecar_bytes)?;
        store::atomic_write(&item.dir.join(QUESTION_AUDIO_FILE), item.audio_bytes)?;
        progress(InstallProgress {
            stage: "artifacts",
            current: index as u32 + 1,
            total: pending.len() as u32,
        });
        if faults.fail_after_artifacts == Some(index + 1) {
            return Err(simulated_failure());
        }
    }

    if faults.fail_before_bank {
        return Err(simulated_failure());
    }

    if let Some(replacement) = faults.replace_bank_before_commit {
        fs::write(&game.question_file, replacement.as_bytes()).map_err(|error| {
            format!(
                "Could not simulate an external question bank change at {}: {error}",
                game.question_file.display()
            )
        })?;
    }

    // TOCTOU gate: re-read the exact bank this patch was built from immediately
    // before replacing it. If another mod, Steam, or an editor touched it, roll
    // back only our generated folders and leave the current bank alone.
    let fresh_bytes = fs::read(&game.question_file).map_err(|error| {
        format!(
            "Could not re-read the TMP2 question bank {} before installing: {error}",
            game.question_file.display()
        )
    })?;
    if fresh_bytes != current_bytes {
        return rollback_uncommitted_install(
            app_data_dir,
            key,
            &game.assets_dir,
            &journal.artifacts,
            "The TMP2 question bank changed while the pack was being prepared. The game's current question bank was left untouched; no pack was installed.",
        );
    }
    if !steam_state_unchanged(game, game.build_id.as_deref(), game.state_flags)? {
        return rollback_uncommitted_install(
            app_data_dir,
            key,
            &game.assets_dir,
            &journal.artifacts,
            "The game's Steam install state changed while the pack was being prepared. No pack was installed.",
        );
    }

    // The question bank is the commit point. Writing it last means a crash
    // before this line leaves the original bank readable and recoverable.
    store::atomic_write(&game.question_file, &new_contents)
        .map_err(|error| format!("{error} Close The Jackbox Party Pack 6 and try again."))?;
    progress(InstallProgress {
        stage: "indexes",
        current: 1,
        total: 1,
    });

    if faults.fail_after_bank {
        return Err(simulated_failure());
    }

    progress(InstallProgress {
        stage: "finalize",
        current: 1,
        total: 1,
    });
    store::finalize_install(&journal, app_data_dir, key)?;
    inspect_resolved(game, app_data_dir, key, warnings, false)
}

fn restore_locked(
    game: &GameInstall,
    key: &str,
    app_data_dir: &Path,
    faults: Faults,
) -> Result<InstallStatus, String> {
    recover_pending(game, app_data_dir, key)?;

    let state = store::read_state(app_data_dir, key)?.ok_or_else(|| {
        "There is no launcher-managed question pack to restore for this install.".to_string()
    })?;
    if !store::paths_match(&state.question_file, &game.question_file)
        || !store::paths_match(&state.assets_dir, &game.assets_dir)
    {
        return Err("The launcher backup belongs to a different game install.".into());
    }

    let current_bytes = fs::read(&game.question_file).map_err(|error| {
        format!(
            "Could not read the TMP2 question bank {}: {error}",
            game.question_file.display()
        )
    })?;
    let current_hash = store::hash_bytes(&current_bytes);
    if current_hash != state.installed_hash && current_hash != state.original_hash {
        return Err(
            "The TMP2 question bank changed outside the launcher. It was not overwritten; the launcher backup is still available."
                .into(),
        );
    }

    let journal = Journal {
        schema: store::STATE_SCHEMA,
        kind: JournalKind::Restore,
        install_key: key.to_string(),
        game_root: store::path_string(&game.root),
        question_file: store::path_string(&game.question_file),
        assets_dir: store::path_string(&game.assets_dir),
        backup_file: state.backup_file.clone(),
        original_hash: state.original_hash.clone(),
        target_hash: state.original_hash.clone(),
        modded_hash: Some(state.installed_hash.clone()),
        pack_id: Some(state.pack_id.clone()),
        pack_name: Some(state.pack_name.clone()),
        pack_hash: Some(state.pack_hash.clone()),
        build_id: state.build_id.clone(),
        artifacts: state.artifacts.clone(),
        conservative_cleanup: current_hash == state.original_hash,
        test_mode: state.test_mode,
        created_at: store::unix_now(),
    };

    if current_hash == state.original_hash {
        // The bank is already the original, even if a Steam update changed the
        // build or stale launcher state remains. Never write an older backup
        // across a build change. Only delete folders that still match the exact
        // recorded files; leave anything Steam or another program replaced.
        store::write_journal(app_data_dir, key, &journal)?;
        let cleanup = store::cleanup_artifacts_conservative(&game.assets_dir, &state.artifacts)?;
        if cleanup.leftovers == 0 {
            store::remove_state(app_data_dir, key)?;
        }
        store::remove_journal(app_data_dir, key)?;
        let mut warnings = cleanup.warnings;
        if cleanup.leftovers > 0 {
            warnings.push(format!(
                "Kept the install record because {} launcher-recorded question folder(s) were left in place for review. Restore can be retried after they are resolved.",
                cleanup.leftovers
            ));
        }
        return inspect_resolved(game, app_data_dir, key, warnings, false);
    }

    // A modded bank must still belong to the recorded build before the older
    // backup is allowed to replace it.
    if build_changed(&state, game) {
        return Err(
            "The game was updated after this pack was applied. Restore is blocked so an updated or differently modified game is not overwritten."
                .into(),
        );
    }
    if !store::backup_is_owned(app_data_dir, key, &state.backup_file) {
        return Err(
            "The launcher's original question bank backup is outside the launcher data folder; the game was not modified."
                .into(),
        );
    }
    let backup_bytes = fs::read(&state.backup_file).map_err(|error| {
        format!("Could not read the launcher's original question bank backup: {error}")
    })?;
    if store::hash_bytes(&backup_bytes) != state.original_hash {
        return Err(
            "The launcher's original question bank backup changed and cannot be trusted; the game was not modified."
                .into(),
        );
    }

    store::write_journal(app_data_dir, key, &journal)?;

    if faults.fail_before_restore_bank {
        return Err(simulated_failure());
    }

    if let Some(replacement) = faults.replace_bank_before_restore_commit {
        fs::write(&game.question_file, replacement.as_bytes()).map_err(|error| {
            format!(
                "Could not simulate an external question bank change at {}: {error}",
                game.question_file.display()
            )
        })?;
    }

    // TOCTOU gate immediately before replacing the modded bank.
    let fresh_bytes = fs::read(&game.question_file).map_err(|error| {
        format!(
            "Could not re-read the TMP2 question bank {} before restoring: {error}",
            game.question_file.display()
        )
    })?;
    if fresh_bytes != current_bytes {
        store::remove_journal(app_data_dir, key)?;
        return Err(
            "The TMP2 question bank changed while the launcher was preparing the restore. The game's current question bank was left untouched."
                .into(),
        );
    }
    if !steam_state_unchanged(game, state.build_id.as_deref(), game.state_flags)? {
        store::remove_journal(app_data_dir, key)?;
        return Err(
            "The game's Steam install state changed while the launcher was preparing the restore. The game's current question bank was left untouched."
                .into(),
        );
    }

    store::atomic_write(&game.question_file, &backup_bytes)
        .map_err(|error| format!("{error} Close The Jackbox Party Pack 6 and try again."))?;
    if faults.fail_after_restore_bank {
        return Err(simulated_failure());
    }

    let warnings = store::cleanup_artifacts(app_data_dir, key, &game.assets_dir, &state.artifacts)?;
    store::remove_state(app_data_dir, key)?;
    store::remove_journal(app_data_dir, key)?;
    inspect_resolved(game, app_data_dir, key, warnings, false)
}

fn inspect_resolved(
    game: &GameInstall,
    app_data_dir: &Path,
    key: &str,
    mut warnings: Vec<String>,
    recovery_failed: bool,
) -> Result<InstallStatus, String> {
    let (bank_bytes, bank) = read_bank(&game.question_file)?;
    let current_hash = store::hash_bytes(&bank_bytes);
    let question_count = bank
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);

    let state = match store::read_state(app_data_dir, key) {
        Ok(state) => state,
        Err(error) => {
            warnings.push(error);
            return Ok(status_from(
                game,
                question_count,
                false,
                None,
                None,
                false,
                0,
                false,
                warnings,
                true,
            ));
        }
    };

    let mut needs_attention = recovery_failed;
    let mut installed = false;
    let mut pack_name = None;
    let mut pack_id = None;
    let mut test_mode = false;
    let mut managed = 0;
    let mut backup_available = false;

    if let Some(state) = &state {
        managed = state.artifacts.len();
        test_mode = state.test_mode;
        backup_available = Path::new(&state.backup_file).is_file();
        if !backup_available {
            needs_attention = true;
            warnings.push(
                "The launcher's original question bank backup is missing, so this install cannot be restored."
                    .into(),
            );
        }

        if !store::paths_match(&state.question_file, &game.question_file)
            || !store::paths_match(&state.assets_dir, &game.assets_dir)
        {
            needs_attention = true;
            warnings.push(
                "The launcher record points at a different TMP2 question file or folder.".into(),
            );
        } else if current_hash == state.original_hash {
            // The bank is already original. Keep the restore action visible so
            // the user can remove only the recorded generated folders, even if
            // Steam changed the build or the state is stale.
            needs_attention = true;
            warnings.push(
                "The question bank is already original, but launcher-generated question folders remain. Restore deletes only folders that still match the launcher's files and leaves changed folders in place."
                    .into(),
            );
        } else if build_changed(state, game) {
            needs_attention = true;
            warnings.push(
                "The game was updated after this pack was applied. Restore is blocked until the recorded build matches again."
                    .into(),
            );
        } else if current_hash == state.installed_hash {
            let missing = state
                .artifacts
                .iter()
                .filter(|artifact| !store::artifact_files_present(artifact))
                .count();
            if missing == 0 && !recovery_failed {
                installed = true;
                pack_name = Some(state.pack_name.clone());
                pack_id = Some(state.pack_id.clone());
            } else if missing > 0 {
                needs_attention = true;
                warnings.push(format!(
                    "{missing} launcher-generated question folders are missing files."
                ));
            }
        } else {
            needs_attention = true;
            warnings.push(
                "The TMP2 question bank changed outside the launcher. It will not be overwritten automatically."
                    .into(),
            );
        }
    }

    Ok(status_from(
        game,
        question_count,
        installed,
        pack_name,
        pack_id,
        test_mode,
        managed,
        backup_available,
        warnings,
        needs_attention,
    ))
}

#[allow(clippy::too_many_arguments)]
fn status_from(
    game: &GameInstall,
    question_count: usize,
    installed: bool,
    pack_name: Option<String>,
    pack_id: Option<String>,
    test_mode: bool,
    managed_question_count: usize,
    backup_available: bool,
    warnings: Vec<String>,
    needs_attention: bool,
) -> InstallStatus {
    InstallStatus {
        game_root: store::path_string(&game.root),
        question_count,
        installed,
        pack_name,
        needs_attention,
        pack_id,
        test_mode,
        managed_question_count,
        backup_available,
        game_build_id: game.build_id.clone(),
        warnings,
    }
}

fn recover_pending(game: &GameInstall, app_data_dir: &Path, key: &str) -> Result<(), String> {
    let Some(journal) = store::read_journal(app_data_dir, key)? else {
        return Ok(());
    };
    if journal.install_key != key {
        return Err("A pending launcher operation belongs to a different install.".into());
    }
    if !store::paths_match(&journal.question_file, &game.question_file)
        || !store::paths_match(&journal.assets_dir, &game.assets_dir)
    {
        return Err(
            "A pending launcher operation belongs to a different TMP2 question file or question folder."
                .into(),
        );
    }

    let question_file = PathBuf::from(&journal.question_file);
    if !question_file.is_file() {
        return Err(
            "A previous launcher operation was interrupted and the game question bank is missing."
                .into(),
        );
    }
    let current_hash = store::hash_file(&question_file)?;

    match journal.kind {
        JournalKind::Install => {
            if current_hash == journal.target_hash {
                store::finalize_install(&journal, app_data_dir, key)
            } else if current_hash == journal.original_hash {
                let _ = store::cleanup_artifacts(
                    app_data_dir,
                    key,
                    &game.assets_dir,
                    &journal.artifacts,
                )?;
                store::remove_journal(app_data_dir, key)
            } else {
                Err(
                    "A previous install was interrupted and the question bank no longer matches. The journal was kept for manual recovery."
                        .into(),
                )
            }
        }
        JournalKind::Restore => {
            let roll_forward = current_hash == journal.target_hash
                || journal.modded_hash.as_deref() == Some(current_hash.as_str());
            if !roll_forward {
                return Err(
                    "A previous restore was interrupted and the question bank no longer matches. The journal was kept for manual recovery."
                        .into(),
                );
            }
            if current_hash != journal.target_hash {
                if !steam_state_unchanged(game, journal.build_id.as_deref(), None)? {
                    store::remove_journal(app_data_dir, key)?;
                    return Err(
                        "The game's Steam build changed while a restore was pending. The older question bank was not restored."
                            .into(),
                    );
                }
                if !store::backup_is_owned(app_data_dir, key, &journal.backup_file) {
                    return Err(
                        "A previous restore was interrupted and its backup path is outside the launcher data folder. The game was left untouched."
                            .into(),
                    );
                }
                let backup_bytes = fs::read(&journal.backup_file).map_err(|error| {
                    format!(
                        "A previous restore was interrupted and its backup could not be read: {error}"
                    )
                })?;
                if store::hash_bytes(&backup_bytes) != journal.original_hash {
                    return Err(
                        "A previous restore was interrupted and its original backup changed. The game was left untouched."
                            .into(),
                    );
                }
                store::atomic_write(&question_file, &backup_bytes)?;
            }

            if journal.conservative_cleanup {
                let cleanup =
                    store::cleanup_artifacts_conservative(&game.assets_dir, &journal.artifacts)?;
                if cleanup.leftovers == 0 {
                    store::remove_state(app_data_dir, key)?;
                    store::remove_journal(app_data_dir, key)?;
                    return Ok(());
                }
                // Keep the install record so the user can see and resolve the
                // folders, but clear the destructive-work journal.
                store::remove_journal(app_data_dir, key)?;
                return Err(format!(
                    "Some launcher-recorded question folders were left in place because they no longer match the launcher's files: {}",
                    cleanup.warnings.join(" ")
                ));
            }

            let _ =
                store::cleanup_artifacts(app_data_dir, key, &game.assets_dir, &journal.artifacts)?;
            store::remove_state(app_data_dir, key)?;
            store::remove_journal(app_data_dir, key)
        }
    }
}

fn resolve_game(path: &str) -> Result<GameInstall, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("Choose your Jackbox Party Pack 6 install folder first.".into());
    }
    let selected = PathBuf::from(trimmed);
    if !selected.exists() {
        return Err(format!(
            "That folder does not exist: {}",
            selected.display()
        ));
    }

    let mut candidates = Vec::new();
    if selected.is_file() {
        if selected.file_name().map(|name| name == QUESTION_FILE) == Some(true) {
            candidates.push(selected.clone());
        }
    } else {
        for relative in [
            "games/TriviaDeath2/content/TDQuestion.jet",
            "TriviaDeath2/content/TDQuestion.jet",
            "content/TDQuestion.jet",
            "TDQuestion.jet",
        ] {
            candidates.push(selected.join(relative));
        }
    }

    let mut first_error = None;
    for candidate in candidates {
        if !candidate.is_file() {
            continue;
        }
        match read_bank(&candidate) {
            Ok(_) => {
                let question_file = store::canonical_path(&candidate);
                let root = install_root_for(&question_file, &selected);
                let manifest = steam::discover_manifest(&root);
                let assets_dir = question_file
                    .parent()
                    .map(|parent| parent.join(ASSET_DIR))
                    .unwrap_or_else(|| game_root_assets_fallback(&root));
                return Ok(GameInstall {
                    root,
                    question_file,
                    assets_dir,
                    build_id: manifest.as_ref().and_then(|item| item.build_id.clone()),
                    state_flags: manifest.as_ref().and_then(|item| item.state_flags),
                });
            }
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }

    if let Some(error) = first_error {
        return Err(error);
    }
    Err(
        "Could not find games/TriviaDeath2/content/TDQuestion.jet in that folder. Select the Jackbox Party Pack 6 folder."
            .into(),
    )
}

fn game_root_assets_fallback(root: &Path) -> PathBuf {
    root.join("games/TriviaDeath2/content").join(ASSET_DIR)
}

fn install_root_for(question_file: &Path, selected: &Path) -> PathBuf {
    let game_dir = question_file.parent().and_then(Path::parent);
    if let Some(game_dir) = game_dir {
        if game_dir
            .file_name()
            .map(|name| name.eq_ignore_ascii_case("TriviaDeath2"))
            .unwrap_or(false)
        {
            if let Some(parent) = game_dir.parent() {
                if parent
                    .file_name()
                    .map(|name| name.eq_ignore_ascii_case("games"))
                    .unwrap_or(false)
                {
                    if let Some(root) = parent.parent() {
                        return store::canonical_path(root);
                    }
                }
            }
            return store::canonical_path(game_dir);
        }
    }
    store::canonical_path(selected)
}

fn read_bank(path: &Path) -> Result<(Vec<u8>, Value), String> {
    let bytes = fs::read(path).map_err(|error| {
        format!(
            "Could not read TMP2 question data {}: {error}",
            path.display()
        )
    })?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("TMP2 question data is not valid JSON: {error}"))?;
    validate_bank(&value)?;
    Ok((bytes, value))
}

/// Schema gate for the vanilla (or already modded) bank. Existing unknown
/// fields are allowed; the shape the launcher relies on is checked strictly.
fn validate_bank(bank: &Value) -> Result<(), String> {
    let content = bank
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| "The TMP2 question bank does not have a content array.".to_string())?;
    if content.is_empty() {
        return Err("The TMP2 question bank is empty.".into());
    }

    for (index, item) in content.iter().enumerate() {
        let entry = item
            .as_object()
            .ok_or_else(|| format!("Question {} is not an object.", index + 1))?;
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| format!("Question {} has no string ID.", index + 1))?;
        if !entry.get("text").map(Value::is_string).unwrap_or(false) {
            return Err(format!("Question {id} has no text field."));
        }
        let choices = entry
            .get("choices")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("Question {id} has no choices array."))?;
        for choice in choices {
            if !choice.get("text").map(Value::is_string).unwrap_or(false)
                || !choice
                    .get("correct")
                    .map(Value::is_boolean)
                    .unwrap_or(false)
            {
                return Err(format!("Question {id} has a malformed choice."));
            }
        }
        let correct = choices
            .iter()
            .filter(|choice| choice.get("correct").and_then(Value::as_bool) == Some(true))
            .count();
        if correct != 1 {
            return Err(format!(
                "Question {id} does not have exactly one correct answer."
            ));
        }
        if let Some(audio) = entry.get("questionAudio") {
            if !audio.is_string() && !audio.is_null() {
                return Err(format!("Question {id} has an invalid questionAudio field."));
            }
        }
    }

    Ok(())
}

/// Reserve every ID the game already uses. Vanilla TMP2 IDs are unique across
/// ALL sibling content sets in `content/`, not just `TDQuestion.jet`, so the
/// scan covers every sibling `.jet` file and its matching content folder.
fn used_question_ids(bank: &Value, assets_dir: &Path) -> Result<HashSet<u64>, String> {
    let mut used = HashSet::new();
    collect_bank_ids(bank, &mut used);
    // The question folder is the one this install writes into, so an
    // unreadable one is a real error, not something to skip.
    collect_numeric_folders(assets_dir, &mut used)?;

    // Sibling content files are game-owned and outside what the launcher
    // manages: missing, unreadable or malformed ones are skipped so an
    // unrelated broken file never blocks an install.
    if let Some(content_dir) = assets_dir.parent() {
        if let Ok(entries) = fs::read_dir(content_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|extension| extension.to_str()) != Some("jet") {
                    continue;
                }
                let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                // The manifest is not a question set even if it contains
                // numeric-looking IDs.
                if file_name == "manifest.jet" {
                    continue;
                }

                if let Ok(bytes) = fs::read(&path) {
                    if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                        collect_bank_ids(&value, &mut used);
                    }
                }
                if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                    let _ = collect_numeric_folders(&content_dir.join(stem), &mut used);
                }
            }
        }
    }

    Ok(used)
}

/// Collect numeric string IDs from a content array, if the value has one.
fn collect_bank_ids(bank: &Value, used: &mut HashSet<u64>) {
    if let Some(content) = bank.get("content").and_then(Value::as_array) {
        for item in content {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                if let Ok(number) = id.parse::<u64>() {
                    used.insert(number);
                }
            }
        }
    }
}

/// Reserve numeric folder names under one content-type directory. A missing
/// directory is normal; the caller decides whether other IO errors matter.
fn collect_numeric_folders(dir: &Path, used: &mut HashSet<u64>) -> Result<(), String> {
    match fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|error| {
                    format!(
                        "Could not inspect TMP2 question folders in {}: {error}",
                        dir.display()
                    )
                })?;
                if let Ok(number) = entry.file_name().to_string_lossy().parse::<u64>() {
                    used.insert(number);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "Could not inspect TMP2 question folders in {}: {error}",
                dir.display()
            ));
        }
    }
    Ok(())
}

/// Allocate game IDs above every known JSON ID and asset folder, skipping any
/// collision. Package prompt IDs never become path components.
fn allocate_ids(used: &HashSet<u64>, count: usize) -> Result<Vec<u64>, String> {
    let mut next = used
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| "Could not allocate a unique question ID.".to_string())?;
    let mut allocated = Vec::with_capacity(count);
    while allocated.len() < count {
        if next == 0 {
            next = 1;
        }
        if !used.contains(&next) {
            allocated.push(next);
        }
        next = next
            .checked_add(1)
            .ok_or_else(|| "Could not allocate a unique question ID.".to_string())?;
    }
    Ok(allocated)
}

/// Build the built-in test-mode pack. Identity is derived from the source pack
/// and the selected prompt so it is deterministic, safe, and never equal to the
/// source pack's ID. The selected prompt is repeated with fresh prompt IDs.
fn test_question_pack(
    source_pack_id: &str,
    source_pack_name: &str,
    prompt: &Prompt,
) -> QuestionPack {
    let spoken = spoken_text(prompt);
    let seed = format!(
        "{source_pack_id}\u{1f}{}\u{1f}{}\u{1f}{spoken}",
        prompt.id, prompt.text
    );
    let digest = store::hash_bytes(seed.as_bytes());
    let short = &digest[..16];

    let mut questions = Vec::with_capacity(TEST_POOL_SIZE);
    for index in 0..TEST_POOL_SIZE {
        let mut clone = prompt.clone();
        clone.id = format!("test-{short}-{index:02}");
        questions.push(clone);
    }

    let label = sanitized_label(source_pack_name);
    let name = if label.is_empty() {
        "Test Mode: test question".to_string()
    } else {
        format!("Test Mode: {label}")
    };

    QuestionPack {
        format: PACK_FORMAT.into(),
        version: PACK_VERSION,
        game: GAME_ID.into(),
        pack_id: format!("tmp2-test-{short}"),
        name,
        author: "Jackbox Studio test mode".into(),
        questions,
        extra: BTreeMap::new(),
    }
}

/// Keep the generated test pack label displayable even if the source name was
/// not validated yet (the rest of the draft pack may be incomplete).
fn sanitized_label(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    let trimmed = cleaned.trim();
    trimmed.chars().take(TEST_PACK_NAME_LIMIT).collect()
}

fn main_question(prompt: &Prompt, game_id: u64, spoken: &str) -> Value {
    json!({
        "id": game_id.to_string(),
        "text": prompt.text,
        "questionAudio": spoken,
        "choices": prompt
            .choices
            .iter()
            .map(|choice| json!({
                "text": choice.text,
                "correct": choice.correct,
            }))
            .collect::<Vec<_>>(),
        "introAudio": null,
        "outro": null,
    })
}

/// The 8-field sidecar the game reads for one question asset folder.
fn sidecar(spoken: &str) -> Value {
    json!({
        "fields": [
            { "t": "B", "v": "false", "n": "HasIntro" },
            { "t": "A", "v": "introAudio", "n": "Intro" },
            { "t": "B", "v": "true", "n": "HasQ" },
            { "t": "A", "v": "questionAudio", "n": "Q", "s": spoken },
            { "t": "B", "v": "false", "n": "HasPic" },
            { "t": "G", "v": "image", "n": "Pic" },
            { "t": "B", "v": "false", "n": "HasVamp" },
            { "t": "A", "v": "pictureVamp", "n": "Vamp" },
        ],
    })
}

/// Text the game should speak for a prompt. Use this when synthesising audio:
/// it is exactly what [`apply_pack`] writes into the main bank and the sidecar
/// caption.
pub fn spoken_text(prompt: &Prompt) -> String {
    match prompt.question_audio.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => value.to_string(),
        _ => prompt.text.trim().to_string(),
    }
}

fn validate_audio(pack: &QuestionPack, audio: &PromptAudioMap) -> Result<(), String> {
    for (index, prompt) in pack.questions.iter().enumerate() {
        let bytes = audio.get(&prompt.id).ok_or_else(|| {
            format!(
                "Question {} is missing generated audio. Synthesize the spoken questions before installing.",
                index + 1
            )
        })?;
        if !bytes.starts_with(b"OggS") || bytes.len() < MIN_OGG_BYTES {
            return Err(format!(
                "Question {} has invalid OGG audio. Expected a mono Ogg Vorbis file.",
                index + 1
            ));
        }
    }
    Ok(())
}

fn pack_fingerprint(pack: &QuestionPack) -> Result<String, String> {
    let bytes = serde_json::to_vec(pack)
        .map_err(|error| format!("Could not fingerprint the question pack: {error}"))?;
    Ok(store::hash_bytes(&bytes))
}

fn artifacts_all_match(assets_dir: &Path, artifacts: &[OwnedArtifact]) -> Result<bool, String> {
    for artifact in artifacts {
        if !store::artifact_dir_is_contained(artifact, assets_dir)
            || !store::artifact_matches(artifact)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn build_changed(state: &InstallState, game: &GameInstall) -> bool {
    match (&state.build_id, &game.build_id) {
        (Some(recorded), Some(current)) => recorded != current,
        _ => false,
    }
}

/// Re-read the Steam manifest for the final TOCTOU check. Manual installs with
/// no manifest recorded are left alone.
fn steam_state_unchanged(
    game: &GameInstall,
    expected_build: Option<&str>,
    expected_flags: Option<u32>,
) -> Result<bool, String> {
    if expected_build.is_none() && expected_flags.is_none() {
        return Ok(true);
    }
    let manifest = steam::discover_manifest(&game.root);
    let fresh_build = manifest.as_ref().and_then(|item| item.build_id.clone());
    let fresh_flags = manifest.as_ref().and_then(|item| item.state_flags);
    if expected_build.is_some() && fresh_build.as_deref() != expected_build {
        return Ok(false);
    }
    if expected_flags.is_some() && fresh_flags != expected_flags {
        return Ok(false);
    }
    if fresh_flags.map(|flags| flags & 4 == 0).unwrap_or(false) {
        return Ok(false);
    }
    Ok(true)
}

/// Undo an install that has not written the bank yet. Only the exact recorded
/// folders are removed/quarantined; the current bank is never touched.
fn rollback_uncommitted_install(
    app_data_dir: &Path,
    key: &str,
    assets_dir: &Path,
    artifacts: &[OwnedArtifact],
    message: &str,
) -> Result<InstallStatus, String> {
    match store::cleanup_artifacts(app_data_dir, key, assets_dir, artifacts) {
        Ok(_) => {
            store::remove_journal(app_data_dir, key).map_err(|error| {
                format!("{message} The launcher also could not clear its journal: {error}")
            })?;
            Err(message.to_string())
        }
        Err(error) => Err(format!(
            "{message} The launcher could not clean up its generated question folders: {error}"
        )),
    }
}

fn simulated_failure() -> String {
    "Simulated failure requested by a test.".into()
}
