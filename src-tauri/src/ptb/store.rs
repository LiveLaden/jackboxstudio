//! Durable launcher-owned data for Push the Button installs.
//!
//! Everything lives under `<app data>/ptb/` so it can never share a file with
//! the TMP2 launcher state (`state/`, `journal/`, `backups/`, `locks/`). Nothing
//! in this module writes to the game folder by itself; it provides the small,
//! testable building blocks used by the installer in `ptb.rs`.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;

/// Schema version for records written by this module.
pub(crate) const STATE_SCHEMA: u32 = 1;
const LOCK_STALE_SECONDS: u64 = 15 * 60;
const SIDECAR_FILE: &str = "data.jet";
const PROMPT_AUDIO_FILE: &str = "promptAudio.ogg";

/// All Push the Button operations in one process are serialised by this lock.
/// It is deliberately separate from the TMP2 process lock: the two installers
/// write disjoint files, so they never need to block each other.
static PROCESS_LOCK: Mutex<()> = Mutex::new(());

/// One pool index file this install changed, with everything restore needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PtbFileRecord {
    /// Prompt pool slug: `writing`, `drawing`, `rating` or `morality`.
    pub kind: String,
    /// Absolute path of the pool index `.jet`.
    pub path: String,
    /// Hash of the pool index before the launcher appended anything.
    pub original_hash: String,
    /// Hash of the pool index while the launcher's pack is applied.
    pub installed_hash: String,
    /// Launcher-owned copy of the original index bytes.
    pub backup_file: Option<String>,
}

/// One generated prompt folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PtbArtifact {
    /// Package prompt ID, never used as a path.
    pub prompt_id: String,
    /// Prompt pool slug.
    pub kind: String,
    /// Numeric game ID allocated by the launcher.
    pub game_id: String,
    /// Absolute path of the generated `content/<Type>/<id>` folder.
    pub dir: String,
    pub data_hash: String,
    pub audio_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PtbState {
    pub schema: u32,
    pub install_key: String,
    pub game_root: String,
    pub content_dir: String,
    pub pack_id: String,
    pub pack_name: String,
    pub pack_hash: String,
    pub build_id: Option<String>,
    /// True when the install replaced each covered pool instead of appending.
    /// Restore is byte-identical either way; this is kept for status and for
    /// refusing to switch modes without a restore.
    #[serde(default)]
    pub replace_mode: bool,
    pub files: Vec<PtbFileRecord>,
    pub artifacts: Vec<PtbArtifact>,
    pub installed_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PtbJournalKind {
    Install,
    Restore,
}

/// One index file touched by a pending transaction.
///
/// `before_hash` is the file at journal time and `after_hash` is the goal.
/// Recovery can therefore classify a file as untouched, done or conflicting
/// without knowing whether the transaction was an install or a restore.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PtbJournalFile {
    pub kind: String,
    pub path: String,
    pub before_hash: String,
    pub after_hash: String,
    pub backup_file: Option<String>,
}

/// Written before any multi-file change to the game folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PtbJournal {
    pub schema: u32,
    pub kind: PtbJournalKind,
    pub install_key: String,
    pub game_root: String,
    pub content_dir: String,
    pub pack_id: Option<String>,
    pub pack_name: Option<String>,
    pub pack_hash: Option<String>,
    pub build_id: Option<String>,
    pub files: Vec<PtbJournalFile>,
    pub artifacts: Vec<PtbArtifact>,
    /// Restore journals written when every index was already original must
    /// only remove folders that still match the recorded files.
    #[serde(default)]
    pub conservative_cleanup: bool,
    /// True when the install that produced this journal replaced the covered
    /// pools instead of appending to them. Recovery and restore treat both
    /// modes the same; the flag is carried into the durable install record.
    #[serde(default)]
    pub replace_mode: bool,
    pub created_at: u64,
}

