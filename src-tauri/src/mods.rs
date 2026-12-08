//! Optional, reversible game tweaks: skip the intro video, change the Push the
//! Button round timer and turn on TMP2's extended timers.
//!
//! Every tweak is either derived from file state (the intro video) or backed up
//! before its first write, and every write is gated on the file still matching
//! what the launcher last saw. Backups and records live under
//! `<app data>/mods/`, so they can never be mixed with the TMP2 or Push the
//! Button install state.
//!
//! Notes for the TMP2 timer:
//! * `UserData.sav` is game-owned save data. Steam Cloud keeps a mirror of it
//!   (`<steam>/userdata/<id>/1005300/remote/`) and can overwrite local changes
//!   when the game syncs. Toggle the setting with the game closed, and let the
//!   game itself sync afterwards.
//! * Only the game's own `TriviaDeath2ExtendedTimers` setting is changed, so
//!   the game uses its predefined extended values. Custom per-phase values
//!   would require patching `F_*.swf` binaries, which this launcher does not do.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use crate::modding::{steam, store};

/// Schema version for records written under `<app data>/mods/`.
pub(crate) const MODS_SCHEMA: u32 = 1;

/// Intro video shipped at the pack root. Renaming it to `.usm.bak` makes the
/// loader's `PlayVideo` error path call `callDone()` and continue loading.
const INTRO_VIDEO: &str = "videos/developerintro.usm";
const INTRO_VIDEO_SKIPPED: &str = "videos/developerintro.usm.bak";

/// Plain JSON file holding the Push the Button round timer.
const PTB_TUNEABLES: &str = "games/PushTheButton/content/PushTheButtonTuneables.jet";
const PTB_TIMER_FIELD: &str = "gameTimerInMinutesPerPlayer";

/// Per-player round timer bounds accepted by the game UI.
const PTB_MIN_PLAYERS: u32 = 4;
const PTB_MAX_PLAYERS: u32 = 10;
const PTB_MIN_MINUTES: u32 = 1;
const PTB_MAX_MINUTES: u32 = 60;

/// TMP2 save data inside the Proton prefix. The settings manager is stored as a
/// JSON string inside this JSON file, which is why both shapes are handled.
const TMP2_USER_DATA: &str =
    "drive_c/users/steamuser/AppData/Local/Jackbox Games/The Jackbox Party Pack 6/UserData.sav";
const SETTINGS_MANAGER_KEY: &str = "SETTINGS_MANAGER_KEY";
const EXTENDED_TIMERS_KEY: &str = "TriviaDeath2ExtendedTimers";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PtbTimerRecord {
    pub backup_path: String,
    pub original_hash: String,
    pub applied_hash: String,
    pub applied_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Tmp2TimersRecord {
    pub user_data_file: String,
    pub backup_path: String,
    pub original_hash: String,
    pub applied_hash: String,
    pub enabled: bool,
    pub applied_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModsState {
    pub schema: u32,
    #[serde(default)]
    pub ptb_timer: Option<PtbTimerRecord>,
    #[serde(default)]
    pub tmp2_timers: Option<Tmp2TimersRecord>,
}

impl ModsState {
    fn new() -> Self {
        Self {
            schema: MODS_SCHEMA,
            ptb_timer: None,
            tmp2_timers: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Launcher-owned paths and state
// ---------------------------------------------------------------------------

fn mods_root(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("mods")
}

fn state_path(app_data_dir: &Path, key: &str) -> PathBuf {
    mods_root(app_data_dir)
        .join("state")
        .join(format!("{key}.json"))
}

fn backup_dir(app_data_dir: &Path, key: &str) -> PathBuf {
    mods_root(app_data_dir).join("backups").join(key)
}

fn read_state(app_data_dir: &Path, key: &str) -> Result<Option<ModsState>, String> {
    let path = state_path(app_data_dir, key);
    let contents = match fs::read(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Could not read the launcher mods record {}: {error}",
                path.display()
            ));
        }
    };
    let state: ModsState = serde_json::from_slice(&contents)
        .map_err(|error| format!("The launcher mods record is corrupted: {error}"))?;
    if state.schema != MODS_SCHEMA {
        return Err(format!(
            "The launcher mods record uses schema {}. This launcher supports {}.",
            state.schema, MODS_SCHEMA
        ));
    }
    Ok(Some(state))
}

fn write_state(app_data_dir: &Path, key: &str, state: &ModsState) -> Result<(), String> {
    let contents = serde_json::to_vec_pretty(state)
        .map_err(|error| format!("Could not encode the launcher mods record: {error}"))?;
    store::atomic_write(&state_path(app_data_dir, key), &contents)
}

fn remove_state(app_data_dir: &Path, key: &str) -> Result<(), String> {
    match fs::remove_file(state_path(app_data_dir, key)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Could not remove the launcher mods record: {error}"
        )),
    }
}

