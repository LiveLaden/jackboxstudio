use super::*;
use serde_json::{Value, json};
use tempfile::tempdir;

const TUNEABLES: &str = r#"{
  "unknownTop": { "keep": [1, 2, 3] },
  "content": [
    {
      "gameTimerInMinutesPerPlayer": { "4": 5, "5": 8, "future": 99 },
      "otherSetting": "keep-me"
    },
    { "id": "second-entry", "untouched": true }
  ]
}"#;

const STRING_USER_DATA: &str = r#"{"TopLevelUnknown":{"keep":true},"SETTINGS_MANAGER_KEY":"{\"TriviaDeath2ExtendedTimers\":false,\"OtherSetting\":7}","AnotherKey":"x"}"#;
const OBJECT_USER_DATA: &str =
    r#"{"SETTINGS_MANAGER_KEY":{"TriviaDeath2ExtendedTimers":false,"OtherSetting":"keep"}}"#;
const MISSING_SETTING_USER_DATA: &str = r#"{"SETTINGS_MANAGER_KEY":{"OtherSetting":1}}"#;

fn timer(entries: &[(&str, u32)]) -> BTreeMap<String, u32> {
    entries
        .iter()
        .map(|(players, minutes)| (players.to_string(), *minutes))
        .collect()
}

fn intro_root(parent: &Path) -> PathBuf {
    let root = parent.join("The Jackbox Party Pack 6");
    let video = root.join(INTRO_VIDEO);
    fs::create_dir_all(video.parent().unwrap()).unwrap();
    fs::write(&video, b"fake usm video").unwrap();
    root
}

fn ptb_root(parent: &Path) -> PathBuf {
    let root = parent.join("The Jackbox Party Pack 6");
    let file = root.join(PTB_TUNEABLES);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, TUNEABLES).unwrap();
    root
}

fn pfx_with_user_data(parent: &Path, contents: &str) -> PathBuf {
    let pfx = parent.join("steamapps/compatdata/1005300/pfx");
    let file = pfx.join(TMP2_USER_DATA);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, contents).unwrap();
    pfx
}

fn backup_files(app: &Path, key: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(backup_dir(app, key))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    files.sort();
    files
}

// ---------------------------------------------------------------------------
// Intro video
// ---------------------------------------------------------------------------

#[test]
fn intro_skip_renames_and_restores_the_video() {
    let temp = tempdir().unwrap();
    let root = intro_root(temp.path());
    let video = root.join(INTRO_VIDEO);
    let skipped = root.join(INTRO_VIDEO_SKIPPED);

    assert!(!intro_skip_active(&root));
    set_intro_skip(&root, true).unwrap();
    assert!(intro_skip_active(&root));
    assert!(!video.exists());
    assert_eq!(fs::read(&skipped).unwrap(), b"fake usm video");

    // Repeating the same choice is a no-op.
    set_intro_skip(&root, true).unwrap();
    assert!(intro_skip_active(&root));

    set_intro_skip(&root, false).unwrap();
    assert!(!intro_skip_active(&root));
    assert_eq!(fs::read(&video).unwrap(), b"fake usm video");
    assert!(!skipped.exists());

    set_intro_skip(&root, false).unwrap();
    assert!(video.exists());
}

#[test]
fn intro_skip_refuses_when_the_video_is_missing() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("The Jackbox Party Pack 6");
    fs::create_dir_all(&root).unwrap();

    let error = set_intro_skip(&root, true).unwrap_err();
    assert!(error.contains("missing"), "{error}");
    let error = set_intro_skip(&root, false).unwrap_err();
    assert!(error.contains("missing"), "{error}");
    assert!(!intro_skip_active(&root));
}

#[test]
fn intro_skip_refuses_an_ambiguous_pair() {
    let temp = tempdir().unwrap();
    let root = intro_root(temp.path());
    fs::write(root.join(INTRO_VIDEO_SKIPPED), b"older copy").unwrap();

    assert!(set_intro_skip(&root, true).is_err());
    assert!(set_intro_skip(&root, false).is_err());
    assert!(root.join(INTRO_VIDEO).is_file());
    assert!(root.join(INTRO_VIDEO_SKIPPED).is_file());
}

// ---------------------------------------------------------------------------
// Push the Button timer
// ---------------------------------------------------------------------------