/// Test-only crash injection. A simulated crash intentionally skips the
/// in-process cleanup so recovery can be exercised as if the process died.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Faults {
    pub fail_after_artifacts: Option<usize>,
    pub fail_before_index_commit: bool,
    pub fail_after_index_writes: Option<usize>,
    pub fail_after_commit: bool,
    pub fail_before_restore_index: bool,
    pub fail_after_restore_index: Option<usize>,
    /// Test-only: write this index just before the final install commit.
    pub replace_index_before_commit: Option<(usize, &'static str)>,
    /// Test-only: write this index just before the final restore commit.
    pub replace_index_before_restore_commit: Option<(usize, &'static str)>,
}

impl Faults {
    pub(crate) fn simulated_crash(&self) -> bool {
        self.fail_after_artifacts.is_some()
            || self.fail_before_index_commit
            || self.fail_after_index_writes.is_some()
            || self.fail_after_commit
            || self.fail_before_restore_index
            || self.fail_after_restore_index.is_some()
            || self.replace_index_before_commit.is_some()
            || self.replace_index_before_restore_commit.is_some()
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HighWaterMark {
    schema: u32,
    last_id: u64,
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn hash_bytes(contents: &[u8]) -> String {
    Sha256::digest(contents)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn hash_file(path: &Path) -> Result<String, String> {
    let contents =
        fs::read(path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    Ok(hash_bytes(&contents))
}

pub(crate) fn path_string(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

/// Canonical absolute path, with the Windows verbatim prefix removed so paths
/// stored in records look normal and compare predictably.
pub(crate) fn canonical_path(path: &Path) -> PathBuf {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        if let Some(text) = canonical.to_str() {
            if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{rest}"));
            }
            if let Some(rest) = text.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
    }
    canonical
}

/// Stable identity for one canonical Push the Button install. The `ptb-`
/// prefix guarantees this key can never equal a TMP2 install key.
pub(crate) fn install_key(root: &Path) -> String {
    let normalized = path_string(&canonical_path(root));
    #[cfg(windows)]
    let normalized = normalized.to_lowercase();
    format!("ptb-{}", hash_bytes(normalized.as_bytes()))
}

/// Compare a stored path string with a live path. Windows paths are compared
/// case-insensitively, matching the filesystem.
pub(crate) fn paths_match(left: &str, right: &Path) -> bool {
    let left = canonical_path(Path::new(left));
    let right = canonical_path(right);
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

/// Write `contents` to `path` through a temporary file in the same directory,
/// fsync the file, then rename it over the destination.
pub(crate) fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Could not determine the destination folder.".to_string())?;
    fs::create_dir_all(parent).map_err(|error| {
        format!(
            "Could not create the destination folder {}: {error}",
            parent.display()
        )
    })?;

    let existing_permissions = fs::metadata(path)
        .ok()
        .map(|metadata| metadata.permissions());

    let mut temp = NamedTempFile::new_in(parent)
        .map_err(|error| format!("Could not prepare a safe temporary file: {error}"))?;
    temp.write_all(contents)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|error| format!("Could not write a temporary file: {error}"))?;

    if let Some(permissions) = existing_permissions {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = permissions.mode() & 0o7777;
            let _ = temp
                .as_file()
                .set_permissions(fs::Permissions::from_mode(mode));
        }
        #[cfg(windows)]
        {
            let _ = temp.as_file().set_permissions(permissions);
        }
    }

    temp.persist(path)
        .map_err(|error| format!("Could not replace {}: {}", path.display(), error.error))?;

    #[cfg(unix)]
    if let Ok(directory) = fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

fn ptb_root(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("ptb")
}

fn state_path(app_data_dir: &Path, key: &str) -> PathBuf {
    ptb_root(app_data_dir)
        .join("state")
        .join(format!("{key}.json"))
}

fn journal_path(app_data_dir: &Path, key: &str) -> PathBuf {
    ptb_root(app_data_dir)
        .join("journal")
        .join(format!("{key}.json"))
}

fn backup_dir(app_data_dir: &Path, key: &str) -> PathBuf {
    ptb_root(app_data_dir).join("backups").join(key)
}

fn lock_dir(app_data_dir: &Path) -> PathBuf {
    ptb_root(app_data_dir).join("locks")
}

fn high_water_path(app_data_dir: &Path) -> PathBuf {
    ptb_root(app_data_dir).join("high-water.json")
}

fn read_json_optional<T: DeserializeOwned>(path: &Path, label: &str) -> Result<Option<T>, String> {
    match fs::read(path) {
        Ok(contents) => serde_json::from_slice(&contents)
            .map(Some)
            .map_err(|error| format!("The launcher {label} is corrupted: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Could not read the launcher {label}: {error}")),
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T, label: &str) -> Result<(), String> {
    let contents = serde_json::to_vec_pretty(value)
        .map_err(|error| format!("Could not encode the launcher {label}: {error}"))?;
    atomic_write(path, &contents)
}

fn remove_file_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not remove {}: {error}", path.display())),
    }
}

pub(crate) fn read_state(app_data_dir: &Path, key: &str) -> Result<Option<PtbState>, String> {
    let state = read_json_optional::<PtbState>(&state_path(app_data_dir, key), "install record")?;
    if let Some(state) = &state {
        if state.schema != STATE_SCHEMA {
            return Err(format!(
                "The launcher install record uses schema {}. This launcher supports {}.",
                state.schema, STATE_SCHEMA
            ));
        }
    }
    Ok(state)
}

pub(crate) fn write_state(app_data_dir: &Path, key: &str, state: &PtbState) -> Result<(), String> {
    write_json(&state_path(app_data_dir, key), state, "install record")
}

pub(crate) fn remove_state(app_data_dir: &Path, key: &str) -> Result<(), String> {
    remove_file_if_present(&state_path(app_data_dir, key))
}

pub(crate) fn read_journal(app_data_dir: &Path, key: &str) -> Result<Option<PtbJournal>, String> {
    let journal =
        read_json_optional::<PtbJournal>(&journal_path(app_data_dir, key), "operation journal")?;
    if let Some(journal) = &journal {
        if journal.schema != STATE_SCHEMA {
            return Err(format!(
                "The launcher operation journal uses schema {}. This launcher supports {}.",
                journal.schema, STATE_SCHEMA
            ));
        }
    }
    Ok(journal)
}

pub(crate) fn write_journal(
    app_data_dir: &Path,
    key: &str,
    journal: &PtbJournal,
) -> Result<(), String> {
    write_json(
        &journal_path(app_data_dir, key),
        journal,
        "operation journal",
    )
}

pub(crate) fn remove_journal(app_data_dir: &Path, key: &str) -> Result<(), String> {
    remove_file_if_present(&journal_path(app_data_dir, key))
}

/// The highest game ID this launcher ever handed out. It is shared by every
/// Push the Button install on this machine and never decreases: the game saves
/// last-seen state keyed by ID, so a restored ID must never be reused.
pub(crate) fn read_high_water(app_data_dir: &Path) -> Result<u64, String> {
    match fs::read(high_water_path(app_data_dir)) {
        Ok(contents) => {
            let mark: HighWaterMark = serde_json::from_slice(&contents).map_err(|error| {
                format!("The launcher ID high-water mark is corrupted: {error}")
            })?;
            if mark.schema != STATE_SCHEMA {
                return Err(format!(
                    "The launcher ID high-water mark uses schema {}. This launcher supports {}.",
                    mark.schema, STATE_SCHEMA
                ));
            }
            Ok(mark.last_id)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(format!(
            "Could not read the launcher ID high-water mark: {error}"
        )),
    }
}

/// Raise the high-water mark to at least `last_id`. Returns the stored value.
pub(crate) fn write_high_water(app_data_dir: &Path, last_id: u64) -> Result<u64, String> {
    let current = read_high_water(app_data_dir)?;
    let next = current.max(last_id);
    let path = high_water_path(app_data_dir);
    if next != current || !path.is_file() {
        write_json(
            &path,
            &HighWaterMark {
                schema: STATE_SCHEMA,
                last_id: next,
            },
            "ID high-water mark",
        )?;
    }
    Ok(next)
}

/// Copy an original pool index into the launcher data folder, named by its own
/// hash. Reusing the hash name means a second attempt cannot silently overwrite
/// a good backup with a different file.
pub(crate) fn ensure_backup(
    app_data_dir: &Path,
    key: &str,
    kind: &str,
    contents: &[u8],
) -> Result<(PathBuf, String), String> {
    let hash = hash_bytes(contents);
    let directory = backup_dir(app_data_dir, key);
    fs::create_dir_all(&directory).map_err(|error| {
        format!(
            "Could not create the launcher backup folder {}: {error}",
            directory.display()
        )
    })?;
    let path = directory.join(format!("{kind}-{hash}.original.jet"));
    if path.is_file() {
        if hash_file(&path)? != hash {
            return Err(
                "The launcher's original pool index backup was changed and cannot be trusted."
                    .into(),
            );
        }
    } else {
        atomic_write(&path, contents)?;
    }
    Ok((path, hash))
}

/// Symlinks and Windows reparse points must never be followed when deciding
/// what the launcher owns or when copying into quarantine.
pub(crate) fn is_link_or_reparse(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return true;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                return metadata.file_attributes() & 0x400 != 0;
            }
            #[cfg(not(windows))]
            {
                false
            }
        }
        Err(_) => false,
    }
}

pub(crate) fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_file() && !is_link_or_reparse(path))
        .unwrap_or(false)
}

