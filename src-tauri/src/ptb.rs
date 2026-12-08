//! Cross-platform core for installing shareable Push the Button prompt packs.
//!
//! Push the Button keeps four append-only prompt pools in
//! `games/PushTheButton/content/`, one index `.jet` and one asset folder per
//! test type:
//!
//! * `PushTheButtonWritingTests` (episode 1402)
//! * `PushTheButtonDrawingTests` (episode 1404)
//! * `PushTheButtonRatingTests` (episode 1403)
//! * `PushTheButtonMoralityTests` (episode 1400)
//!
//! The flow mirrors the TMP2 installer but is deliberately namespaced:
//! launcher state lives under `<app data>/ptb/`, and one transaction covers all
//! four index files plus the generated item folders. Recovery compares hashes
//! and either completes or rolls back; generated folders are only removed when
//! they still match exactly what the launcher wrote, otherwise they are
//! quarantined.
//!
//! Steam discovery is a local copy of the TMP2 discovery rules because the
//! TMP2 module is intentionally private; the two installers nevertheless share
//! nothing on disk.

mod store;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use store::{
    Faults, PtbArtifact, PtbInstallLock, PtbJournal, PtbJournalFile, PtbJournalKind, PtbState,
};

use crate::{InstallProgress, ProgressFn};

const PACK_FORMAT: &str = "ptb-prompt-pack";
const PACK_VERSION: u32 = 1;
const GAME_ID: &str = "push-the-button";
/// Steam folder for the bundle that contains Push the Button.
const GAME_DIR_NAME: &str = "The Jackbox Party Pack 6";
/// Game content folder, relative to the bundle root.
const CONTENT_RELATIVE: &str = "games/PushTheButton/content";
const MANIFEST_FILE: &str = "manifest.jet";
const SIDECAR_FILE: &str = "data.jet";
const PROMPT_AUDIO_FILE: &str = "promptAudio.ogg";
const MIN_OGG_BYTES: usize = 27;
const MAX_PACK_BYTES: usize = 10 * 1024 * 1024;
const MAX_PROMPTS: usize = 300;
const MAX_ID_CHARS: usize = 128;
const MAX_DECOY_CHARS: usize = 35;
const MAX_SPOKEN_CHARS: usize = 500;
const DECOY_COUNT: usize = 3;
/// Game IDs must stay below 2^53 so they survive JSON number round trips.
const MAX_SAFE_ID: u64 = 1 << 53;

/// A shareable Push the Button prompt pack.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtbPack {
    pub format: String,
    pub version: u32,
    pub game: String,
    pub pack_id: String,
    pub name: String,
    pub author: String,
    pub prompts: Vec<PtbPrompt>,
    /// Forward-compatible package fields, preserved through import/edit/export.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One authored prompt. `decoys` is the three alien answers; for Morality they
/// are the three answer choices.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtbPrompt {
    pub id: String,
    pub kind: PtbTestKind,
    /// 0, 1 or 2.
    pub difficulty: u8,
    /// Text shown by the game.
    pub text: String,
    /// Text spoken by the game. Missing or empty means "speak `text`".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoken: Option<String>,
    pub decoys: Vec<String>,
    /// Forward-compatible prompt fields, preserved through import/edit/export.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// The four Push the Button test pools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PtbTestKind {
    Writing,
    Drawing,
    Rating,
    Morality,
}

impl PtbTestKind {
    /// Deterministic order used for every multi-file read/write.
    pub const ALL: [Self; 4] = [Self::Writing, Self::Drawing, Self::Rating, Self::Morality];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Writing => "writing",
            Self::Drawing => "drawing",
            Self::Rating => "rating",
            Self::Morality => "morality",
        }
    }

    pub fn from_slug(value: &str) -> Option<Self> {
        match value {
            "writing" => Some(Self::Writing),
            "drawing" => Some(Self::Drawing),
            "rating" => Some(Self::Rating),
            "morality" => Some(Self::Morality),
            _ => None,
        }
    }

    /// Content type name; also the item folder name.
    pub fn content_type(self) -> &'static str {
        match self {
            Self::Writing => "PushTheButtonWritingTests",
            Self::Drawing => "PushTheButtonDrawingTests",
            Self::Rating => "PushTheButtonRatingTests",
            Self::Morality => "PushTheButtonMoralityTests",
        }
    }

    /// Pool index file name inside the content folder.
    pub fn index_file(self) -> &'static str {
        match self {
            Self::Writing => "PushTheButtonWritingTests.jet",
            Self::Drawing => "PushTheButtonDrawingTests.jet",
            Self::Rating => "PushTheButtonRatingTests.jet",
            Self::Morality => "PushTheButtonMoralityTests.jet",
        }
    }

    /// Human label used in errors and the UI.
    pub fn pool_label(self) -> &'static str {
        match self {
            Self::Writing => "Writing",
            Self::Drawing => "Drawing",
            Self::Rating => "Rating",
            Self::Morality => "Morality",
        }
    }

    /// Episode ID stored at the root of the pool index.
    pub fn episode_id(self) -> i64 {
        match self {
            Self::Writing => 1402,
            Self::Drawing => 1404,
            Self::Rating => 1403,
            Self::Morality => 1400,
        }
    }

    /// Maximum characters for this pool's prompt text.
    pub fn prompt_limit(self) -> usize {
        match self {
            Self::Writing => 70,
            Self::Drawing => 55,
            Self::Rating => 105,
            Self::Morality => 127,
        }
    }
}

/// OGG Vorbis bytes keyed by `PtbPack.prompts[].id`. The caller synthesises
/// these before install; the core writes them as `promptAudio.ogg` next to
/// each generated sidecar.
pub type PtbAudioMap = HashMap<String, Vec<u8>>;

/// Per-pool entry counts read from the game indexes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PtbTypeCounts {
    pub writing: usize,
    pub drawing: usize,
    pub rating: usize,
    pub morality: usize,
}

/// Result handed to the UI after detection, inspection, install or restore.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PtbInstallStatus {
    pub game_root: String,
    pub per_type_counts: PtbTypeCounts,
    /// Prompt folders recorded by the launcher install record.
    pub custom_count: usize,
    pub installed: bool,
    pub pack_name: Option<String>,
    pub needs_attention: bool,
    pub backup_available: bool,
    pub game_build_id: Option<String>,
    /// Human-readable notes that do not by themselves block an action.
    pub warnings: Vec<String>,
}

/// Parsed game install.
struct PtbGameInstall {
    root: PathBuf,
    content_dir: PathBuf,
    build_id: Option<String>,
    state_flags: Option<u32>,
}

/// One pool index file, kept as both bytes and parsed JSON so unknown fields
/// survive an install.
struct PtbIndex {
    kind: PtbTestKind,
    path: PathBuf,
    bytes: Vec<u8>,
    value: Value,
}

impl PtbIndex {
    fn content_len(&self) -> usize {
        self.value
            .get("content")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0)
    }
}

struct PendingArtifact {
    prompt_id: String,
    kind: PtbTestKind,
    game_id: u64,
    dir: PathBuf,
    data_bytes: Vec<u8>,
    audio_bytes: Vec<u8>,
}

struct IndexUpdate {
    kind: PtbTestKind,
    path: PathBuf,
    original_bytes: Vec<u8>,
    target_bytes: Vec<u8>,
    target_hash: String,
}

/// How an install writes each covered pool's `content` array.
///
/// `Append` is the normal pack install: new rows are added and vanilla rows are
/// untouched. `ReplacePool` makes the generated rows the entire pool for every
/// pool the pack covers, so only the pack's prompts can be drawn. Both go
/// through the same journal/backup/TOCTOU transaction, and restore always
/// writes the original backup byte-for-byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PoolWrite {
    Append,
    ReplacePool,
}

pub fn parse_ptb_pack(contents: &str) -> Result<PtbPack, String> {
    if contents.len() > MAX_PACK_BYTES {
        return Err(format!(
            "This prompt pack is larger than the {} MiB import limit.",
            MAX_PACK_BYTES / (1024 * 1024)
        ));
    }
    let pack: PtbPack = serde_json::from_str(contents).map_err(|error| {
        format!("This file is not a valid Push the Button prompt pack: {error}")
    })?;
    validate_ptb_pack(&pack)?;
    Ok(pack)
}

pub fn export_ptb_pack(path: &Path, pack: &PtbPack) -> Result<(), String> {
    validate_ptb_pack(pack)?;
    let contents = serde_json::to_vec_pretty(pack)
        .map_err(|error| format!("Could not encode the prompt pack: {error}"))?;
    if contents.len() > MAX_PACK_BYTES {
        return Err(format!(
            "This prompt pack is larger than the {} MiB package limit.",
            MAX_PACK_BYTES / (1024 * 1024)
        ));
    }
    store::atomic_write(path, &contents)
}