#[test]
fn ptb_timer_round_trips_and_preserves_unknown_fields() {
    let temp = tempdir().unwrap();
    let root = ptb_root(temp.path());
    let app = temp.path().join("launcher-data");
    let file = root.join(PTB_TUNEABLES);

    let read = get_ptb_game_timer(&root).unwrap();
    assert_eq!(read.get("4"), Some(&5));
    assert_eq!(read.get("5"), Some(&8));
    assert_eq!(read.get("future"), Some(&99));

    set_ptb_game_timer(&root, &timer(&[("4", 10), ("6", 20)]), &app).unwrap();

    let written: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(written["unknownTop"], json!({ "keep": [1, 2, 3] }));
    assert_eq!(
        written["content"][1],
        json!({ "id": "second-entry", "untouched": true })
    );
    assert_eq!(written["content"][0]["otherSetting"], "keep-me");
    assert_eq!(
        written["content"][0][PTB_TIMER_FIELD],
        json!({ "4": 10, "5": 8, "6": 20, "future": 99 })
    );

    let read = get_ptb_game_timer(&root).unwrap();
    assert_eq!(
        read,
        timer(&[("4", 10), ("5", 8), ("6", 20), ("future", 99)])
    );
}

#[test]
fn ptb_timer_backs_up_once_and_restores_exact_bytes() {
    let temp = tempdir().unwrap();
    let root = ptb_root(temp.path());
    let app = temp.path().join("launcher-data");
    let file = root.join(PTB_TUNEABLES);
    let key = store::install_key(&root);

    set_ptb_game_timer(&root, &timer(&[("4", 10), ("5", 15)]), &app).unwrap();
    set_ptb_game_timer(&root, &timer(&[("4", 20)]), &app).unwrap();

    let backups = backup_files(&app, &key);
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(&backups[0]).unwrap(), TUNEABLES.as_bytes());
    assert!(ptb_timer_backup_available(&root, &app));

    restore_ptb_game_timer(&root, &app).unwrap();
    assert_eq!(fs::read(&file).unwrap(), TUNEABLES.as_bytes());
    // The backup is kept for inspection after a restore.
    assert!(ptb_timer_backup_available(&root, &app));
    assert_eq!(fs::read(&backups[0]).unwrap(), TUNEABLES.as_bytes());
}

#[test]
fn ptb_timer_refuses_external_changes() {
    let temp = tempdir().unwrap();
    let root = ptb_root(temp.path());
    let app = temp.path().join("launcher-data");
    let file = root.join(PTB_TUNEABLES);

    set_ptb_game_timer(&root, &timer(&[("4", 10)]), &app).unwrap();
    let changed = br#"{"content":[{"gameTimerInMinutesPerPlayer":{"4":99}}]}"#;
    fs::write(&file, changed).unwrap();

    assert!(set_ptb_game_timer(&root, &timer(&[("4", 20)]), &app).is_err());
    assert!(restore_ptb_game_timer(&root, &app).is_err());
    assert_eq!(fs::read(&file).unwrap(), changed);
}

#[test]
fn ptb_timer_validates_player_counts_and_minutes() {
    let temp = tempdir().unwrap();
    let root = ptb_root(temp.path());
    let app = temp.path().join("launcher-data");

    for bad in [
        timer(&[("3", 5)]),
        timer(&[("11", 5)]),
        timer(&[("4", 0)]),
        timer(&[("4", 61)]),
        BTreeMap::new(),
    ] {
        assert!(set_ptb_game_timer(&root, &bad, &app).is_err(), "{bad:?}");
    }
    assert_eq!(
        fs::read(root.join(PTB_TUNEABLES)).unwrap(),
        TUNEABLES.as_bytes()
    );
}

#[test]
fn ptb_timer_refuses_when_the_file_is_missing() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("The Jackbox Party Pack 6");
    fs::create_dir_all(&root).unwrap();
    let app = temp.path().join("launcher-data");

    assert!(get_ptb_game_timer(&root).is_err());
    assert!(set_ptb_game_timer(&root, &timer(&[("4", 10)]), &app).is_err());
    assert!(restore_ptb_game_timer(&root, &app).is_err());
}