/// True when both generated files exist as regular files.
pub(crate) fn artifact_files_present(artifact: &PtbArtifact) -> bool {
    let directory = Path::new(&artifact.dir);
    is_regular_file(&directory.join(SIDECAR_FILE))
        && is_regular_file(&directory.join(PROMPT_AUDIO_FILE))
}

/// True when the generated folder still contains exactly the two files this
/// launcher wrote, with unchanged contents. Symlinked folders or children are
/// never treated as pristine.
pub(crate) fn artifact_matches(artifact: &PtbArtifact) -> Result<bool, String> {
    let directory = PathBuf::from(&artifact.dir);
    let metadata = match fs::symlink_metadata(&directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(format!(
                "Could not inspect {}: {error}",
                directory.display()
            ));
        }
    };
    if is_link_or_reparse(&directory) || !metadata.file_type().is_dir() {
        return Ok(false);
    }

    let mut names = HashSet::new();
    for entry in fs::read_dir(&directory)
        .map_err(|error| format!("Could not inspect {}: {error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("Could not inspect {}: {error}", directory.display()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("Could not inspect {}: {error}", directory.display()))?;
        if is_link_or_reparse(&entry.path()) || !file_type.is_file() {
            return Ok(false);
        }
        names.insert(entry.file_name().to_string_lossy().to_string());
    }

    if names.len() != 2 || !names.contains(SIDECAR_FILE) || !names.contains(PROMPT_AUDIO_FILE) {
        return Ok(false);
    }

    if hash_file(&directory.join(SIDECAR_FILE))? != artifact.data_hash {
        return Ok(false);
    }
    if hash_file(&directory.join(PROMPT_AUDIO_FILE))? != artifact.audio_hash {
        return Ok(false);
    }
    Ok(true)
}