/// True when `path` lives directly in this install's mods backup folder. A
/// tampered launcher record must never make the launcher read or write an
/// arbitrary file.
fn backup_is_owned(app_data_dir: &Path, key: &str, path: &str) -> bool {
    let Some(parent) = Path::new(path).parent() else {
        return false;
    };
    store::paths_match(&store::path_string(parent), &backup_dir(app_data_dir, key))
}

/// Copy the original bytes into the launcher data folder, named by their own
/// hash. Reusing the hash name means a second attempt cannot silently overwrite
/// a good backup with different contents.
fn ensure_backup(
    app_data_dir: &Path,
    key: &str,
    stem: &str,
    extension: &str,
    contents: &[u8],
) -> Result<(PathBuf, String), String> {
    let hash = store::hash_bytes(contents);
    let directory = backup_dir(app_data_dir, key);
    fs::create_dir_all(&directory).map_err(|error| {
        format!(
            "Could not create the launcher backup folder {}: {error}",
            directory.display()
        )
    })?;
    let path = directory.join(format!("{stem}-{hash}.original.{extension}"));
    if path.is_file() {
        if store::hash_file(&path)? != hash {
            return Err(
                "The launcher's original game file backup was changed and cannot be trusted."
                    .into(),
            );
        }
    } else {
        store::atomic_write(&path, contents)?;
    }
    Ok((path, hash))
}

fn verified_backup(
    app_data_dir: &Path,
    key: &str,
    path: &str,
    expected_hash: &str,
    label: &str,
) -> Result<(PathBuf, String), String> {
    if !backup_is_owned(app_data_dir, key, path) {
        return Err(format!(
            "The launcher's original {label} backup is outside the launcher data folder; nothing was changed."
        ));
    }
    let backup = PathBuf::from(path);
    if !backup.is_file() {
        return Err(format!(
            "The launcher's original {label} backup is missing; nothing was changed."
        ));
    }
    if store::hash_file(&backup)? != expected_hash {
        return Err(format!(
            "The launcher's original {label} backup was changed and cannot be trusted; nothing was changed."
        ));
    }
    Ok((backup, expected_hash.to_string()))
}