pub fn validate_ptb_pack(pack: &PtbPack) -> Result<(), String> {
    if pack.format != PACK_FORMAT {
        return Err("This is not a Push the Button prompt pack.".into());
    }
    if pack.version != PACK_VERSION {
        return Err(format!(
            "This package uses format version {}. This launcher supports version {}.",
            pack.version, PACK_VERSION
        ));
    }
    if pack.game != GAME_ID {
        return Err("This prompt pack is for a different game.".into());
    }
    if !valid_safe_id(&pack.pack_id) {
        return Err(format!(
            "This prompt pack needs a package ID of at most {MAX_ID_CHARS} letters, numbers, dots, dashes or underscores."
        ));
    }
    if pack.name.trim().is_empty() {
        return Err("Give the prompt pack a name before exporting or installing it.".into());
    }
    if !valid_text(&pack.name) {
        return Err("The prompt pack name contains unsupported control characters.".into());
    }
    if !valid_text(&pack.author) {
        return Err("The prompt pack author contains unsupported control characters.".into());
    }
    if pack.prompts.is_empty() {
        return Err("Add at least one prompt before exporting or installing the pack.".into());
    }
    if pack.prompts.len() > MAX_PROMPTS {
        return Err(format!(
            "A prompt pack may contain at most {MAX_PROMPTS} prompts."
        ));
    }

    let mut ids = HashSet::new();
    for (index, prompt) in pack.prompts.iter().enumerate() {
        validate_prompt(prompt, index)?;
        if !ids.insert(prompt.id.as_str()) {
            return Err(format!(
                "{} has a duplicate package ID.",
                prompt_label(prompt, index)
            ));
        }
    }
    Ok(())
}

fn validate_prompt(prompt: &PtbPrompt, index: usize) -> Result<(), String> {
    let label = prompt_label(prompt, index);
    if !valid_safe_id(&prompt.id) {
        return Err(format!(
            "{label} needs a package ID of at most {MAX_ID_CHARS} letters, numbers, dots, dashes or underscores."
        ));
    }
    if prompt.difficulty > 2 {
        return Err(format!(
            "{label} has difficulty {}. Use 0, 1 or 2.",
            prompt.difficulty
        ));
    }
    if prompt.text.trim().is_empty() {
        return Err(format!("{label} needs a prompt."));
    }
    let limit = prompt.kind.prompt_limit();
    if !valid_text(&prompt.text) || prompt.text.chars().count() > limit {
        return Err(format!(
            "{label} has text longer than {limit} characters or containing control characters."
        ));
    }
    if let Some(spoken) = &prompt.spoken {
        if !valid_text(spoken) || spoken.chars().count() > MAX_SPOKEN_CHARS {
            return Err(format!(
                "{label} has spoken text longer than {MAX_SPOKEN_CHARS} characters or containing control characters."
            ));
        }
    }
    if prompt.decoys.len() != DECOY_COUNT {
        return Err(if prompt.kind == PtbTestKind::Morality {
            format!("{label} needs exactly three answer choices.")
        } else {
            format!("{label} needs exactly three decoy prompts.")
        });
    }
    let mut seen = HashSet::new();
    for decoy in &prompt.decoys {
        if decoy.trim().is_empty() {
            return Err(format!(
                "{label} needs text for all three {}.",
                if prompt.kind == PtbTestKind::Morality {
                    "answer choices"
                } else {
                    "decoys"
                }
            ));
        }
        if !valid_text(decoy) || decoy.chars().count() > MAX_DECOY_CHARS {
            return Err(format!(
                "{label} has a {} longer than {MAX_DECOY_CHARS} characters or containing control characters.",
                if prompt.kind == PtbTestKind::Morality {
                    "answer choice"
                } else {
                    "decoy"
                }
            ));
        }
        if !seen.insert(decoy.trim()) {
            return Err(format!(
                "{label} has duplicate {}. Make all three distinct.",
                if prompt.kind == PtbTestKind::Morality {
                    "answer choices"
                } else {
                    "decoys"
                }
            ));
        }
    }
    Ok(())
}

fn prompt_label(prompt: &PtbPrompt, index: usize) -> String {
    format!(
        "{} prompt {} ({})",
        prompt.kind.pool_label(),
        index + 1,
        prompt.id
    )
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

/// Text the game should speak for a prompt. Use this when synthesising audio:
/// it is exactly what [`apply_ptb_pack`] writes into the sidecar caption.
pub fn spoken_text(prompt: &PtbPrompt) -> String {
    match prompt.spoken.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => value.to_string(),
        _ => prompt.text.trim().to_string(),
    }
}

pub fn detect_ptb_install(app_data_dir: &Path) -> Result<Option<PtbInstallStatus>, String> {
    detect_ptb_in_roots(&steam::steam_roots(), app_data_dir)
}

pub(crate) fn detect_ptb_in_roots(
    steam_roots: &[PathBuf],
    app_data_dir: &Path,
) -> Result<Option<PtbInstallStatus>, String> {
    let mut first_valid = None;
    let mut failures = Vec::new();
    for candidate in steam::install_candidates(steam_roots) {
        match inspect_ptb_install(&candidate.to_string_lossy(), app_data_dir) {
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
            "Found Push the Button install folders but none could be read safely. {}",
            failures.join(" | ")
        ));
    }
    Ok(None)
}

pub fn inspect_ptb_install(path: &str, app_data_dir: &Path) -> Result<PtbInstallStatus, String> {
    let game = resolve_game(path)?;
    let key = store::install_key(&game.root);
    let _lock = PtbInstallLock::acquire(app_data_dir, &key)?;

    let mut warnings = Vec::new();
    let mut recovery_failed = false;
    if let Err(error) = recover_pending(&game, app_data_dir, &key) {
        recovery_failed = true;
        warnings.push(error);
    }
    inspect_resolved(&game, app_data_dir, &key, warnings, recovery_failed)
}

pub fn apply_ptb_pack(
    path: &str,
    pack: &PtbPack,
    audio_ogg_by_prompt_id: &PtbAudioMap,
    app_data_dir: &Path,
) -> Result<PtbInstallStatus, String> {
    apply_ptb_pack_with_faults(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        Faults::default(),
    )
}