/// A folder that is already gone counts as pristinely removed.
fn artifact_dir_pristine(artifact: &PtbArtifact) -> Result<bool, String> {
    match fs::symlink_metadata(Path::new(&artifact.dir)) {
        Ok(_) => artifact_matches(artifact),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(format!("Could not inspect {}: {error}", artifact.dir)),
    }
}

/// A recorded prompt folder must be exactly `<content>/<type>/<game id>`.
pub(crate) fn artifact_dir_is_contained(artifact: &PtbArtifact, content_dir: &Path) -> bool {
    let directory = PathBuf::from(&artifact.dir);
    let Some(type_dir) = directory.parent() else {
        return false;
    };
    let Some(parent) = type_dir.parent() else {
        return false;
    };
    if directory.file_name().and_then(|name| name.to_str()) != Some(artifact.game_id.as_str()) {
        return false;
    }
    paths_match(&path_string(parent), content_dir)
}

/// True when `path` lives directly in this install's backup folder.
pub(crate) fn backup_is_owned(app_data_dir: &Path, key: &str, path: &str) -> bool {
    let Some(parent) = Path::new(path).parent() else {
        return false;
    };
    paths_match(&path_string(parent), &backup_dir(app_data_dir, key))
}

/// Remove every folder this launcher recorded. Folders whose contents no longer
/// match what the launcher wrote are moved into the launcher data folder rather
/// than deleted, so user edits are never thrown away.
pub(crate) fn cleanup_artifacts(
    app_data_dir: &Path,
    key: &str,
    content_dir: &Path,
    artifacts: &[PtbArtifact],
) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    for artifact in artifacts {
        if !artifact_dir_is_contained(artifact, content_dir) {
            return Err(format!(
                "The launcher record references an unexpected prompt folder ({}). Nothing was removed.",
                artifact.dir
            ));
        }
        let directory = PathBuf::from(&artifact.dir);
        match fs::symlink_metadata(&directory) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!(
                    "Could not inspect {}: {error}",
                    directory.display()
                ));
            }
        }
        if artifact_dir_pristine(artifact)? {
            fs::remove_dir_all(&directory).map_err(|error| {
                format!(
                    "Could not remove generated prompt folder {}: {error}",
                    directory.display()
                )
            })?;
        } else {
            let quarantine = quarantine_dir(app_data_dir, key, artifact)?;
            warnings.push(format!(
                "Kept the edited prompt folder {} in {} instead of deleting it.",
                artifact.game_id,
                quarantine.display()
            ));
        }
    }
    Ok(warnings)
}