fn find_backup(app_data_dir: &Path, key: &str, prefix: &str, suffix: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(backup_dir(app_data_dir, key)).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(prefix) && name.ends_with(suffix) && entry.path().is_file() {
            return Some(entry.path());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Intro video
// ---------------------------------------------------------------------------

/// True when the intro video has been renamed away (the loader skips it).
pub(crate) fn intro_skip_active(game_root: &Path) -> bool {
    game_root.join(INTRO_VIDEO_SKIPPED).is_file()
}

/// Rename the intro video out of the way (or back). The current state is
/// derived from the file system, so no launcher record is needed and a Steam
/// file verification cannot leave a stale record behind.
pub(crate) fn set_intro_skip(game_root: &Path, skipped: bool) -> Result<(), String> {
    let video = game_root.join(INTRO_VIDEO);
    let skipped_video = game_root.join(INTRO_VIDEO_SKIPPED);
    let has_video = video.is_file();
    let has_skipped = skipped_video.is_file();

    if has_video && has_skipped {
        return Err(format!(
            "Both {} and {} exist. Remove or rename one of them before changing the intro setting.",
            video.display(),
            skipped_video.display()
        ));
    }

    if skipped {
        if has_skipped {
            return Ok(());
        }
        if !has_video {
            return Err(
                "The intro video is missing. The game may have been updated or verified; nothing was changed."
                    .into(),
            );
        }
        fs::rename(&video, &skipped_video).map_err(|error| {
            format!(
                "Could not rename {} to {}: {error}",
                video.display(),
                skipped_video.display()
            )
        })
    } else {
        if has_video {
            return Ok(());
        }
        if !has_skipped {
            return Err(
                "The intro video is missing. The game may have been updated or verified; nothing was changed."
                    .into(),
            );
        }
        fs::rename(&skipped_video, &video).map_err(|error| {
            format!(
                "Could not rename {} to {}: {error}",
                skipped_video.display(),
                video.display()
            )
        })
    }
}

// ---------------------------------------------------------------------------
// Push the Button round timer
// ---------------------------------------------------------------------------

fn ptb_tuneables_path(game_root: &Path) -> PathBuf {
    game_root.join(PTB_TUNEABLES)
}

fn validate_ptb_timer(timer: &BTreeMap<String, u32>) -> Result<(), String> {
    if timer.is_empty() {
        return Err("Choose at least one player count for the Push the Button timer.".into());
    }
    for (players, minutes) in timer {
        let count: u32 = players
            .parse()
            .map_err(|_| format!("Push the Button player count {players:?} is not a number."))?;
        if !(PTB_MIN_PLAYERS..=PTB_MAX_PLAYERS).contains(&count) {
            return Err(format!(
                "Push the Button supports {PTB_MIN_PLAYERS} to {PTB_MAX_PLAYERS} players, not {count}."
            ));
        }
        if !(PTB_MIN_MINUTES..=PTB_MAX_MINUTES).contains(minutes) {
            return Err(format!(
                "The Push the Button timer must be {PTB_MIN_MINUTES} to {PTB_MAX_MINUTES} minutes, not {minutes}."
            ));
        }
    }
    Ok(())
}

fn ptb_timer_object(value: &Value) -> Result<&serde_json::Map<String, Value>, String> {
    value
        .get("content")
        .and_then(Value::as_array)
        .and_then(|content| content.first())
        .and_then(|entry| entry.get(PTB_TIMER_FIELD))
        .and_then(Value::as_object)
        .ok_or_else(|| {
            format!("PushTheButtonTuneables.jet does not contain content[0].{PTB_TIMER_FIELD}.")
        })
}

fn ptb_timer_object_mut(value: &mut Value) -> Result<&mut serde_json::Map<String, Value>, String> {
    value
        .get_mut("content")
        .and_then(Value::as_array_mut)
        .and_then(|content| content.first_mut())
        .and_then(|entry| entry.get_mut(PTB_TIMER_FIELD))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            format!("PushTheButtonTuneables.jet does not contain content[0].{PTB_TIMER_FIELD}.")
        })
}

/// Read the current round timer. Entries whose value is not a number are kept
/// in the file but not reported here.
pub(crate) fn get_ptb_game_timer(game_root: &Path) -> Result<BTreeMap<String, u32>, String> {
    let path = ptb_tuneables_path(game_root);
    let contents =
        fs::read(&path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let tuneables: Value = serde_json::from_slice(&contents)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))?;
    let timers = ptb_timer_object(&tuneables)?;
    Ok(timers
        .iter()
        .filter_map(|(players, minutes)| {
            minutes
                .as_u64()
                .and_then(|minutes| u32::try_from(minutes).ok())
                .map(|minutes| (players.clone(), minutes))
        })
        .collect())
}