/// Append-mode install that reports progress to `progress`.
pub fn apply_ptb_pack_with_progress(
    path: &str,
    pack: &PtbPack,
    audio_ogg_by_prompt_id: &PtbAudioMap,
    app_data_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<PtbInstallStatus, String> {
    apply_ptb_pack_mode(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        Faults::default(),
        PoolWrite::Append,
        progress,
    )
}

/// Install `pack` by replacing each covered pool's content with the pack's
/// prompts. A pool the pack does not cover keeps its entire vanilla content.
///
/// Replace mode requires at least one prompt at difficulty 0, 1 and 2 for
/// every pool it covers: the game plays all three phases and crashes when a
/// pool has no eligible entry for one of them. Restore brings the vanilla
/// bytes back exactly like an append install.
pub fn apply_ptb_pack_replace(
    path: &str,
    pack: &PtbPack,
    audio_ogg_by_prompt_id: &PtbAudioMap,
    app_data_dir: &Path,
) -> Result<PtbInstallStatus, String> {
    apply_ptb_pack_replace_with_faults(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        Faults::default(),
    )
}

/// Replace-mode install that reports progress to `progress`.
pub fn apply_ptb_pack_replace_with_progress(
    path: &str,
    pack: &PtbPack,
    audio_ogg_by_prompt_id: &PtbAudioMap,
    app_data_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<PtbInstallStatus, String> {
    apply_ptb_pack_mode(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        Faults::default(),
        PoolWrite::ReplacePool,
        progress,
    )
}

pub(crate) fn apply_ptb_pack_with_faults(
    path: &str,
    pack: &PtbPack,
    audio_ogg_by_prompt_id: &PtbAudioMap,
    app_data_dir: &Path,
    faults: Faults,
) -> Result<PtbInstallStatus, String> {
    apply_ptb_pack_mode(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        faults,
        PoolWrite::Append,
        &|_| {},
    )
}

pub(crate) fn apply_ptb_pack_replace_with_faults(
    path: &str,
    pack: &PtbPack,
    audio_ogg_by_prompt_id: &PtbAudioMap,
    app_data_dir: &Path,
    faults: Faults,
) -> Result<PtbInstallStatus, String> {
    apply_ptb_pack_mode(
        path,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        faults,
        PoolWrite::ReplacePool,
        &|_| {},
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_ptb_pack_mode(
    path: &str,
    pack: &PtbPack,
    audio_ogg_by_prompt_id: &PtbAudioMap,
    app_data_dir: &Path,
    faults: Faults,
    pool_write: PoolWrite,
    progress: ProgressFn<'_>,
) -> Result<PtbInstallStatus, String> {
    validate_ptb_pack(pack)?;
    validate_audio(pack, audio_ogg_by_prompt_id)?;
    if pool_write == PoolWrite::ReplacePool {
        validate_replace_coverage(pack)?;
    }
    let game = resolve_game(path)?;
    let key = store::install_key(&game.root);
    let _lock = PtbInstallLock::acquire(app_data_dir, &key)?;

    let result = apply_locked(
        &game,
        &key,
        pack,
        audio_ogg_by_prompt_id,
        app_data_dir,
        faults,
        pool_write,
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

fn difficulty_label(phase: usize) -> &'static str {
    match phase {
        0 => "Easy",
        1 => "Medium",
        _ => "Hard",
    }
}

/// Replace mode clears each covered pool, so every phase the game can request
/// must keep at least one eligible entry. Every game plays Easy, Medium and
/// Hard, and the runtime dereferences the first match without checking for an
/// empty list. Morality additionally needs `difficulty == phase` and
/// `x == false`, which generated records always satisfy.
fn validate_replace_coverage(pack: &PtbPack) -> Result<(), String> {
    let mut covered: BTreeMap<PtbTestKind, [bool; 3]> = BTreeMap::new();
    for prompt in &pack.prompts {
        if let Some(phases) = covered.get_mut(&prompt.kind) {
            if let Some(seen) = phases.get_mut(prompt.difficulty as usize) {
                *seen = true;
            }
        } else {
            let mut phases = [false; 3];
            if let Some(seen) = phases.get_mut(prompt.difficulty as usize) {
                *seen = true;
            }
            covered.insert(prompt.kind, phases);
        }
    }
    for (kind, phases) in covered {
        for (phase, present) in phases.iter().enumerate() {
            if !present {
                return Err(format!(
                    "This pack replaces the {} pool but has no {} prompt (difficulty {phase}). Add at least one prompt at each difficulty, or the game can run out of prompts and crash.",
                    kind.pool_label(),
                    difficulty_label(phase)
                ));
            }
        }
    }
    Ok(())
}

pub fn restore_ptb_pack(path: &str, app_data_dir: &Path) -> Result<PtbInstallStatus, String> {
    restore_ptb_pack_with_faults(path, app_data_dir, Faults::default())
}

pub(crate) fn restore_ptb_pack_with_faults(
    path: &str,
    app_data_dir: &Path,
    faults: Faults,
) -> Result<PtbInstallStatus, String> {
    let game = resolve_game(path)?;
    let key = store::install_key(&game.root);
    let _lock = PtbInstallLock::acquire(app_data_dir, &key)?;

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
    game: &PtbGameInstall,
    key: &str,
    pack: &PtbPack,
    audio: &PtbAudioMap,
    app_data_dir: &Path,
    faults: Faults,
    pool_write: PoolWrite,
    progress: ProgressFn<'_>,
) -> Result<PtbInstallStatus, String> {
    recover_pending(game, app_data_dir, key)?;

    if let Some(flags) = game.state_flags {
        if flags & 4 == 0 {
            return Err(format!(
                "Steam reports that The Jackbox Party Pack 6 is not fully installed (StateFlags {flags}). Finish any update before applying a pack."
            ));
        }
    }

    let mut indexes = read_all_indexes(&game.content_dir)?;
    let mut warnings = Vec::new();

    if let Some(state) = store::read_state(app_data_dir, key)? {
        validate_state_paths(&state, game)?;
        if build_changed(&state, game) {
            return Err(
                "The game was updated since this pack was applied. The launcher will not overwrite it; verify the game files first."
                    .into(),
            );
        }

        let classification = classify_state(&state, &indexes)?;
        if classification.all_original() {
            // The indexes are already original (for example a manual restore),
            // but launcher folders may remain. Clean our own folders and go on.
            warnings.extend(store::cleanup_artifacts(
                app_data_dir,
                key,
                &game.content_dir,
                &state.artifacts,
            )?);
            store::remove_state(app_data_dir, key)?;
        } else if classification.all_installed() {
            if state.pack_id != pack.pack_id {
                return Err(
                    "A different prompt pack is already applied. Restore the game before applying another pack."
                        .into(),
                );
            }
            let same_mode = state.replace_mode == (pool_write == PoolWrite::ReplacePool);
            let same_content = state.pack_hash == pack_fingerprint(pack)?;
            if same_mode
                && same_content
                && artifacts_all_match(&game.content_dir, &state.artifacts)?
            {
                return inspect_resolved(game, app_data_dir, key, warnings, false);
            }
            // Re-applying the same pack (edited prompts, another prompt count
            // or a mode switch) first undoes the previous install exactly like
            // Restore would: indexes come back from the verified backups and
            // only recorded folders are removed (changed ones are
            // quarantined). Then the fresh install runs below with its own
            // journal. If this step fails the error is returned and no new
            // install starts.
            let restored = restore_locked(game, key, app_data_dir, Faults::default())?;
            warnings.extend(restored.warnings);
            indexes = read_all_indexes(&game.content_dir)?;
        } else {
            return Err(
                "The Push the Button pool indexes changed outside the launcher or are in a mixed state. Restore the game before applying a pack."
                    .into(),
            );
        }
    }

    let used = used_ids(&indexes, &game.content_dir)?;
    let high_water = store::read_high_water(app_data_dir)?;
    let (allocated, last_id) = allocate_ids(&used, high_water, pack.prompts.len())?;

    let mut pending = Vec::with_capacity(pack.prompts.len());
    for (index, prompt) in pack.prompts.iter().enumerate() {
        let game_id = allocated[index];
        let audio_bytes = audio
            .get(&prompt.id)
            .map(Vec::as_slice)
            .ok_or_else(|| format!("Prompt {} is missing generated audio.", index + 1))?;
        let dir = game
            .content_dir
            .join(prompt.kind.content_type())
            .join(game_id.to_string());
        if dir.exists() {
            return Err(format!(
                "The game already has a {} folder named {game_id}. Nothing was changed.",
                prompt.kind.pool_label()
            ));
        }
        pending.push(PendingArtifact {
            prompt_id: prompt.id.clone(),
            kind: prompt.kind,
            game_id,
            dir,
            data_bytes: build_sidecar(prompt)?,
            audio_bytes: audio_bytes.to_vec(),
        });
    }

    let mut updates = Vec::new();
    for kind in PtbTestKind::ALL {
        let index_file = indexes
            .iter()
            .find(|index| index.kind == kind)
            .ok_or_else(|| format!("The {} pool index is missing.", kind.pool_label()))?;
        let mut value = index_file.value.clone();
        let content = value
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| {
                format!(
                    "The {} pool index does not have a content array.",
                    kind.pool_label()
                )
            })?;
        let mut generated = Vec::new();
        for (prompt_index, prompt) in pack.prompts.iter().enumerate() {
            if prompt.kind == kind {
                generated.push(build_index_record(prompt, allocated[prompt_index]));
            }
        }
        if generated.is_empty() {
            // An uncovered pool keeps its entire vanilla content. In replace
            // mode clearing it would leave some phase with an empty list and
            // crash the game, so it is not touched or journaled at all.
            continue;
        }
        match pool_write {
            PoolWrite::Append => content.extend(generated),
            PoolWrite::ReplacePool => {
                content.clear();
                content.extend(generated);
            }
        }
        let target_bytes = serde_json::to_vec_pretty(&value).map_err(|error| {
            format!(
                "Could not build the {} pool index: {error}",
                kind.pool_label()
            )
        })?;
        let target_hash = store::hash_bytes(&target_bytes);
        updates.push(IndexUpdate {
            kind,
            path: index_file.path.clone(),
            original_bytes: index_file.bytes.clone(),
            target_bytes,
            target_hash,
        });
    }

    let mut journal_files = Vec::with_capacity(updates.len());
    progress(InstallProgress {
        stage: "backup",
        current: 0,
        total: updates.len() as u32,
    });
    for update in &updates {
        let (backup_file, original_hash) = store::ensure_backup(
            app_data_dir,
            key,
            update.kind.slug(),
            &update.original_bytes,
        )?;
        journal_files.push(PtbJournalFile {
            kind: update.kind.slug().into(),
            path: store::path_string(&update.path),
            before_hash: original_hash,
            after_hash: update.target_hash.clone(),
            backup_file: Some(store::path_string(&backup_file)),
        });
    }

    let artifacts: Vec<PtbArtifact> = pending
        .iter()
        .map(|item| PtbArtifact {
            prompt_id: item.prompt_id.clone(),
            kind: item.kind.slug().into(),
            game_id: item.game_id.to_string(),
            dir: store::path_string(&item.dir),
            data_hash: store::hash_bytes(&item.data_bytes),
            audio_hash: store::hash_bytes(&item.audio_bytes),
        })
        .collect();

    let journal = PtbJournal {
        schema: store::STATE_SCHEMA,
        kind: PtbJournalKind::Install,
        install_key: key.to_string(),
        game_root: store::path_string(&game.root),
        content_dir: store::path_string(&game.content_dir),
        pack_id: Some(pack.pack_id.clone()),
        pack_name: Some(pack.name.clone()),
        pack_hash: Some(pack_fingerprint(pack)?),
        build_id: game.build_id.clone(),
        files: journal_files,
        artifacts,
        conservative_cleanup: false,
        replace_mode: pool_write == PoolWrite::ReplacePool,
        created_at: store::unix_now(),
    };
    store::write_journal(app_data_dir, key, &journal)?;
    store::write_high_water(app_data_dir, last_id)?;

    for (position, item) in pending.iter().enumerate() {
        ensure_type_dir(
            item.dir
                .parent()
                .ok_or_else(|| "Could not determine the prompt folder's parent.".to_string())?,
        )?;
        fs::create_dir(&item.dir).map_err(|error| {
            format!(
                "Could not create the prompt folder {}: {error}",
                item.dir.display()
            )
        })?;
        store::atomic_write(&item.dir.join(SIDECAR_FILE), &item.data_bytes)?;
        store::atomic_write(&item.dir.join(PROMPT_AUDIO_FILE), &item.audio_bytes)?;
        progress(InstallProgress {
            stage: "artifacts",
            current: position as u32 + 1,
            total: pending.len() as u32,
        });
        if faults.fail_after_artifacts == Some(position + 1) {
            return Err(simulated_failure());
        }
    }

    if faults.fail_before_index_commit {
        return Err(simulated_failure());
    }
    if let Some((position, replacement)) = faults.replace_index_before_commit {
        if let Some(update) = updates.get(position) {
            fs::write(&update.path, replacement.as_bytes()).map_err(|error| {
                format!(
                    "Could not simulate an external pool index change at {}: {error}",
                    update.path.display()
                )
            })?;
        }
    }
    if !steam_state_unchanged(game, game.build_id.as_deref(), game.state_flags)? {
        return Err(
            "The game's Steam install state changed while the pack was being prepared. No pack was installed."
                .into(),
        );
    }

    // Commit each index only after re-reading it. A mismatch means another
    // program touched it; the journal is kept so recovery can classify it.
    let mut written = 0;
    let index_total = updates.len() as u32;
    for (position, update) in updates.iter().enumerate() {
        let fresh = fs::read(&update.path).map_err(|error| {
            format!(
                "Could not re-read the {} pool index {} before installing: {error}",
                update.kind.pool_label(),
                update.path.display()
            )
        })?;
        if fresh == update.target_bytes {
            progress(InstallProgress {
                stage: "indexes",
                current: position as u32 + 1,
                total: index_total,
            });
            continue;
        }
        if fresh != update.original_bytes {
            return Err(format!(
                "The {} pool index changed while the pack was being prepared. That index was left untouched; no pack was installed.",
                update.kind.pool_label()
            ));
        }
        store::atomic_write(&update.path, &update.target_bytes)
            .map_err(|error| format!("{error} Close Push the Button and try again."))?;
        written += 1;
        progress(InstallProgress {
            stage: "indexes",
            current: position as u32 + 1,
            total: index_total,
        });
        if faults.fail_after_index_writes == Some(written) {
            return Err(simulated_failure());
        }
    }

    for update in &updates {
        if store::hash_file(&update.path)? != update.target_hash {
            return Err(format!(
                "The {} pool index did not verify after writing. The launcher journal was kept for recovery.",
                update.kind.pool_label()
            ));
        }
    }

    if faults.fail_after_commit {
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
    game: &PtbGameInstall,
    key: &str,
    app_data_dir: &Path,
    faults: Faults,
) -> Result<PtbInstallStatus, String> {
    recover_pending(game, app_data_dir, key)?;

    let state = store::read_state(app_data_dir, key)?.ok_or_else(|| {
        "There is no launcher-managed Push the Button pack to restore for this install.".to_string()
    })?;
    validate_state_paths(&state, game)?;

    let mut statuses = Vec::with_capacity(state.files.len());
    for file in &state.files {
        let kind = kind_from_slug(&file.kind)?;
        let path = expected_index_path(&game.content_dir, kind);
        if !store::is_regular_file(&path) {
            return Err(format!(
                "The {} pool index is missing or not a regular file: {}",
                kind.pool_label(),
                path.display()
            ));
        }
        let current_hash = store::hash_file(&path)?;
        let status = if current_hash == file.original_hash {
            FileState::Original
        } else if current_hash == file.installed_hash {
            FileState::Installed
        } else {
            FileState::Other
        };
        statuses.push((file.clone(), kind, path, current_hash, status));
    }

    if statuses
        .iter()
        .any(|(_, _, _, _, status)| *status == FileState::Other)
    {
        return Err(
            "A Push the Button pool index changed outside the launcher. It was not overwritten; the launcher backup is still available."
                .into(),
        );
    }

    let all_original = statuses
        .iter()
        .all(|(_, _, _, _, status)| *status == FileState::Original);

    let journal = PtbJournal {
        schema: store::STATE_SCHEMA,
        kind: PtbJournalKind::Restore,
        install_key: key.to_string(),
        game_root: store::path_string(&game.root),
        content_dir: store::path_string(&game.content_dir),
        pack_id: Some(state.pack_id.clone()),
        pack_name: Some(state.pack_name.clone()),
        pack_hash: Some(state.pack_hash.clone()),
        build_id: state.build_id.clone(),
        files: state
            .files
            .iter()
            .map(|file| PtbJournalFile {
                kind: file.kind.clone(),
                path: file.path.clone(),
                before_hash: file.installed_hash.clone(),
                after_hash: file.original_hash.clone(),
                backup_file: file.backup_file.clone(),
            })
            .collect(),
        artifacts: state.artifacts.clone(),
        conservative_cleanup: all_original,
        replace_mode: state.replace_mode,
        created_at: store::unix_now(),
    };

    if all_original {
        // Never write an older backup across a build change. Only delete
        // folders that still match the exact recorded files.
        store::write_journal(app_data_dir, key, &journal)?;
        let cleanup = store::cleanup_artifacts_conservative(&game.content_dir, &state.artifacts)?;
        if cleanup.leftovers == 0 {
            store::remove_state(app_data_dir, key)?;
        }
        store::remove_journal(app_data_dir, key)?;
        let mut warnings = cleanup.warnings;
        if cleanup.leftovers > 0 {
            warnings.push(format!(
                "Kept the install record because {} launcher-recorded prompt folder(s) were left in place for review. Restore can be retried after they are resolved.",
                cleanup.leftovers
            ));
        }
        return inspect_resolved(game, app_data_dir, key, warnings, false);
    }

    if build_changed(&state, game) {
        return Err(
            "The game was updated after this pack was applied. Restore is blocked so an updated or differently modified game is not overwritten."
                .into(),
        );
    }

    let mut backups: HashMap<PtbTestKind, Vec<u8>> = HashMap::new();
    for (file, kind, _, _, status) in &statuses {
        if *status != FileState::Installed {
            continue;
        }
        let backup = file.backup_file.as_deref().ok_or_else(|| {
            "The launcher record is missing its original pool index backup.".to_string()
        })?;
        if !store::backup_is_owned(app_data_dir, key, backup) {
            return Err(
                "The launcher's original pool index backup is outside the launcher data folder; the game was not modified."
                    .into(),
            );
        }
        let bytes = fs::read(backup).map_err(|error| {
            format!("Could not read the launcher's original pool index backup: {error}")
        })?;
        if store::hash_bytes(&bytes) != file.original_hash {
            return Err(
                "The launcher's original pool index backup changed and cannot be trusted; the game was not modified."
                    .into(),
            );
        }
        backups.insert(*kind, bytes);
    }

    store::write_journal(app_data_dir, key, &journal)?;

    if faults.fail_before_restore_index {
        return Err(simulated_failure());
    }
    if let Some((position, replacement)) = faults.replace_index_before_restore_commit {
        if let Some((_, _, path, _, _)) = statuses.get(position) {
            fs::write(path, replacement.as_bytes()).map_err(|error| {
                format!(
                    "Could not simulate an external pool index change at {}: {error}",
                    path.display()
                )
            })?;
        }
    }
    if !steam_state_unchanged(game, state.build_id.as_deref(), game.state_flags)? {
        store::remove_journal(app_data_dir, key)?;
        return Err(
            "The game's Steam install state changed while the launcher was preparing the restore. The game's current pool indexes were left untouched."
                .into(),
        );
    }

    let mut restored = 0;
    for (file, kind, path, current_hash, status) in &statuses {
        if *status != FileState::Installed {
            continue;
        }
        let fresh = fs::read(path).map_err(|error| {
            format!(
                "Could not re-read the {} pool index {} before restoring: {error}",
                kind.pool_label(),
                path.display()
            )
        })?;
        let fresh_hash = store::hash_bytes(&fresh);
        if fresh_hash == file.original_hash {
            continue;
        }
        if fresh_hash != *current_hash {
            return Err(format!(
                "The {} pool index changed while the launcher was preparing the restore. That index was left untouched.",
                kind.pool_label()
            ));
        }
        let backup = backups.get(kind).ok_or_else(|| {
            "The launcher record is missing its original pool index backup.".to_string()
        })?;
        store::atomic_write(path, backup)
            .map_err(|error| format!("{error} Close Push the Button and try again."))?;
        restored += 1;
        if faults.fail_after_restore_index == Some(restored) {
            return Err(simulated_failure());
        }
    }

    for (file, kind, path, _, _) in &statuses {
        if store::hash_file(path)? != file.original_hash {
            return Err(format!(
                "The {} pool index did not verify after restoring. The launcher journal was kept for recovery.",
                kind.pool_label()
            ));
        }
    }

    let warnings =
        store::cleanup_artifacts(app_data_dir, key, &game.content_dir, &state.artifacts)?;
    store::remove_state(app_data_dir, key)?;
    store::remove_journal(app_data_dir, key)?;
    inspect_resolved(game, app_data_dir, key, warnings, false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileState {
    Original,
    Installed,
    Other,
}

/// Classification of one journal file during recovery. `Done` means the file
/// already holds the transaction's goal, `Pending` means it still holds the
/// starting bytes, and `Conflict` means a third party changed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveryState {
    Done,
    Pending,
    Conflict,
}

struct Classification {
    states: Vec<FileState>,
}

impl Classification {
    fn all_original(&self) -> bool {
        !self.states.is_empty()
            && self
                .states
                .iter()
                .all(|state| *state == FileState::Original)
    }

    fn all_installed(&self) -> bool {
        !self.states.is_empty()
            && self
                .states
                .iter()
                .all(|state| *state == FileState::Installed)
    }
}

fn classify_state(state: &PtbState, indexes: &[PtbIndex]) -> Result<Classification, String> {
    if state.files.is_empty() {
        return Err("The launcher install record is incomplete.".into());
    }
    let hashes: HashMap<PtbTestKind, String> = indexes
        .iter()
        .map(|index| (index.kind, store::hash_bytes(&index.bytes)))
        .collect();
    let mut states = Vec::with_capacity(state.files.len());
    for file in &state.files {
        let kind = kind_from_slug(&file.kind)?;
        let current = hashes
            .get(&kind)
            .ok_or_else(|| format!("The {} pool index is missing.", kind.pool_label()))?;
        states.push(if *current == file.original_hash {
            FileState::Original
        } else if *current == file.installed_hash {
            FileState::Installed
        } else {
            FileState::Other
        });
    }
    Ok(Classification { states })
}

fn inspect_resolved(
    game: &PtbGameInstall,
    app_data_dir: &Path,
    key: &str,
    mut warnings: Vec<String>,
    recovery_failed: bool,
) -> Result<PtbInstallStatus, String> {
    let indexes = read_all_indexes(&game.content_dir)?;
    let per_type_counts = counts_from_indexes(&indexes);
    let hashes: HashMap<PtbTestKind, String> = indexes
        .iter()
        .map(|index| (index.kind, store::hash_bytes(&index.bytes)))
        .collect();

    let state = match store::read_state(app_data_dir, key) {
        Ok(state) => state,
        Err(error) => {
            warnings.push(error);
            return Ok(build_status(
                game,
                per_type_counts,
                0,
                false,
                None,
                true,
                false,
                warnings,
            ));
        }
    };

    let mut needs_attention = recovery_failed;
    let mut installed = false;
    let mut pack_name = None;
    let mut custom_count = 0;
    let mut backup_available = false;

    if let Some(state) = &state {
        custom_count = state.artifacts.len();
        backup_available = !state.files.is_empty()
            && state.files.iter().all(|file| {
                file.backup_file
                    .as_deref()
                    .map(|path| Path::new(path).is_file())
                    .unwrap_or(false)
            });
        if !backup_available {
            needs_attention = true;
            warnings.push(
                "The launcher's original pool index backup is missing, so this install cannot be restored."
                    .into(),
            );
        }

        if !store::paths_match(&state.content_dir, &game.content_dir)
            || !store::paths_match(&state.game_root, &game.root)
            || validate_artifact_paths(&state.artifacts, &game.content_dir).is_err()
        {
            needs_attention = true;
            warnings
                .push("The launcher record points at a different Push the Button install.".into());
        } else if state.files.is_empty() {
            needs_attention = true;
            warnings.push("The launcher install record is incomplete.".into());
        } else if build_changed(state, game) {
            needs_attention = true;
            warnings.push(
                "The game was updated after this pack was applied. Restore is blocked until the recorded build matches again."
                    .into(),
            );
        } else {
            let mut any_installed = false;
            let mut any_original = false;
            let mut any_other = false;
            for file in &state.files {
                match kind_from_slug(&file.kind) {
                    Ok(kind) => match hashes.get(&kind) {
                        Some(current) if *current == file.installed_hash => any_installed = true,
                        Some(current) if *current == file.original_hash => any_original = true,
                        _ => any_other = true,
                    },
                    Err(_) => any_other = true,
                }
            }
            if any_other {
                needs_attention = true;
                warnings.push(
                    "A Push the Button pool index changed outside the launcher. It will not be overwritten automatically."
                        .into(),
                );
            } else if any_installed && !any_original {
                let missing = artifacts_missing(&state.artifacts)?;
                if missing == 0 && !recovery_failed {
                    installed = true;
                    pack_name = Some(state.pack_name.clone());
                } else {
                    needs_attention = true;
                    warnings.push(format!(
                        "{missing} launcher-generated prompt folder(s) are missing or changed."
                    ));
                }
            } else if any_original && !any_installed {
                needs_attention = true;
                warnings.push(
                    "The pool indexes are already original, but launcher-generated prompt folders remain. Restore removes only folders that still match the launcher's files and leaves changed folders in place."
                        .into(),
                );
            } else {
                needs_attention = true;
                warnings.push(
                    "The Push the Button pool indexes are in a mixed state (some restored, some installed). Restore completes the remaining pools."
                        .into(),
                );
            }
        }
    }

    Ok(build_status(
        game,
        per_type_counts,
        custom_count,
        installed,
        pack_name,
        needs_attention,
        backup_available,
        warnings,
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_status(
    game: &PtbGameInstall,
    per_type_counts: PtbTypeCounts,
    custom_count: usize,
    installed: bool,
    pack_name: Option<String>,
    needs_attention: bool,
    backup_available: bool,
    warnings: Vec<String>,
) -> PtbInstallStatus {
    PtbInstallStatus {
        game_root: store::path_string(&game.root),
        per_type_counts,
        custom_count,
        installed,
        pack_name,
        needs_attention,
        backup_available,
        game_build_id: game.build_id.clone(),
        warnings,
    }
}

fn counts_from_indexes(indexes: &[PtbIndex]) -> PtbTypeCounts {
    let mut counts = PtbTypeCounts::default();
    for index in indexes {
        let count = index.content_len();
        match index.kind {
            PtbTestKind::Writing => counts.writing = count,
            PtbTestKind::Drawing => counts.drawing = count,
            PtbTestKind::Rating => counts.rating = count,
            PtbTestKind::Morality => counts.morality = count,
        }
    }
    counts
}

fn recover_pending(game: &PtbGameInstall, app_data_dir: &Path, key: &str) -> Result<(), String> {
    let Some(journal) = store::read_journal(app_data_dir, key)? else {
        return Ok(());
    };
    if journal.install_key != key {
        return Err("A pending launcher operation belongs to a different install.".into());
    }
    if !store::paths_match(&journal.content_dir, &game.content_dir)
        || !store::paths_match(&journal.game_root, &game.root)
    {
        return Err(
            "A pending launcher operation belongs to a different Push the Button install.".into(),
        );
    }
    validate_artifact_paths(&journal.artifacts, &game.content_dir)?;

    let mut files = Vec::with_capacity(journal.files.len());
    for file in &journal.files {
        let kind = kind_from_slug(&file.kind)?;
        let path = expected_index_path(&game.content_dir, kind);
        if !store::paths_match(&file.path, &path) {
            return Err("A pending launcher operation references an unexpected pool index.".into());
        }
        if !store::is_regular_file(&path) {
            return Err(
                "A previous launcher operation was interrupted and a Push the Button pool index is missing."
                    .into(),
            );
        }
        let current_hash = store::hash_file(&path)?;
        let state = if current_hash == file.after_hash {
            RecoveryState::Done
        } else if current_hash == file.before_hash {
            RecoveryState::Pending
        } else {
            RecoveryState::Conflict
        };
        files.push((file.clone(), kind, path, state));
    }

    if files
        .iter()
        .any(|(_, _, _, state)| *state == RecoveryState::Conflict)
    {
        return Err(
            "A previous launcher operation was interrupted and a Push the Button pool index no longer matches. The journal was kept for manual recovery."
                .into(),
        );
    }

    match journal.kind {
        PtbJournalKind::Install => {
            let all_done = files
                .iter()
                .all(|(_, _, _, state)| *state == RecoveryState::Done);
            if all_done && artifacts_all_match(&game.content_dir, &journal.artifacts)? {
                return store::finalize_install(&journal, app_data_dir, key);
            }

            // Roll back every index this install already wrote. Artifacts are
            // cleaned conservatively: a folder the launcher did not create is
            // never moved into quarantine.
            for (file, _, _, state) in &files {
                if *state != RecoveryState::Done {
                    continue;
                }
                let backup = file.backup_file.as_deref().ok_or_else(|| {
                    "The pending install record is missing its original index backup.".to_string()
                })?;
                if !store::backup_is_owned(app_data_dir, key, backup) {
                    return Err(
                        "A pending install's backup path is outside the launcher data folder. The game was left untouched."
                            .into(),
                    );
                }
                let bytes = fs::read(backup).map_err(|error| {
                    format!("A pending install's backup could not be read: {error}")
                })?;
                if store::hash_bytes(&bytes) != file.before_hash {
                    return Err(
                        "A pending install's backup changed. The game was left untouched and the journal kept."
                            .into(),
                    );
                }
                store::atomic_write(Path::new(&file.path), &bytes)?;
            }
            let _ = store::cleanup_artifacts_conservative(&game.content_dir, &journal.artifacts)?;
            store::remove_journal(app_data_dir, key)
        }
        PtbJournalKind::Restore => {
            let all_done = files
                .iter()
                .all(|(_, _, _, state)| *state == RecoveryState::Done);
            if all_done {
                if journal.conservative_cleanup {
                    let cleanup = store::cleanup_artifacts_conservative(
                        &game.content_dir,
                        &journal.artifacts,
                    )?;
                    if cleanup.leftovers == 0 {
                        store::remove_state(app_data_dir, key)?;
                    }
                    store::remove_journal(app_data_dir, key)?;
                    if cleanup.leftovers > 0 {
                        return Err(format!(
                            "Some launcher-recorded prompt folders were left in place because they no longer match the launcher's files: {}",
                            cleanup.warnings.join(" ")
                        ));
                    }
                    return Ok(());
                }
                let _ = store::cleanup_artifacts(
                    app_data_dir,
                    key,
                    &game.content_dir,
                    &journal.artifacts,
                )?;
                store::remove_state(app_data_dir, key)?;
                return store::remove_journal(app_data_dir, key);
            }

            if !steam_state_unchanged(game, journal.build_id.as_deref(), None)? {
                store::remove_journal(app_data_dir, key)?;
                return Err(
                    "The game's Steam build changed while a restore was pending. The older pool indexes were not restored."
                        .into(),
                );
            }

            for (file, _, _, state) in &files {
                if *state != RecoveryState::Pending {
                    continue;
                }
                let backup = file.backup_file.as_deref().ok_or_else(|| {
                    "The pending restore record is missing its original index backup.".to_string()
                })?;
                if !store::backup_is_owned(app_data_dir, key, backup) {
                    return Err(
                        "A pending restore's backup path is outside the launcher data folder. The game was left untouched."
                            .into(),
                    );
                }
                let bytes = fs::read(backup).map_err(|error| {
                    format!("A pending restore's backup could not be read: {error}")
                })?;
                if store::hash_bytes(&bytes) != file.after_hash {
                    return Err(
                        "A pending restore's original backup changed. The game was left untouched."
                            .into(),
                    );
                }
                store::atomic_write(Path::new(&file.path), &bytes)?;
            }

            let _ =
                store::cleanup_artifacts(app_data_dir, key, &game.content_dir, &journal.artifacts)?;
            store::remove_state(app_data_dir, key)?;
            store::remove_journal(app_data_dir, key)
        }
    }
}

fn resolve_game(path: &str) -> Result<PtbGameInstall, String> {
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
        if selected.file_name().map(|name| name == MANIFEST_FILE) == Some(true) {
            if let Some(parent) = selected.parent() {
                candidates.push(parent.to_path_buf());
            }
        }
    } else {
        candidates.push(selected.join(CONTENT_RELATIVE));
        candidates.push(selected.join("PushTheButton/content"));
        candidates.push(selected.join("content"));
        if selected.join(MANIFEST_FILE).is_file() {
            candidates.push(selected.clone());
        }
    }

    let mut first_error = None;
    for candidate in candidates {
        if !candidate.join(MANIFEST_FILE).is_file() {
            continue;
        }
        match validate_manifest(&candidate) {
            Ok(()) => {
                let content_dir = store::canonical_path(&candidate);
                let root = install_root_for(&content_dir, &selected);
                let manifest = steam::discover_manifest(&root);
                return Ok(PtbGameInstall {
                    root,
                    content_dir,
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
        "Could not find games/PushTheButton/content/manifest.jet in that folder. Select the Jackbox Party Pack 6 folder."
            .into(),
    )
}

/// The manifest is only a marker for us, but reading it strictly catches a
/// wrong folder early without ever writing to it.
fn validate_manifest(content_dir: &Path) -> Result<(), String> {
    let path = content_dir.join(MANIFEST_FILE);
    let bytes = fs::read(&path).map_err(|error| {
        format!(
            "Could not read Push the Button manifest {}: {error}",
            path.display()
        )
    })?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Push the Button manifest is not valid JSON: {error}"))?;
    let types = value
        .get("types")
        .and_then(Value::as_array)
        .ok_or_else(|| "Push the Button manifest does not have a types array.".to_string())?;
    for kind in PtbTestKind::ALL {
        let expected = kind.content_type();
        if !types.iter().any(|item| item.as_str() == Some(expected)) {
            return Err(format!(
                "Push the Button manifest is missing the {expected} content type."
            ));
        }
    }
    Ok(())
}

fn install_root_for(content_dir: &Path, selected: &Path) -> PathBuf {
    if let Some(push) = content_dir.parent() {
        if push
            .file_name()
            .map(|name| name.eq_ignore_ascii_case("PushTheButton"))
            .unwrap_or(false)
        {
            if let Some(games) = push.parent() {
                if games
                    .file_name()
                    .map(|name| name.eq_ignore_ascii_case("games"))
                    .unwrap_or(false)
                {
                    if let Some(root) = games.parent() {
                        return store::canonical_path(root);
                    }
                }
            }
            return store::canonical_path(push);
        }
    }
    store::canonical_path(selected)
}

fn read_all_indexes(content_dir: &Path) -> Result<Vec<PtbIndex>, String> {
    PtbTestKind::ALL
        .iter()
        .map(|kind| read_index(content_dir, *kind))
        .collect()
}

fn read_index(content_dir: &Path, kind: PtbTestKind) -> Result<PtbIndex, String> {
    let path = content_dir.join(kind.index_file());
    if !store::is_regular_file(&path) {
        return Err(format!(
            "The Push the Button {} pool index is missing or not a regular file: {}",
            kind.pool_label(),
            path.display()
        ));
    }
    let bytes = fs::read(&path).map_err(|error| {
        format!(
            "Could not read the {} pool index {}: {error}",
            kind.pool_label(),
            path.display()
        )
    })?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "The {} pool index is not valid JSON: {error}",
            kind.pool_label()
        )
    })?;
    validate_index(kind, &value)?;
    Ok(PtbIndex {
        kind,
        path,
        bytes,
        value,
    })
}

fn validate_index(kind: PtbTestKind, value: &Value) -> Result<(), String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("The {} pool index is not a JSON object.", kind.pool_label()))?;
    let episode = object.get("episodeid").ok_or_else(|| {
        format!(
            "The {} pool index does not have an episodeid.",
            kind.pool_label()
        )
    })?;
    if !(episode.is_i64() || episode.is_u64()) {
        return Err(format!(
            "The {} pool index has a non-numeric episodeid.",
            kind.pool_label()
        ));
    }
    let content = object
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!(
                "The {} pool index does not have a content array.",
                kind.pool_label()
            )
        })?;
    for (index, record) in content.iter().enumerate() {
        validate_index_record(kind, index, record)?;
    }
    Ok(())
}

fn validate_index_record(kind: PtbTestKind, index: usize, record: &Value) -> Result<(), String> {
    let object = record.as_object().ok_or_else(|| {
        format!(
            "{} pool entry {} is not an object.",
            kind.pool_label(),
            index + 1
        )
    })?;
    let id = object
        .get("id")
        .filter(|id| index_id_value(id).is_some())
        .ok_or_else(|| {
            format!(
                "{} pool entry {} has no numeric ID.",
                kind.pool_label(),
                index + 1
            )
        })?;
    let label = format!(
        "{} pool entry {} ({})",
        kind.pool_label(),
        index + 1,
        index_id_value(id).unwrap_or_default()
    );
    let difficulty = object
        .get("difficulty")
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("{label} has no difficulty."))?;
    if difficulty > 2 {
        return Err(format!(
            "{label} has difficulty {difficulty}. Expected 0, 1 or 2."
        ));
    }
    if !object.get("x").map(Value::is_boolean).unwrap_or(false) {
        return Err(format!("{label} has no boolean x field."));
    }
    let alien = object
        .get("alienPrompts")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{label} has no alienPrompts object."))?;
    for name in ["ff", "total"] {
        let values = alien
            .get(name)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{label} has no alienPrompts.{name} array."))?;
        if values.len() != 3 || values.iter().any(|value| value.as_u64().is_none()) {
            return Err(format!(
                "{label} has an alienPrompts.{name} array that is not three non-negative numbers."
            ));
        }
    }
    Ok(())
}

/// Vanilla records store IDs as JSON numbers; older research and some mods use
/// numeric strings. Both are accepted; new records are written as numbers.
fn index_id_value(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn collect_index_ids(index: &Value, used: &mut HashSet<u64>) {
    if let Some(content) = index.get("content").and_then(Value::as_array) {
        for item in content {
            if let Some(id) = item.get("id").and_then(index_id_value) {
                used.insert(id);
            }
        }
    }
}

fn collect_numeric_folders(dir: &Path, used: &mut HashSet<u64>) -> Result<(), String> {
    match fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|error| {
                    format!(
                        "Could not inspect Push the Button content folders in {}: {error}",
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
                "Could not inspect Push the Button content folders in {}: {error}",
                dir.display()
            ));
        }
    }
    Ok(())
}

fn used_ids(indexes: &[PtbIndex], content_dir: &Path) -> Result<HashSet<u64>, String> {
    let mut used = HashSet::new();
    for index in indexes {
        collect_index_ids(&index.value, &mut used);
        collect_numeric_folders(&content_dir.join(index.kind.content_type()), &mut used)?;
    }
    Ok(used)
}

/// Allocate IDs above every known JSON ID, asset folder and the persisted
/// high-water mark. Package prompt IDs never become path components.
fn allocate_ids(
    used: &HashSet<u64>,
    high_water: u64,
    count: usize,
) -> Result<(Vec<u64>, u64), String> {
    let mut next = used
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .max(high_water)
        .checked_add(1)
        .ok_or_else(|| "Could not allocate a unique prompt ID.".to_string())?;
    if next == 0 {
        next = 1;
    }
    let mut allocated = Vec::with_capacity(count);
    while allocated.len() < count {
        if next == 0 {
            next = 1;
        }
        if next >= MAX_SAFE_ID {
            return Err("Could not allocate a unique prompt ID below 2^53.".into());
        }
        if !used.contains(&next) {
            allocated.push(next);
        }
        next = next
            .checked_add(1)
            .ok_or_else(|| "Could not allocate a unique prompt ID.".to_string())?;
    }
    let last = allocated
        .last()
        .copied()
        .ok_or_else(|| "Could not allocate a unique prompt ID.".to_string())?;
    Ok((allocated, last))
}

fn build_index_record(prompt: &PtbPrompt, game_id: u64) -> Value {
    let phase = prompt.difficulty as usize;
    let mut total = [0_u64; 3];
    // v1 is family-friendly: every alien prompt is marked adult = false, so
    // the family-friendly counts stay zero.
    let ff = [0_u64; 3];
    for decoy in &prompt.decoys {
        if decoy.trim().is_empty() {
            continue;
        }
        total[phase] += 1;
    }
    json!({
        "id": game_id,
        "difficulty": prompt.difficulty,
        "x": false,
        "alienPrompts": {
            "ff": ff,
            "total": total,
        }
    })
}

/// The sidecar the game reads for one custom prompt folder.
fn build_sidecar(prompt: &PtbPrompt) -> Result<Vec<u8>, String> {
    let spoken = spoken_text(prompt);
    let phase = prompt.difficulty.to_string();
    let mut fields = Vec::with_capacity(12);
    fields.push(json!({ "t": "N", "v": phase, "n": "Difficulty" }));
    fields.push(json!({ "t": "S", "v": prompt.text, "n": "HumanPromptText" }));
    fields.push(json!({
        "t": "A",
        "v": "promptAudio",
        "n": "HumanPromptAudio",
        "s": spoken,
    }));
    for (index, decoy) in prompt.decoys.iter().enumerate() {
        fields.push(json!({
            "t": "S",
            "v": decoy,
            "n": format!("AlienPromptText{index}"),
        }));
    }
    for index in 0..DECOY_COUNT {
        fields.push(json!({
            "t": "N",
            "v": phase,
            "n": format!("AlienPromptDifficulty{index}"),
        }));
    }
    for index in 0..DECOY_COUNT {
        fields.push(json!({
            "t": "S",
            "v": "false",
            "n": format!("AlienPromptAdultt{index}"),
        }));
    }
    serde_json::to_vec_pretty(&json!({ "fields": fields }))
        .map_err(|error| format!("Could not encode a prompt sidecar: {error}"))
}

fn validate_audio(pack: &PtbPack, audio: &PtbAudioMap) -> Result<(), String> {
    for (index, prompt) in pack.prompts.iter().enumerate() {
        let bytes = audio.get(&prompt.id).ok_or_else(|| {
            format!(
                "Prompt {} is missing generated audio. Synthesize the spoken prompts before installing.",
                index + 1
            )
        })?;
        if !bytes.starts_with(b"OggS") || bytes.len() < MIN_OGG_BYTES {
            return Err(format!(
                "Prompt {} has invalid OGG audio. Expected a mono Ogg Vorbis file.",
                index + 1
            ));
        }
    }
    Ok(())
}

fn pack_fingerprint(pack: &PtbPack) -> Result<String, String> {
    let bytes = serde_json::to_vec(pack)
        .map_err(|error| format!("Could not fingerprint the prompt pack: {error}"))?;
    Ok(store::hash_bytes(&bytes))
}

fn kind_from_slug(slug: &str) -> Result<PtbTestKind, String> {
    PtbTestKind::from_slug(slug)
        .ok_or_else(|| format!("The launcher record references an unknown prompt pool: {slug}"))
}

fn expected_index_path(content_dir: &Path, kind: PtbTestKind) -> PathBuf {
    content_dir.join(kind.index_file())
}

fn validate_state_paths(state: &PtbState, game: &PtbGameInstall) -> Result<(), String> {
    if !store::paths_match(&state.content_dir, &game.content_dir)
        || !store::paths_match(&state.game_root, &game.root)
    {
        return Err(
            "The launcher record points at a different Push the Button install. Nothing was changed."
                .into(),
        );
    }
    for file in &state.files {
        let kind = kind_from_slug(&file.kind)?;
        if !store::paths_match(&file.path, &expected_index_path(&game.content_dir, kind)) {
            return Err(
                "The launcher record points at an unexpected Push the Button pool index. Nothing was changed."
                    .into(),
            );
        }
    }
    validate_artifact_paths(&state.artifacts, &game.content_dir)
}

/// A recorded prompt folder must be exactly `<content>/<type>/<game id>` for a
/// known pool. This keeps a tampered record from reading or deleting anything
/// else.
fn validate_artifact_paths(artifacts: &[PtbArtifact], content_dir: &Path) -> Result<(), String> {
    for artifact in artifacts {
        let kind = kind_from_slug(&artifact.kind)?;
        let expected = content_dir
            .join(kind.content_type())
            .join(&artifact.game_id);
        if !store::paths_match(&artifact.dir, &expected) {
            return Err(format!(
                "The launcher record references an unexpected prompt folder ({}).",
                artifact.dir
            ));
        }
    }
    Ok(())
}

fn artifacts_all_match(content_dir: &Path, artifacts: &[PtbArtifact]) -> Result<bool, String> {
    for artifact in artifacts {
        if !store::artifact_dir_is_contained(artifact, content_dir)
            || !store::artifact_matches(artifact)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn artifacts_missing(artifacts: &[PtbArtifact]) -> Result<usize, String> {
    let mut missing = 0;
    for artifact in artifacts {
        if !store::artifact_files_present(artifact) {
            missing += 1;
            continue;
        }
        match store::artifact_matches(artifact) {
            Ok(true) => {}
            Ok(false) => missing += 1,
            Err(error) => return Err(error),
        }
    }
    Ok(missing)
}

fn build_changed(state: &PtbState, game: &PtbGameInstall) -> bool {
    match (&state.build_id, &game.build_id) {
        (Some(recorded), Some(current)) => recorded != current,
        _ => false,
    }
}

/// Re-read the Steam manifest for the final TOCTOU check. Manual installs with
/// no manifest recorded are left alone.
fn steam_state_unchanged(
    game: &PtbGameInstall,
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

/// Make sure a content-type folder is a real folder, creating it if needed.
/// A symlink or reparse point is refused rather than followed.
fn ensure_type_dir(dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dir) {
        Ok(metadata) => {
            if metadata.file_type().is_dir() && !store::is_link_or_reparse(dir) {
                Ok(())
            } else {
                Err(format!(
                    "The Push the Button content folder {} is not a regular folder.",
                    dir.display()
                ))
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::create_dir_all(dir)
            .map_err(|error| {
                format!(
                    "Could not create the Push the Button content folder {}: {error}",
                    dir.display()
                )
            }),
        Err(error) => Err(format!(
            "Could not inspect the Push the Button content folder {}: {error}",
            dir.display()
        )),
    }
}

fn simulated_failure() -> String {
    "Simulated failure requested by a test.".into()
}

/// Minimal Steam discovery, kept local because the TMP2 module is private.
/// It follows the same library/manifest rules and only ever reads Steam files.
mod steam {
    use std::{
        env, fs,
        path::{Path, PathBuf},
    };

    use super::{CONTENT_RELATIVE, GAME_DIR_NAME, MANIFEST_FILE};

    const APP_ID: &str = "1005300";
    const MANIFEST_NAME: &str = "appmanifest_1005300.acf";

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum VdfValue {
        Str(String),
        Map(Vec<(String, VdfValue)>),
    }

    impl VdfValue {
        fn get(&self, key: &str) -> Option<&VdfValue> {
            match self {
                VdfValue::Map(entries) => entries
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value),
                VdfValue::Str(_) => None,
            }
        }

        fn as_str(&self) -> Option<&str> {
            match self {
                VdfValue::Str(value) => Some(value),
                VdfValue::Map(_) => None,
            }
        }

        fn entries(&self) -> &[(String, VdfValue)] {
            match self {
                VdfValue::Map(entries) => entries,
                VdfValue::Str(_) => &[],
            }
        }
    }

    #[derive(Debug, Clone)]
    pub(super) struct SteamManifest {
        pub installdir: String,
        pub build_id: Option<String>,
        pub state_flags: Option<u32>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Token {
        Str(String),
        Open,
        Close,
    }

    type Chars<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

    fn read_quoted(chars: &mut Chars<'_>) -> Result<String, String> {
        let mut value = String::new();
        while let Some((_, character)) = chars.next() {
            match character {
                '"' => return Ok(value),
                '\\' => match chars.next() {
                    Some((_, '\\')) => value.push('\\'),
                    Some((_, '"')) => value.push('"'),
                    Some((_, 'n')) => value.push('\n'),
                    Some((_, 't')) => value.push('\t'),
                    Some((_, other)) => {
                        value.push('\\');
                        value.push(other);
                    }
                    None => return Err("A Steam config string ends with an escape.".into()),
                },
                other => value.push(other),
            }
        }
        Err("A Steam config string is missing its closing quote.".into())
    }

    fn tokenize(text: &str) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();
        let mut chars = text.char_indices().peekable();
        while let Some((_, character)) = chars.next() {
            if character.is_whitespace() {
                continue;
            }
            match character {
                '{' => tokens.push(Token::Open),
                '}' => tokens.push(Token::Close),
                '"' => tokens.push(Token::Str(read_quoted(&mut chars)?)),
                '/' => match chars.peek().map(|(_, next)| *next) {
                    Some('/') => {
                        chars.next();
                        for (_, next) in chars.by_ref() {
                            if next == '\n' {
                                break;
                            }
                        }
                    }
                    Some('*') => {
                        chars.next();
                        let mut previous = '\0';
                        for (_, next) in chars.by_ref() {
                            if previous == '*' && next == '/' {
                                break;
                            }
                            previous = next;
                        }
                    }
                    _ => {
                        return Err("A Steam config file contains an unexpected '/'.".into());
                    }
                },
                other => {
                    let mut value = String::from(other);
                    while let Some((_, next)) = chars.peek() {
                        if next.is_whitespace()
                            || *next == '{'
                            || *next == '}'
                            || *next == '"'
                            || *next == '/'
                        {
                            break;
                        }
                        value.push(*next);
                        chars.next();
                    }
                    tokens.push(Token::Str(value));
                }
            }
        }
        Ok(tokens)
    }

    fn parse_map(tokens: &[Token], index: &mut usize, nested: bool) -> Result<VdfValue, String> {
        let mut entries: Vec<(String, VdfValue)> = Vec::new();
        loop {
            if *index >= tokens.len() {
                if nested {
                    return Err("A Steam config section is missing its closing brace.".into());
                }
                break;
            }
            match &tokens[*index] {
                Token::Close => {
                    if !nested {
                        return Err("A Steam config file has an unexpected closing brace.".into());
                    }
                    *index += 1;
                    break;
                }
                Token::Open => {
                    return Err("A Steam config file has an unexpected opening brace.".into());
                }
                Token::Str(key) => {
                    let key = key.clone();
                    *index += 1;
                    match tokens.get(*index) {
                        Some(Token::Str(value)) => {
                            entries.push((key, VdfValue::Str(value.clone())));
                            *index += 1;
                        }
                        Some(Token::Open) => {
                            *index += 1;
                            let map = parse_map(tokens, index, true)?;
                            entries.push((key, map));
                        }
                        _ => {
                            return Err(format!("Steam config key {key} has no value."));
                        }
                    }
                }
            }
        }
        Ok(VdfValue::Map(entries))
    }

    fn parse_vdf(text: &str) -> Result<VdfValue, String> {
        let tokens = tokenize(text)?;
        let mut index = 0;
        parse_map(&tokens, &mut index, false)
    }

    fn safe_installdir(value: &str) -> bool {
        !value.is_empty()
            && value != "."
            && value != ".."
            && !value.contains('/')
            && !value.contains('\\')
            && Path::new(value).components().count() == 1
    }

    fn parse_manifest(text: &str) -> Result<SteamManifest, String> {
        let root = parse_vdf(text)?;
        let app = root
            .get("AppState")
            .ok_or_else(|| "This Steam manifest has no AppState section.".to_string())?;
        if let Some(app_id) = app.get("appid").and_then(VdfValue::as_str) {
            if app_id != APP_ID {
                return Err(format!(
                    "This Steam manifest is for app {app_id}, not The Jackbox Party Pack 6 (app {APP_ID})."
                ));
            }
        }
        let installdir = app
            .get("installdir")
            .and_then(VdfValue::as_str)
            .ok_or_else(|| "This Steam manifest has no installdir.".to_string())?
            .to_string();
        if !safe_installdir(&installdir) {
            return Err("This Steam manifest has an unsafe installdir.".into());
        }
        let build_id = app
            .get("buildid")
            .and_then(VdfValue::as_str)
            .map(str::to_string);
        let state_flags = app
            .get("StateFlags")
            .and_then(VdfValue::as_str)
            .and_then(|value| value.parse::<u32>().ok());
        Ok(SteamManifest {
            installdir,
            build_id,
            state_flags,
        })
    }

    fn read_manifest(path: &Path) -> Result<SteamManifest, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        parse_manifest(&text)
    }

    fn home_dir() -> Option<PathBuf> {
        if let Some(home) = env::var_os("HOME") {
            return Some(PathBuf::from(home));
        }
        if let Some(home) = env::var_os("USERPROFILE") {
            return Some(PathBuf::from(home));
        }
        match (env::var_os("HOMEDRIVE"), env::var_os("HOMEPATH")) {
            (Some(drive), Some(path)) => {
                let mut home = PathBuf::from(drive);
                home.push(path);
                Some(home)
            }
            _ => None,
        }
    }

    fn path_key(path: &Path) -> String {
        #[cfg(windows)]
        {
            path.to_string_lossy().to_lowercase()
        }
        #[cfg(not(windows))]
        {
            path.to_string_lossy().to_string()
        }
    }

    fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
        if !paths
            .iter()
            .any(|existing| path_key(existing) == path_key(&path))
        {
            paths.push(path);
        }
    }

    fn dedupe_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut seen = std::collections::HashSet::new();
        let mut result = Vec::new();
        for path in paths {
            if seen.insert(path_key(&path)) {
                result.push(path);
            }
        }
        result
    }

    pub(super) fn steam_roots() -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if let Some(home) = home_dir() {
            push_unique(&mut roots, home.join(".local/share/Steam"));
            push_unique(&mut roots, home.join(".steam/steam"));
            push_unique(&mut roots, home.join(".steam/root"));
            push_unique(&mut roots, home.join(".steam/debian-installation"));
            push_unique(
                &mut roots,
                home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
            );
            push_unique(
                &mut roots,
                home.join("snap/steam/common/.local/share/Steam"),
            );
            push_unique(&mut roots, home.join("Library/Application Support/Steam"));
            push_unique(&mut roots, home.join("steam"));
        }
        if let Some(data_home) = env::var_os("XDG_DATA_HOME") {
            push_unique(&mut roots, PathBuf::from(data_home).join("Steam"));
        }
        for key in [
            "PROGRAMFILES(X86)",
            "PROGRAMFILES",
            "LOCALAPPDATA",
            "PROGRAMDATA",
        ] {
            if let Some(base) = env::var_os(key) {
                let base = PathBuf::from(base);
                push_unique(&mut roots, base.join("Steam"));
                push_unique(&mut roots, base.join("Programs/Steam"));
            }
        }
        roots
    }

    fn library_roots(steam_roots: &[PathBuf]) -> Vec<PathBuf> {
        let mut libraries = steam_roots.to_vec();
        for root in steam_roots {
            for vdf_path in [
                root.join("steamapps/libraryfolders.vdf"),
                root.join("config/libraryfolders.vdf"),
            ] {
                let Ok(text) = fs::read_to_string(&vdf_path) else {
                    continue;
                };
                let Ok(vdf) = parse_vdf(&text) else {
                    continue;
                };
                let Some(folders) = vdf.get("libraryfolders") else {
                    continue;
                };
                for (key, value) in folders.entries() {
                    let path = if let Some(path) = value.get("path").and_then(VdfValue::as_str) {
                        Some(path)
                    } else if key.parse::<u32>().is_ok() {
                        value.as_str()
                    } else {
                        None
                    };
                    if let Some(path) = path {
                        if !path.trim().is_empty() {
                            push_unique(&mut libraries, PathBuf::from(path));
                        }
                    }
                }
            }
        }
        dedupe_paths(libraries)
    }

    fn looks_like_install(path: &Path) -> bool {
        path.is_dir() && path.join(CONTENT_RELATIVE).join(MANIFEST_FILE).is_file()
    }

    pub(super) fn install_candidates(steam_roots: &[PathBuf]) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        for library in library_roots(steam_roots) {
            let steamapps = library.join("steamapps");
            let manifest_path = steamapps.join(MANIFEST_NAME);
            if let Ok(manifest) = read_manifest(&manifest_path) {
                let candidate = steamapps.join("common").join(&manifest.installdir);
                if looks_like_install(&candidate) {
                    push_unique(&mut candidates, candidate);
                }
            }
            let fallback = steamapps.join("common").join(GAME_DIR_NAME);
            if looks_like_install(&fallback) {
                push_unique(&mut candidates, fallback);
            }
        }
        dedupe_paths(candidates)
    }

    /// Find the app manifest governing a game folder.
    pub(super) fn discover_manifest(root: &Path) -> Option<SteamManifest> {
        for ancestor in root.ancestors().take(6) {
            for candidate in [
                ancestor.join("steamapps").join(MANIFEST_NAME),
                ancestor.join(MANIFEST_NAME),
            ] {
                if candidate.is_file() {
                    if let Ok(manifest) = read_manifest(&candidate) {
                        return Some(manifest);
                    }
                }
            }
        }
        None
    }
}