// ---------------------------------------------------------------------------
// Push the Button aliens, traps and testers
// ---------------------------------------------------------------------------

const FULL_TUNEABLES: &str = r#"{
  "content": [
    {
      "id": "Gameplay",
      "gameTimerInMinutesPerPlayer": { "4": 5, "5": 8 },
      "numAliensPerPlayer": { "4": 1, "5": 2, "6": 2, "7": 3, "8": 3, "9": 3, "10": 3 },
      "trapsPerAlienPerPlayer": { "4": 2, "5": 2, "6": 2, "7": 2, "8": 2, "9": 2, "10": 2 },
      "testConfig": {
        "Writing": { "numTestersPerPlayer": { "4": 2, "5": 2 }, "keep": 1 },
        "Drawing": { "numTestersPerPlayer": { "4": 2 }, "keep": 2 },
        "Rating": { "numTestersPerPlayer": { "4": 2 } },
        "Morality": { "numTestersPerPlayer": { "4": 2 } },
        "CodeWord": { "numTestersPerPlayer": { "4": 2 }, "cooldownPerPlayer": { "4": 5 } },
        "PushTheButton": { "numVotesNeededToPassPerPlayer": { "4": 2 }, "numPlayersToIsolatePerPlayer": { "4": 1 } }
      },
      "otherSetting": "keep-me"
    },
    { "id": "second-entry", "untouched": true }
  ]
}"#;

fn full_ptb_root(parent: &Path) -> PathBuf {
    let root = parent.join("The Jackbox Party Pack 6");
    let file = root.join(PTB_TUNEABLES);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, FULL_TUNEABLES).unwrap();
    root
}

fn testers(entries: &[(&str, &[(&str, u32)])]) -> BTreeMap<String, BTreeMap<String, u32>> {
    entries
        .iter()
        .map(|(pod, values)| {
            let map = values
                .iter()
                .map(|(players, count)| (players.to_string(), *count))
                .collect();
            (pod.to_string(), map)
        })
        .collect()
}

#[test]
fn ptb_gameplay_mods_round_trip_and_share_one_backup() {
    let temp = tempdir().unwrap();
    let root = full_ptb_root(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let file = root.join(PTB_TUNEABLES);

    assert_eq!(get_ptb_aliens(&root).unwrap().get("10"), Some(&3));
    assert_eq!(get_ptb_traps(&root).unwrap().get("4"), Some(&2));
    assert_eq!(
        get_ptb_testers(&root).unwrap()["Writing"].get("5"),
        Some(&2)
    );
    assert_eq!(get_ptb_cooldown(&root).unwrap().get("4"), Some(&5));

    // Four different writes, one shared backup of the original file.
    set_ptb_game_timer(&root, &timer(&[("4", 12)]), &app).unwrap();
    set_ptb_aliens(&root, &timer(&[("4", 2), ("10", 4)]), &app).unwrap();
    set_ptb_traps(&root, &timer(&[("4", 0), ("10", 10)]), &app).unwrap();
    set_ptb_testers(
        &root,
        &testers(&[("Writing", &[("4", 6)]), ("CodeWord", &[("4", 3)])]),
        &app,
    )
    .unwrap();
    set_ptb_cooldown(&root, &timer(&[("4", 8), ("10", 0)]), &app).unwrap();

    let backups = backup_files(&app, &key);
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(&backups[0]).unwrap(), FULL_TUNEABLES.as_bytes());

    let written: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let gameplay = &written["content"][0];
    assert_eq!(gameplay[PTB_TIMER_FIELD], json!({ "4": 12, "5": 8 }));
    assert_eq!(
        gameplay[PTB_ALIENS_FIELD],
        json!({ "4": 2, "5": 2, "6": 2, "7": 3, "8": 3, "9": 3, "10": 4 })
    );
    assert_eq!(
        gameplay[PTB_TRAPS_FIELD],
        json!({ "4": 0, "5": 2, "6": 2, "7": 2, "8": 2, "9": 2, "10": 10 })
    );
    // Only the given pods changed; sibling keys and the out-of-scope pod stay.
    assert_eq!(
        gameplay[PTB_TEST_CONFIG_FIELD]["Writing"],
        json!({ "numTestersPerPlayer": { "4": 6, "5": 2 }, "keep": 1 })
    );
    assert_eq!(
        gameplay[PTB_TEST_CONFIG_FIELD]["CodeWord"],
        json!({ "numTestersPerPlayer": { "4": 3 }, "cooldownPerPlayer": { "4": 8, "10": 0 } })
    );
    assert_eq!(
        gameplay[PTB_TEST_CONFIG_FIELD]["PushTheButton"],
        json!({ "numVotesNeededToPassPerPlayer": { "4": 2 }, "numPlayersToIsolatePerPlayer": { "4": 1 } })
    );
    assert_eq!(gameplay["otherSetting"], "keep-me");
    assert_eq!(
        written["content"][1],
        json!({ "id": "second-entry", "untouched": true })
    );

    // One restore brings every group, timer included, back byte for byte.
    restore_ptb_game_timer(&root, &app).unwrap();
    assert_eq!(fs::read(&file).unwrap(), FULL_TUNEABLES.as_bytes());
}