/// Change the round timer. Only the given player counts are changed; every
/// other field, content entry and timer entry is preserved. The first write
/// backs up the original bytes, later writes require the file to still match
/// the launcher's last write (or the original), and the backup is never
/// overwritten.
pub(crate) fn set_ptb_game_timer(
    game_root: &Path,
    minutes_by_players: &BTreeMap<String, u32>,
    app_data_dir: &Path,
) -> Result<(), String> {
    validate_ptb_timer(minutes_by_players)?;
    let path = ptb_tuneables_path(game_root);
    let key = store::install_key(game_root);
    let _lock = store::InstallLock::acquire(app_data_dir, &key)?;

    let current =
        fs::read(&path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let current_hash = store::hash_bytes(&current);
    let mut state = read_state(app_data_dir, &key)?.unwrap_or_else(ModsState::new);

    if let Some(record) = &state.ptb_timer {
        if current_hash != record.applied_hash && current_hash != record.original_hash {
            return Err(
                "The Push the Button timer file changed outside the launcher. It was left untouched so another mod or a game update is not overwritten."
                    .into(),
            );
        }
    }

    let (backup_path, original_hash) = match &state.ptb_timer {
        Some(record) if current_hash != record.original_hash => verified_backup(
            app_data_dir,
            &key,
            &record.backup_path,
            &record.original_hash,
            "Push the Button timer file",
        )?,
        _ => ensure_backup(
            app_data_dir,
            &key,
            "PushTheButtonTuneables",
            "jet",
            &current,
        )?,
    };

    let mut tuneables: Value = serde_json::from_slice(&current)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))?;
    let timers = ptb_timer_object_mut(&mut tuneables)?;
    for (players, minutes) in minutes_by_players {
        timers.insert(players.clone(), Value::from(*minutes));
    }
    let updated = serde_json::to_vec_pretty(&tuneables)
        .map_err(|error| format!("Could not encode {}: {error}", path.display()))?;
    let applied_hash = store::hash_bytes(&updated);

    // TOCTOU gate: the file must not change between the decision and the write.
    let fresh = fs::read(&path)
        .map_err(|error| format!("Could not re-read {}: {error}", path.display()))?;
    if fresh != current {
        return Err(
            "The Push the Button timer file changed while the launcher was preparing the change. Nothing was written."
                .into(),
        );
    }

    // Record first, write second: if the write fails the record still points at
    // a known original backup, and the original hash is accepted on retry.
    state.schema = MODS_SCHEMA;
    state.ptb_timer = Some(PtbTimerRecord {
        backup_path: store::path_string(&backup_path),
        original_hash,
        applied_hash,
        applied_at: store::unix_now(),
    });
    write_state(app_data_dir, &key, &state)?;
    store::atomic_write(&path, &updated)
}

/// True when a launcher-made backup of the timer file exists for this install.
pub(crate) fn ptb_timer_backup_available(game_root: &Path, app_data_dir: &Path) -> bool {
    let key = store::install_key(game_root);
    if let Ok(Some(state)) = read_state(app_data_dir, &key) {
        if let Some(record) = &state.ptb_timer {
            if Path::new(&record.backup_path).is_file() {
                return true;
            }
        }
    }
    find_backup(
        app_data_dir,
        &key,
        "PushTheButtonTuneables-",
        ".original.jet",
    )
    .is_some()
}