pub(crate) struct ConservativeCleanup {
    pub warnings: Vec<String>,
    pub leftovers: usize,
}

/// Non-destructive cleanup for the "indexes are already original" path. Only
/// folders that still match the exact recorded files are removed. Changed,
/// unknown, symlinked or unreadable folders are left exactly where they are.
pub(crate) fn cleanup_artifacts_conservative(
    content_dir: &Path,
    artifacts: &[PtbArtifact],
) -> Result<ConservativeCleanup, String> {
    let mut warnings = Vec::new();
    let mut leftovers = 0;

    for artifact in artifacts {
        if !artifact_dir_is_contained(artifact, content_dir) {
            warnings.push(format!(
                "Left prompt folder {} in place because the launcher record points outside the game's content folder.",
                artifact.dir
            ));
            leftovers += 1;
            continue;
        }

        let directory = PathBuf::from(&artifact.dir);
        match fs::symlink_metadata(&directory) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                warnings.push(format!(
                    "Left prompt folder {} in place because it could not be inspected: {error}.",
                    artifact.dir
                ));
                leftovers += 1;
                continue;
            }
        }

        match artifact_matches(artifact) {
            Ok(true) => {
                fs::remove_dir_all(&directory).map_err(|error| {
                    format!(
                        "Could not remove recorded generated prompt folder {}: {error}",
                        directory.display()
                    )
                })?;
            }
            Ok(false) => {
                warnings.push(format!(
                    "Left prompt folder {} in place because its contents no longer match the launcher's recorded files.",
                    artifact.dir
                ));
                leftovers += 1;
            }
            Err(error) => {
                warnings.push(format!(
                    "Left prompt folder {} in place because it could not be verified: {error}",
                    artifact.dir
                ));
                leftovers += 1;
            }
        }
    }

    Ok(ConservativeCleanup {
        warnings,
        leftovers,
    })
}

/// Keep a record-provided name from escaping the quarantine folder.
fn safe_name_component(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "_".into()
    } else {
        cleaned
    }
}

fn quarantine_dir(
    app_data_dir: &Path,
    key: &str,
    artifact: &PtbArtifact,
) -> Result<PathBuf, String> {
    let root = backup_dir(app_data_dir, key).join("quarantine");
    fs::create_dir_all(&root).map_err(|error| {
        format!(
            "Could not create the quarantine folder {}: {error}",
            root.display()
        )
    })?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let kind = safe_name_component(&artifact.kind);
    let game_id = safe_name_component(&artifact.game_id);
    let mut destination = root.join(format!("{stamp}-{kind}-{game_id}"));
    let mut attempt = 1_u32;
    while destination.exists() {
        destination = root.join(format!("{stamp}-{kind}-{game_id}-{attempt}"));
        attempt += 1;
    }

    let source = PathBuf::from(&artifact.dir);
    match fs::rename(&source, &destination) {
        Ok(()) => Ok(destination),
        Err(_) => {
            // Steam libraries are often on another filesystem, where rename is
            // not allowed. Copy first, only then remove the original.
            copy_dir(&source, &destination)?;
            fs::remove_dir_all(&source).map_err(|error| {
                format!(
                    "Copied {} to quarantine but could not remove the original: {error}",
                    source.display()
                )
            })?;
            Ok(destination)
        }
    }
}