#[test]
fn ptb_gameplay_mods_validate_bounds_and_pods() {
    let temp = tempdir().unwrap();
    let root = full_ptb_root(temp.path());
    let app = temp.path().join("launcher-data");

    for bad in [
        timer(&[("4", 0), ("5", 2)]),
        timer(&[("4", 6)]),
        timer(&[("3", 2)]),
        timer(&[("11", 2)]),
        BTreeMap::new(),
    ] {
        assert!(set_ptb_aliens(&root, &bad, &app).is_err(), "aliens {bad:?}");
    }
    for bad in [timer(&[("4", 11)]), timer(&[("4", 0), ("5", 11)])] {
        assert!(set_ptb_traps(&root, &bad, &app).is_err(), "traps {bad:?}");
    }
    for bad in [
        timer(&[("4", 61)]),
        timer(&[("4", 0), ("11", 3)]),
        BTreeMap::new(),
    ] {
        assert!(
            set_ptb_cooldown(&root, &bad, &app).is_err(),
            "cooldown {bad:?}"
        );
    }
    for bad in [
        testers(&[("Writing", &[("4", 0)])]),
        testers(&[("Writing", &[("4", 11)])]),
        testers(&[("Writing", &[])]),
        testers(&[("PushTheButton", &[("4", 2)])]),
        testers(&[("Nope", &[("4", 2)])]),
        BTreeMap::new(),
    ] {
        assert!(
            set_ptb_testers(&root, &bad, &app).is_err(),
            "testers {bad:?}"
        );
    }

    // Everything was rejected before any write.
    assert_eq!(
        fs::read(root.join(PTB_TUNEABLES)).unwrap(),
        FULL_TUNEABLES.as_bytes()
    );
    assert!(backup_files(&app, &store::install_key(&root)).is_empty());
}

#[test]
fn ptb_gameplay_mods_refuse_external_changes() {
    let temp = tempdir().unwrap();
    let root = full_ptb_root(temp.path());
    let app = temp.path().join("launcher-data");
    let file = root.join(PTB_TUNEABLES);

    set_ptb_aliens(&root, &timer(&[("4", 2)]), &app).unwrap();
    fs::write(&file, br#"{"content":[{"numAliensPerPlayer":{"4":9}}]}"#).unwrap();

    assert!(set_ptb_traps(&root, &timer(&[("4", 3)]), &app).is_err());
    assert!(set_ptb_testers(&root, &testers(&[("Writing", &[("4", 3)])]), &app).is_err());
    assert_eq!(
        fs::read(&file).unwrap(),
        br#"{"content":[{"numAliensPerPlayer":{"4":9}}]}"#
    );
}

// ---------------------------------------------------------------------------
// TMP2 extended timers
// ---------------------------------------------------------------------------

#[test]
fn tmp2_extended_timers_handles_string_encoded_settings() {
    let temp = tempdir().unwrap();
    let pfx = pfx_with_user_data(temp.path(), STRING_USER_DATA);
    let app = temp.path().join("launcher-data");
    let file = pfx.join(TMP2_USER_DATA);
    let key = store::install_key(&pfx);

    assert!(!get_tmp2_extended_timers(&pfx).unwrap());
    set_tmp2_extended_timers(&pfx, true, &app).unwrap();
    assert!(get_tmp2_extended_timers(&pfx).unwrap());

    let outer: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(outer["TopLevelUnknown"], json!({ "keep": true }));
    assert_eq!(outer["AnotherKey"], "x");
    let settings: Value =
        serde_json::from_str(outer[SETTINGS_MANAGER_KEY].as_str().unwrap()).unwrap();
    assert_eq!(settings[EXTENDED_TIMERS_KEY], true);
    assert_eq!(settings["OtherSetting"], 7);

    let backups = backup_files(&app, &key);
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(&backups[0]).unwrap(), STRING_USER_DATA.as_bytes());
    assert!(tmp2_timer_backup_available(&pfx, &app));

    restore_tmp2_extended_timers(&pfx, &app).unwrap();
    assert_eq!(fs::read(&file).unwrap(), STRING_USER_DATA.as_bytes());
}