/// Put the original timer file bytes back. The current file must still be the
/// launcher's last write (or already original), and the backup hash is checked
/// before anything is written. The backup is kept for later inspection.
pub(crate) fn restore_ptb_game_timer(game_root: &Path, app_data_dir: &Path) -> Result<(), String> {
    let path = ptb_tuneables_path(game_root);
    let key = store::install_key(game_root);
    let _lock = store::InstallLock::acquire(app_data_dir, &key)?;

    let state = read_state(app_data_dir, &key)?.ok_or_else(|| {
        "There is no launcher-managed Push the Button timer change to restore.".to_string()
    })?;
    let record = state.ptb_timer.ok_or_else(|| {
        "There is no launcher-managed Push the Button timer change to restore.".to_string()
    })?;

    let current =
        fs::read(&path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let current_hash = store::hash_bytes(&current);
    if current_hash != record.applied_hash && current_hash != record.original_hash {
        return Err(
            "The Push the Button timer file changed outside the launcher. It was not overwritten; the launcher backup is still available."
                .into(),
        );
    }
    if current_hash == record.original_hash {
        return remove_state(app_data_dir, &key);
    }

    let (backup_path, _) = verified_backup(
        app_data_dir,
        &key,
        &record.backup_path,
        &record.original_hash,
        "Push the Button timer file",
    )?;
    let backup = fs::read(&backup_path).map_err(|error| {
        format!(
            "Could not read the launcher's Push the Button timer backup {}: {error}",
            backup_path.display()
        )
    })?;
    store::atomic_write(&path, &backup)?;
    remove_state(app_data_dir, &key)
}

// ---------------------------------------------------------------------------
// TMP2 extended timers
// ---------------------------------------------------------------------------

fn tmp2_user_data_path(prefix_pfx_dir: &Path) -> PathBuf {
    prefix_pfx_dir.join(TMP2_USER_DATA)
}

/// Find the Proton prefix for the detected install:
/// `<library>/steamapps/compatdata/1005300/pfx`.
pub(crate) fn tmp2_prefix_for_game(game_root: &Path) -> Result<PathBuf, String> {
    let relative = Path::new("steamapps/compatdata")
        .join(steam::APP_ID)
        .join("pfx");
    for ancestor in game_root.ancestors().take(8) {
        // Standard layout: <library>/steamapps/common/<game>.
        if ancestor
            .file_name()
            .map(|name| name.eq_ignore_ascii_case("steamapps"))
            .unwrap_or(false)
        {
            let candidate = ancestor.join("compatdata").join(steam::APP_ID).join("pfx");
            if candidate.is_dir() {
                return Ok(candidate);
            }
        }
        // The selected folder may itself be the library or any inner folder.
        let candidate = ancestor.join(&relative);
        if candidate.is_dir() {
            return Ok(candidate);
        }
    }
    for library in steam::library_roots(&steam::steam_roots()) {
        let candidate = library.join(&relative);
        if candidate.is_dir() {
            return Ok(candidate);
        }
    }
    Err(
        "Could not find the Proton prefix for The Jackbox Party Pack 6 (steamapps/compatdata/1005300/pfx). Launch the game through Steam once so Proton creates it, then try again."
            .into(),
    )
}

fn settings_value(entry: &Value) -> Result<Value, String> {
    match entry {
        Value::String(text) => serde_json::from_str(text).map_err(|error| {
            format!("The saved settings manager entry is not valid JSON: {error}")
        }),
        Value::Object(_) => Ok(entry.clone()),
        _ => Err("The saved settings manager entry has an unexpected format.".into()),
    }
}

fn find_extended_timers(value: &Value) -> Option<bool> {
    match value {
        Value::Object(map) => {
            if let Some(flag) = map.get(EXTENDED_TIMERS_KEY).and_then(Value::as_bool) {
                return Some(flag);
            }
            map.values().find_map(find_extended_timers)
        }
        Value::Array(items) => items.iter().find_map(find_extended_timers),
        _ => None,
    }
}

/// Replace the setting wherever it already lives. Returns false when it is absent.
fn replace_extended_timers(value: &mut Value, enabled: bool) -> bool {
    match value {
        Value::Object(map) => {
            if let Some(entry) = map.get_mut(EXTENDED_TIMERS_KEY) {
                *entry = Value::Bool(enabled);
                return true;
            }
            for child in map.values_mut() {
                if replace_extended_timers(child, enabled) {
                    return true;
                }
            }
            false
        }
        Value::Array(items) => {
            for child in items {
                if replace_extended_timers(child, enabled) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

fn apply_extended_timers(settings: &mut Value, enabled: bool) -> Result<(), String> {
    if !settings.is_object() {
        return Err("The saved settings manager entry is not a JSON object.".into());
    }
    if !replace_extended_timers(settings, enabled) {
        settings
            .as_object_mut()
            .expect("checked above")
            .insert(EXTENDED_TIMERS_KEY.into(), Value::Bool(enabled));
    }
    Ok(())
}

fn read_user_data(prefix_pfx_dir: &Path) -> Result<(PathBuf, Vec<u8>, Value), String> {
    let path = tmp2_user_data_path(prefix_pfx_dir);
    let contents = fs::read(&path).map_err(|error| {
        format!(
            "Could not read {}: {error}. Launch The Jackbox Party Pack 6 once so it creates its save data.",
            path.display()
        )
    })?;
    let value: Value = serde_json::from_slice(&contents).map_err(|error| {
        format!(
            "The TMP2 save data {} is not valid JSON: {error}",
            path.display()
        )
    })?;
    Ok((path, contents, value))
}

/// Read the game's own `TriviaDeath2ExtendedTimers` setting. A missing setting
/// means the game default (off).
pub(crate) fn get_tmp2_extended_timers(prefix_pfx_dir: &Path) -> Result<bool, String> {
    let (path, _, user_data) = read_user_data(prefix_pfx_dir)?;
    let entry = user_data
        .get(SETTINGS_MANAGER_KEY)
        .ok_or_else(|| format!("{} has no {SETTINGS_MANAGER_KEY} entry.", path.display()))?;
    let settings = settings_value(entry)?;
    Ok(find_extended_timers(&settings).unwrap_or(false))
}

fn edit_user_data(user_data: &mut Value, enabled: bool) -> Result<(), String> {
    let entry = user_data
        .get_mut(SETTINGS_MANAGER_KEY)
        .ok_or_else(|| format!("The TMP2 save data has no {SETTINGS_MANAGER_KEY} entry."))?;
    match entry {
        Value::String(text) => {
            let mut settings: Value = serde_json::from_str(text).map_err(|error| {
                format!("The saved settings manager entry is not valid JSON: {error}")
            })?;
            apply_extended_timers(&mut settings, enabled)?;
            *text = serde_json::to_string(&settings).map_err(|error| {
                format!("Could not encode the saved settings manager entry: {error}")
            })?;
            Ok(())
        }
        Value::Object(_) => apply_extended_timers(entry, enabled),
        _ => Err("The saved settings manager entry has an unexpected format.".into()),
    }
}

/// Turn TMP2's built-in extended timers on or off. Only the game's own setting
/// is changed; the original save file is backed up before the first edit and
/// every later edit is gated on the file still matching the launcher.
pub(crate) fn set_tmp2_extended_timers(
    prefix_pfx_dir: &Path,
    enabled: bool,
    app_data_dir: &Path,
) -> Result<(), String> {
    let path = tmp2_user_data_path(prefix_pfx_dir);
    let key = store::install_key(prefix_pfx_dir);
    let _lock = store::InstallLock::acquire(app_data_dir, &key)?;

    let (_, current, mut user_data) = read_user_data(prefix_pfx_dir)?;
    let current_hash = store::hash_bytes(&current);
    let mut state = read_state(app_data_dir, &key)?.unwrap_or_else(ModsState::new);

    if let Some(record) = &state.tmp2_timers {
        if !store::paths_match(&record.user_data_file, &path) {
            return Err(
                "The launcher record points at a different TMP2 save file. Nothing was changed."
                    .into(),
            );
        }
        if current_hash != record.applied_hash && current_hash != record.original_hash {
            return Err(
                "The TMP2 save file changed outside the launcher. It was left untouched so another mod or the game is not overwritten."
                    .into(),
            );
        }
    }

    let (backup_path, original_hash) = match &state.tmp2_timers {
        Some(record) if current_hash != record.original_hash => verified_backup(
            app_data_dir,
            &key,
            &record.backup_path,
            &record.original_hash,
            "TMP2 save file",
        )?,
        _ => ensure_backup(app_data_dir, &key, "UserData", "sav", &current)?,
    };

    edit_user_data(&mut user_data, enabled)?;
    let updated = serde_json::to_vec_pretty(&user_data)
        .map_err(|error| format!("Could not encode the TMP2 save data: {error}"))?;
    let applied_hash = store::hash_bytes(&updated);

    let fresh = fs::read(&path)
        .map_err(|error| format!("Could not re-read {}: {error}", path.display()))?;
    if fresh != current {
        return Err(
            "The TMP2 save file changed while the launcher was preparing the change. Nothing was written."
                .into(),
        );
    }

    state.schema = MODS_SCHEMA;
    state.tmp2_timers = Some(Tmp2TimersRecord {
        user_data_file: store::path_string(&path),
        backup_path: store::path_string(&backup_path),
        original_hash,
        applied_hash,
        enabled,
        applied_at: store::unix_now(),
    });
    write_state(app_data_dir, &key, &state)?;
    store::atomic_write(&path, &updated)
}

/// True when a launcher-made backup of the TMP2 save file exists.
pub(crate) fn tmp2_timer_backup_available(prefix_pfx_dir: &Path, app_data_dir: &Path) -> bool {
    let key = store::install_key(prefix_pfx_dir);
    if let Ok(Some(state)) = read_state(app_data_dir, &key) {
        if let Some(record) = &state.tmp2_timers {
            if Path::new(&record.backup_path).is_file() {
                return true;
            }
        }
    }
    find_backup(app_data_dir, &key, "UserData-", ".original.sav").is_some()
}

/// Put the original save file bytes back, with the same hash gates as the
/// Push the Button restore.
pub(crate) fn restore_tmp2_extended_timers(
    prefix_pfx_dir: &Path,
    app_data_dir: &Path,
) -> Result<(), String> {
    let path = tmp2_user_data_path(prefix_pfx_dir);
    let key = store::install_key(prefix_pfx_dir);
    let _lock = store::InstallLock::acquire(app_data_dir, &key)?;

    let state = read_state(app_data_dir, &key)?
        .ok_or_else(|| "There is no launcher-managed TMP2 timer change to restore.".to_string())?;
    let record = state
        .tmp2_timers
        .ok_or_else(|| "There is no launcher-managed TMP2 timer change to restore.".to_string())?;
    if !store::paths_match(&record.user_data_file, &path) {
        return Err("The launcher backup belongs to a different TMP2 save file.".into());
    }

    let current =
        fs::read(&path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let current_hash = store::hash_bytes(&current);
    if current_hash != record.applied_hash && current_hash != record.original_hash {
        return Err(
            "The TMP2 save file changed outside the launcher. It was not overwritten; the launcher backup is still available."
                .into(),
        );
    }
    if current_hash == record.original_hash {
        return remove_state(app_data_dir, &key);
    }

    let (backup_path, _) = verified_backup(
        app_data_dir,
        &key,
        &record.backup_path,
        &record.original_hash,
        "TMP2 save file",
    )?;
    let backup = fs::read(&backup_path).map_err(|error| {
        format!(
            "Could not read the launcher's TMP2 save backup {}: {error}",
            backup_path.display()
        )
    })?;
    store::atomic_write(&path, &backup)?;
    remove_state(app_data_dir, &key)
}

#[cfg(test)]
mod tests;