/// Copy a generated folder into quarantine without ever following a symlink.
pub(crate) fn copy_dir(source: &Path, destination: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("Could not inspect {}: {error}", source.display()))?;
    if is_link_or_reparse(source) {
        return Err(format!(
            "Refusing to copy symlinked prompt folder {} into quarantine.",
            source.display()
        ));
    }
    if !metadata.file_type().is_dir() {
        return Err(format!(
            "Refusing to copy non-folder {} into quarantine.",
            source.display()
        ));
    }

    fs::create_dir_all(destination).map_err(|error| {
        format!(
            "Could not create quarantine folder {}: {error}",
            destination.display()
        )
    })?;
    for entry in fs::read_dir(source)
        .map_err(|error| format!("Could not read {}: {error}", source.display()))?
    {
        let entry =
            entry.map_err(|error| format!("Could not read {}: {error}", source.display()))?;
        let target = destination.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("Could not inspect {}: {error}", source.display()))?;
        if is_link_or_reparse(&entry.path()) {
            return Err(format!(
                "Refusing to copy symlink {} into quarantine.",
                entry.path().display()
            ));
        }
        if file_type.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target).map_err(|error| {
                format!(
                    "Could not copy {} into quarantine: {error}",
                    entry.path().display()
                )
            })?;
        } else {
            return Err(format!(
                "Refusing to copy non-regular file {} into quarantine.",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

/// Turn a successfully applied journal into the durable install record.
pub(crate) fn finalize_install(
    journal: &PtbJournal,
    app_data_dir: &Path,
    key: &str,
) -> Result<(), String> {
    let pack_id = journal
        .pack_id
        .clone()
        .ok_or_else(|| "The pending install record is incomplete.".to_string())?;
    let pack_name = journal
        .pack_name
        .clone()
        .ok_or_else(|| "The pending install record is incomplete.".to_string())?;
    let pack_hash = journal
        .pack_hash
        .clone()
        .ok_or_else(|| "The pending install record is incomplete.".to_string())?;

    let state = PtbState {
        schema: STATE_SCHEMA,
        install_key: journal.install_key.clone(),
        game_root: journal.game_root.clone(),
        content_dir: journal.content_dir.clone(),
        pack_id,
        pack_name,
        pack_hash,
        build_id: journal.build_id.clone(),
        replace_mode: journal.replace_mode,
        files: journal
            .files
            .iter()
            .map(|file| PtbFileRecord {
                kind: file.kind.clone(),
                path: file.path.clone(),
                original_hash: file.before_hash.clone(),
                installed_hash: file.after_hash.clone(),
                backup_file: file.backup_file.clone(),
            })
            .collect(),
        artifacts: journal.artifacts.clone(),
        installed_at: journal.created_at,
    };
    write_state(app_data_dir, key, &state)?;
    remove_journal(app_data_dir, key)
}

/// Exclusive access to one canonical install. A process-wide mutex guards
/// against concurrent commands; a lock file guards against a second launcher
/// process. Stale lock files (crashed process) are aged out.
pub(crate) struct PtbInstallLock {
    _guard: MutexGuard<'static, ()>,
    path: PathBuf,
}

impl PtbInstallLock {
    pub(crate) fn acquire(app_data_dir: &Path, key: &str) -> Result<Self, String> {
        let mut guard = Some(
            PROCESS_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        let directory = lock_dir(app_data_dir);
        fs::create_dir_all(&directory).map_err(|error| {
            format!(
                "Could not create the launcher lock folder {}: {error}",
                directory.display()
            )
        })?;
        let path = directory.join(format!("{key}.lock"));

        for attempt in 0..2 {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    let _ = writeln!(file, "pid {}", std::process::id());
                    return Ok(Self {
                        _guard: guard
                            .take()
                            .ok_or_else(|| "Could not acquire the launcher lock.".to_string())?,
                        path,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if attempt == 0 && lock_is_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    return Err(
                        "Another launcher operation is already working on this game. Try again in a moment."
                            .into(),
                    );
                }
                Err(error) => {
                    return Err(format!(
                        "Could not lock the game for a safe change: {error}"
                    ));
                }
            }
        }

        Err("Could not lock the game for a safe change.".into())
    }
}

impl Drop for PtbInstallLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn lock_is_stale(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .map(|age| age.as_secs() > LOCK_STALE_SECONDS)
        .unwrap_or(false)
}

#[cfg(test)]
pub(crate) fn journal_exists(app_data_dir: &Path, key: &str) -> bool {
    journal_path(app_data_dir, key).is_file()
}