#[test]
fn tmp2_extended_timers_handles_object_settings() {
    let temp = tempdir().unwrap();
    let pfx = pfx_with_user_data(temp.path(), OBJECT_USER_DATA);
    let app = temp.path().join("launcher-data");
    let file = pfx.join(TMP2_USER_DATA);

    assert!(!get_tmp2_extended_timers(&pfx).unwrap());
    set_tmp2_extended_timers(&pfx, true, &app).unwrap();
    assert!(get_tmp2_extended_timers(&pfx).unwrap());

    let outer: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(outer[SETTINGS_MANAGER_KEY][EXTENDED_TIMERS_KEY], true);
    assert_eq!(outer[SETTINGS_MANAGER_KEY]["OtherSetting"], "keep");

    restore_tmp2_extended_timers(&pfx, &app).unwrap();
    assert_eq!(fs::read(&file).unwrap(), OBJECT_USER_DATA.as_bytes());
}

#[test]
fn tmp2_extended_timers_adds_a_missing_setting() {
    let temp = tempdir().unwrap();
    let pfx = pfx_with_user_data(temp.path(), MISSING_SETTING_USER_DATA);
    let app = temp.path().join("launcher-data");
    let file = pfx.join(TMP2_USER_DATA);

    assert!(!get_tmp2_extended_timers(&pfx).unwrap());
    set_tmp2_extended_timers(&pfx, true, &app).unwrap();

    let outer: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(outer[SETTINGS_MANAGER_KEY][EXTENDED_TIMERS_KEY], true);
    assert_eq!(outer[SETTINGS_MANAGER_KEY]["OtherSetting"], 1);
    assert!(get_tmp2_extended_timers(&pfx).unwrap());
}

#[test]
fn tmp2_extended_timers_refuses_external_changes() {
    let temp = tempdir().unwrap();
    let pfx = pfx_with_user_data(temp.path(), OBJECT_USER_DATA);
    let app = temp.path().join("launcher-data");
    let file = pfx.join(TMP2_USER_DATA);

    set_tmp2_extended_timers(&pfx, true, &app).unwrap();
    fs::write(&file, b"{}").unwrap();

    assert!(set_tmp2_extended_timers(&pfx, false, &app).is_err());
    assert!(restore_tmp2_extended_timers(&pfx, &app).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"{}");
}

#[test]
fn tmp2_prefix_is_found_from_the_game_root() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("library");
    let game_root = library.join("steamapps/common/The Jackbox Party Pack 6");
    fs::create_dir_all(&game_root).unwrap();
    let pfx = library.join("steamapps/compatdata/1005300/pfx");
    fs::create_dir_all(&pfx).unwrap();

    assert_eq!(tmp2_prefix_for_game(&game_root).unwrap(), pfx);
}

// ---------------------------------------------------------------------------
// Launcher state
// ---------------------------------------------------------------------------

#[test]
fn mods_state_schema_is_validated() {
    let temp = tempdir().unwrap();
    let root = ptb_root(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let path = state_path(&app, &key);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, r#"{"schema":2,"ptbTimer":null,"tmp2Timers":null}"#).unwrap();

    let error = set_ptb_game_timer(&root, &timer(&[("4", 10)]), &app).unwrap_err();
    assert!(error.contains("schema"), "{error}");
    assert_eq!(
        fs::read(root.join(PTB_TUNEABLES)).unwrap(),
        TUNEABLES.as_bytes()
    );
}
