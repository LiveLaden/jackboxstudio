use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use tempfile::tempdir;

const VANILLA_BANK: &str = r#"{
  "customMetadata": { "keep": true },
  "content": [
    {
      "id": "100",
      "text": "Original one",
      "questionAudio": "Original one",
      "choices": [
        { "text": "A", "correct": true, "color": "red" },
        { "text": "B", "correct": false },
        { "text": "C", "correct": false },
        { "text": "D", "correct": false }
      ],
      "introAudio": null,
      "outro": null,
      "editorNote": "keep-entry"
    },
    {
      "id": "200",
      "text": "Original two",
      "questionAudio": "Original two",
      "choices": [
        { "text": "A", "correct": false },
        { "text": "B", "correct": true },
        { "text": "C", "correct": false },
        { "text": "D", "correct": false }
      ],
      "introAudio": null,
      "outro": null
    }
  ]
}"#;

fn write_bank(root: &Path, contents: &str) -> PathBuf {
    let file = root.join("games/TriviaDeath2/content/TDQuestion.jet");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, contents).unwrap();
    file
}

fn assets_dir(root: &Path) -> PathBuf {
    root.join("games/TriviaDeath2/content/TDQuestion")
}

fn fake_install(parent: &Path) -> PathBuf {
    let root = parent.join(GAME_DIR_NAME);
    write_bank(&root, VANILLA_BANK);
    fs::create_dir_all(assets_dir(&root).join("100")).unwrap();
    root
}

fn prompt(id: &str, text: &str, spoken: Option<&str>) -> Prompt {
    Prompt {
        id: id.into(),
        text: text.into(),
        question_audio: spoken.map(str::to_string),
        choices: vec![
            Choice {
                text: "First".into(),
                correct: true,
                extra: BTreeMap::new(),
            },
            Choice {
                text: "Second".into(),
                correct: false,
                extra: BTreeMap::new(),
            },
            Choice {
                text: "Third".into(),
                correct: false,
                extra: BTreeMap::new(),
            },
            Choice {
                text: "Fourth".into(),
                correct: false,
                extra: BTreeMap::new(),
            },
        ],
        extra: BTreeMap::new(),
    }
}

fn pack_with(questions: Vec<Prompt>) -> QuestionPack {
    QuestionPack {
        format: PACK_FORMAT.into(),
        version: PACK_VERSION,
        game: GAME_ID.into(),
        pack_id: "test-pack".into(),
        name: "Test Pack".into(),
        author: "Tester".into(),
        questions,
        extra: BTreeMap::new(),
    }
}

fn sample_pack() -> QuestionPack {
    pack_with(vec![prompt(
        "prompt-1",
        "Which answer is right?",
        Some("Which answer is right?"),
    )])
}

fn test_prompt() -> Prompt {
    prompt(
        "prompt-1",
        "This is a TEST question?",
        Some("This is a TEST question?"),
    )
}

fn test_audio() -> Vec<u8> {
    ogg(9)
}

fn apply_test(root: &Path, app: &Path) -> Result<InstallStatus, String> {
    apply_test_question(
        &root.to_string_lossy(),
        "test-pack",
        "Test Pack",
        &test_prompt(),
        &test_audio(),
        app,
    )
}

fn ogg(tag: u8) -> Vec<u8> {
    let mut bytes = b"OggS".to_vec();
    for offset in 0..64_u8 {
        bytes.push(tag.wrapping_add(offset));
    }
    bytes
}

fn audio_for(pack: &QuestionPack) -> PromptAudioMap {
    pack.questions
        .iter()
        .enumerate()
        .map(|(index, question)| (question.id.clone(), ogg(index as u8)))
        .collect()
}

fn apply(root: &Path, pack: &QuestionPack, app: &Path) -> Result<InstallStatus, String> {
    let audio = audio_for(pack);
    apply_pack(&root.to_string_lossy(), pack, &audio, app)
}

fn apply_replace(root: &Path, pack: &QuestionPack, app: &Path) -> Result<InstallStatus, String> {
    let audio = audio_for(pack);
    apply_pack_replace(&root.to_string_lossy(), pack, &audio, app)
}

fn restore(root: &Path, app: &Path) -> Result<InstallStatus, String> {
    restore_game(&root.to_string_lossy(), app)
}

fn inspect(root: &Path, app: &Path) -> Result<InstallStatus, String> {
    inspect_game(&root.to_string_lossy(), app)
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn vdf_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\")
}

fn manifest(build: &str, flags: &str) -> String {
    format!(
        r#""AppState"
{{
    "appid" "1005300"
    "name" "The Jackbox Party Pack 6"
    "StateFlags" "{flags}"
    "installdir" "The Jackbox Party Pack 6"
    "buildid" "{build}"
}}"#
    )
}

/// A fake Steam client plus a library on another folder, mirroring the real
/// Linux layout without touching the live install.
fn fake_steam(parent: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let steam = parent.join("Steam");
    let library = parent.join("SteamLibrary");
    let root = library.join("steamapps/common").join(GAME_DIR_NAME);
    write_bank(&root, VANILLA_BANK);
    fs::create_dir_all(assets_dir(&root).join("100")).unwrap();

    let steamapps = library.join("steamapps");
    fs::create_dir_all(&steamapps).unwrap();
    fs::write(
        steamapps.join("appmanifest_1005300.acf"),
        manifest("15293851", "4"),
    )
    .unwrap();

    fs::create_dir_all(steam.join("steamapps")).unwrap();
    let folders = format!(
        r#""libraryfolders"
{{
    "0"
    {{
        "path" "{}"
    }}
    "1"
    {{
        "path" "{}"
    }}
}}"#,
        vdf_path(&steam),
        vdf_path(&library)
    );
    fs::write(steam.join("steamapps/libraryfolders.vdf"), folders).unwrap();

    (steam, library, root)
}

#[test]
fn pack_round_trips_as_versioned_json() {
    let pack = sample_pack();
    let encoded = serde_json::to_string(&pack).unwrap();
    let parsed = parse_pack(&encoded).unwrap();
    assert_eq!(parsed.pack_id, "test-pack");
    assert_eq!(parsed.name, pack.name);
    assert_eq!(parsed.questions[0].choices.len(), 4);
}

#[test]
fn pack_without_package_id_migrates_to_a_deterministic_legacy_identity() {
    let value = {
        let mut value = serde_json::to_value(sample_pack()).unwrap();
        value.as_object_mut().unwrap().remove("packId");
        value["futurePack"] = json!({ "keep": true });
        value
    };

    let pack = parse_pack(&value.to_string()).unwrap();
    assert!(pack.pack_id.starts_with("legacy-"));
    assert!(pack.pack_id.chars().all(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
    }));
    assert!(pack.pack_id.len() <= MAX_ID_CHARS);
    assert_eq!(pack.extra["futurePack"], json!({ "keep": true }));

    let again = parse_pack(&value.to_string()).unwrap();
    assert_eq!(again.pack_id, pack.pack_id);

    let temp = tempdir().unwrap();
    let path = temp.path().join("legacy.tmp2pack");
    export_pack(&path, &pack).unwrap();
    let imported = parse_pack(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(imported.pack_id, pack.pack_id);
    assert_eq!(imported.extra["futurePack"], json!({ "keep": true }));
}

#[test]
fn rejects_path_like_package_id() {
    let mut pack = sample_pack();
    pack.pack_id = "../../evil".into();
    let error = validate_pack(&pack).unwrap_err();
    assert!(error.contains("package ID"));
}

#[test]
fn rejects_question_with_multiple_correct_answers() {
    let mut pack = sample_pack();
    pack.questions[0].choices[1].correct = true;
    assert!(validate_pack(&pack).unwrap_err().contains("exactly one"));
}

#[test]
fn rejects_duplicate_prompt_ids() {
    let mut pack = sample_pack();
    pack.questions
        .push(prompt("prompt-1", "Another question?", None));
    assert!(validate_pack(&pack).unwrap_err().contains("duplicate"));
}

#[test]
fn rejects_question_without_four_choices() {
    let mut pack = sample_pack();
    pack.questions[0].choices.pop();
    assert!(validate_pack(&pack).unwrap_err().contains("four"));
}

#[test]
fn steam_vdf_parses_escaped_paths_and_manifest() {
    let vdf = steam::parse_vdf(
        r#""libraryfolders"
        {
            "0" { "path" "D:\\SteamLibrary" }
            "1" { "path" "/mnt/games/Steam" }
        }"#,
    )
    .unwrap();
    let folders = vdf.get("libraryfolders").unwrap();
    assert_eq!(
        folders.get("0").unwrap().get("path").unwrap().as_str(),
        Some(r"D:\SteamLibrary")
    );

    let parsed = steam::parse_manifest(&manifest("15293851", "4")).unwrap();
    assert_eq!(parsed.installdir, GAME_DIR_NAME);
    assert_eq!(parsed.build_id.as_deref(), Some("15293851"));
    assert_eq!(parsed.state_flags, Some(4));
}

#[test]
fn steam_manifest_rejects_unsafe_installdir() {
    let error =
        steam::parse_manifest(r#""AppState" { "appid" "1005300" "installdir" "../Outside" }"#)
            .unwrap_err();
    assert!(error.contains("unsafe"));

    let error = steam::parse_manifest(
        r#""AppState" { "appid" "999" "installdir" "The Jackbox Party Pack 6" }"#,
    )
    .unwrap_err();
    assert!(error.contains("1005300"));
}

#[test]
fn detects_install_from_library_folders() {
    let temp = tempdir().unwrap();
    let (steam, _library, _root) = fake_steam(temp.path());
    let app = temp.path().join("launcher-data");

    let status = detect_in_roots(&[steam], &app).unwrap().unwrap();
    assert_eq!(status.game_build_id.as_deref(), Some("15293851"));
    assert!(status.game_root.ends_with(GAME_DIR_NAME));
    assert_eq!(status.question_count, 2);
    assert!(!status.installed);
}

#[test]
fn apply_appends_exact_main_entry_and_sidecar() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let pack = sample_pack();
    let audio = audio_for(&pack);

    let status = apply(&root, &pack, &app).unwrap();
    assert!(status.installed);
    assert!(!status.test_mode);
    assert_eq!(status.question_count, 3);
    assert_eq!(status.pack_name.as_deref(), Some("Test Pack"));

    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    let entries = bank["content"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries[2],
        json!({
            "id": "201",
            "text": "Which answer is right?",
            "questionAudio": "Which answer is right?",
            "choices": [
                { "text": "First", "correct": true },
                { "text": "Second", "correct": false },
                { "text": "Third", "correct": false },
                { "text": "Fourth", "correct": false }
            ],
            "introAudio": null,
            "outro": null
        })
    );

    let question_dir = assets_dir(&root).join("201");
    let sidecar = read_json(&question_dir.join("data.jet"));
    assert_eq!(
        sidecar,
        json!({
            "fields": [
                { "t": "B", "v": "false", "n": "HasIntro" },
                { "t": "A", "v": "introAudio", "n": "Intro" },
                { "t": "B", "v": "true", "n": "HasQ" },
                { "t": "A", "v": "questionAudio", "n": "Q", "s": "Which answer is right?" },
                { "t": "B", "v": "false", "n": "HasPic" },
                { "t": "G", "v": "image", "n": "Pic" },
                { "t": "B", "v": "false", "n": "HasVamp" },
                { "t": "A", "v": "pictureVamp", "n": "Vamp" }
            ]
        })
    );
    assert_eq!(
        fs::read(question_dir.join("questionAudio.ogg")).unwrap(),
        audio["prompt-1"]
    );
}

#[test]
fn spoken_text_is_distinct_from_visible_text() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let pack = pack_with(vec![prompt(
        "prompt-1",
        "Visible words",
        Some("Spoken words"),
    )]);
    assert_eq!(spoken_text(&pack.questions[0]), "Spoken words");
    assert_eq!(
        spoken_text(&prompt("prompt-2", "Visible only", None)),
        "Visible only"
    );
    assert_eq!(
        spoken_text(&prompt("prompt-2", "Visible only", Some("   "))),
        "Visible only"
    );

    apply(&root, &pack, &app).unwrap();

    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    assert_eq!(bank["content"][2]["text"], "Visible words");
    assert_eq!(bank["content"][2]["questionAudio"], "Spoken words");
    let sidecar = read_json(&assets_dir(&root).join("201/data.jet"));
    assert_eq!(sidecar["fields"][3]["s"], "Spoken words");
}

#[test]
fn apply_preserves_unknown_vanilla_fields() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    apply(&root, &sample_pack(), &app).unwrap();

    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    assert_eq!(bank["customMetadata"], json!({ "keep": true }));
    assert_eq!(bank["content"][0]["editorNote"], "keep-entry");
    assert_eq!(bank["content"][0]["choices"][0]["color"], "red");

    let original: Value = serde_json::from_str(VANILLA_BANK).unwrap();
    assert_eq!(bank["content"][0], original["content"][0]);
    assert_eq!(bank["content"][1], original["content"][1]);
}

#[test]
fn allocates_ids_skipping_json_and_asset_dirs() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    fs::create_dir_all(assets_dir(&root).join("201")).unwrap();
    fs::write(assets_dir(&root).join("201/keep.txt"), b"keep").unwrap();

    let app = temp.path().join("launcher-data");
    let pack = pack_with(vec![
        prompt("prompt-1", "First new question?", None),
        prompt("prompt-2", "Second new question?", None),
    ]);
    apply(&root, &pack, &app).unwrap();

    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    let entries = bank["content"].as_array().unwrap();
    assert_eq!(entries[2]["id"], "202");
    assert_eq!(entries[3]["id"], "203");
    assert!(assets_dir(&root).join("202/data.jet").is_file());
    assert!(assets_dir(&root).join("203/data.jet").is_file());
    assert!(assets_dir(&root).join("201/keep.txt").is_file());
}

#[test]
fn allocates_ids_above_every_sibling_content_pool() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let content = root.join("games/TriviaDeath2/content");
    fs::create_dir_all(assets_dir(&root).join("201")).unwrap();

    let final_round: Vec<Value> = (104422..=104427)
        .map(|id| json!({ "id": id.to_string() }))
        .collect();
    fs::write(
        content.join("TDFinalRound.jet"),
        json!({ "content": final_round }).to_string(),
    )
    .unwrap();
    fs::create_dir_all(content.join("TDFinalRound/104422")).unwrap();

    let app = temp.path().join("launcher-data");
    let pack = pack_with(vec![
        prompt("prompt-1", "First new question?", None),
        prompt("prompt-2", "Second new question?", None),
    ]);
    apply(&root, &pack, &app).unwrap();

    let bank = read_json(&content.join("TDQuestion.jet"));
    let entries = bank["content"].as_array().unwrap();
    let allocated: Vec<u64> = entries[2..]
        .iter()
        .map(|entry| entry["id"].as_str().unwrap().parse().unwrap())
        .collect();
    assert_eq!(allocated.len(), 2);
    assert_eq!(allocated[0], 104428);
    assert!(allocated.iter().all(|id| *id >= 104428));

    // Globally unique against the main bank, its folders, the sibling pool and
    // the sibling's folders.
    let mut globally_used: HashSet<u64> = [100, 200, 201].into_iter().collect();
    globally_used.extend(104422..=104427);
    for id in &allocated {
        assert!(
            globally_used.insert(*id),
            "{id} collides with existing TMP2 content"
        );
    }
    for id in &allocated {
        assert!(
            assets_dir(&root)
                .join(id.to_string())
                .join("data.jet")
                .is_file()
        );
    }
}

#[test]
fn malformed_sibling_content_file_does_not_block_allocation() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let content = root.join("games/TriviaDeath2/content");
    fs::write(content.join("TDBroken.jet"), "{ this is not json").unwrap();

    let app = temp.path().join("launcher-data");
    let pack = pack_with(vec![prompt("prompt-1", "New question?", None)]);
    apply(&root, &pack, &app).unwrap();

    let bank = read_json(&content.join("TDQuestion.jet"));
    assert_eq!(bank["content"][2]["id"], "201");
}

#[test]
fn manifest_content_is_never_reserved() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let content = root.join("games/TriviaDeath2/content");
    fs::write(
        content.join("manifest.jet"),
        json!({ "content": [{ "id": "999999" }] }).to_string(),
    )
    .unwrap();

    let app = temp.path().join("launcher-data");
    let pack = pack_with(vec![prompt("prompt-1", "New question?", None)]);
    apply(&root, &pack, &app).unwrap();

    let bank = read_json(&content.join("TDQuestion.jet"));
    assert_eq!(bank["content"][2]["id"], "201");
}

#[test]
fn install_restore_round_trip_removes_only_recorded_assets() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let assets = assets_dir(&root);
    fs::create_dir_all(assets.join("legacy-assets")).unwrap();
    fs::write(assets.join("legacy-assets/custom.png"), b"user file").unwrap();
    fs::write(assets.join("keep.txt"), b"loose file").unwrap();

    let original = fs::read(root.join("games/TriviaDeath2/content/TDQuestion.jet")).unwrap();
    let pack = pack_with(vec![
        prompt("prompt-1", "First new question?", None),
        prompt("prompt-2", "Second new question?", None),
    ]);
    let installed = apply(&root, &pack, &app).unwrap();
    assert!(installed.installed);
    assert_eq!(installed.question_count, 4);

    let restored = restore(&root, &app).unwrap();
    assert!(!restored.installed);
    assert_eq!(
        fs::read(root.join("games/TriviaDeath2/content/TDQuestion.jet")).unwrap(),
        original
    );
    assert!(!assets.join("201").exists());
    assert!(!assets.join("202").exists());
    assert!(assets.join("legacy-assets/custom.png").is_file());
    assert!(assets.join("keep.txt").is_file());

    let leftovers = fs::read_dir(app.join("state"))
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false);
    assert!(!leftovers);
    let journals = fs::read_dir(app.join("journal"))
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false);
    assert!(!journals);
}

#[test]
fn refuses_restore_after_external_change() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply(&root, &sample_pack(), &app).unwrap();
    fs::write(
        &question_file,
        br#"{"content":[{"id":"999","text":"External","choices":[{"text":"A","correct":true},{"text":"B","correct":false},{"text":"C","correct":false},{"text":"D","correct":false}],"introAudio":null,"outro":null}]}"#,
    )
    .unwrap();

    let error = restore(&root, &app).unwrap_err();
    assert!(error.contains("changed outside"));

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    assert!(status.needs_attention);
}

#[test]
fn refuses_apply_after_external_change() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply(&root, &sample_pack(), &app).unwrap();
    fs::write(
        &question_file,
        br#"{"content":[{"id":"999","text":"External","choices":[{"text":"A","correct":true},{"text":"B","correct":false},{"text":"C","correct":false},{"text":"D","correct":false}],"introAudio":null,"outro":null}]}"#,
    )
    .unwrap();

    let mut other = sample_pack();
    other.pack_id = "other-pack".into();
    let audio = audio_for(&other);
    let error = apply_pack(&root.to_string_lossy(), &other, &audio, &app).unwrap_err();
    assert!(error.contains("changed outside"));
}

#[test]
fn refuses_restore_after_build_change() {
    let temp = tempdir().unwrap();
    let (_steam, library, root) = fake_steam(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();

    let installed = apply_pack(&path, &sample_pack(), &audio_for(&sample_pack()), &app).unwrap();
    assert_eq!(installed.game_build_id.as_deref(), Some("15293851"));

    fs::write(
        library.join("steamapps/appmanifest_1005300.acf"),
        manifest("16000000", "4"),
    )
    .unwrap();

    let status = inspect_game(&path, &app).unwrap();
    assert!(!status.installed);
    assert!(status.needs_attention);

    let error = restore_game(&path, &app).unwrap_err();
    assert!(error.contains("updated"));
}

#[test]
fn refuses_install_while_steam_reports_an_update() {
    let temp = tempdir().unwrap();
    let (_steam, library, root) = fake_steam(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();

    fs::write(
        library.join("steamapps/appmanifest_1005300.acf"),
        manifest("15293851", "2"),
    )
    .unwrap();

    let error = apply_pack(&path, &sample_pack(), &audio_for(&sample_pack()), &app).unwrap_err();
    assert!(error.contains("fully installed"));
}

#[test]
fn journal_recovery_rolls_back_before_bank_commit() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let pack = sample_pack();
    let audio = audio_for(&pack);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    let error = apply_pack_with_faults(
        &path,
        &pack,
        &audio,
        &app,
        Faults {
            fail_after_artifacts: Some(1),
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert!(store::journal_exists(&app, &key));
    assert!(assets_dir(&root).join("201/data.jet").is_file());

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    assert_eq!(fs::read(&question_file).unwrap(), VANILLA_BANK.as_bytes());
    assert!(!assets_dir(&root).join("201").exists());
    assert!(!store::journal_exists(&app, &key));
}

#[test]
fn journal_recovery_finalizes_after_bank_commit() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let pack = sample_pack();
    let audio = audio_for(&pack);

    let error = apply_pack_with_faults(
        &path,
        &pack,
        &audio,
        &app,
        Faults {
            fail_after_bank: true,
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert!(store::journal_exists(&app, &key));

    let status = inspect(&root, &app).unwrap();
    assert!(status.installed);
    assert_eq!(status.pack_name.as_deref(), Some("Test Pack"));
    assert_eq!(status.question_count, 3);
    assert!(!store::journal_exists(&app, &key));

    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    assert_eq!(bank["content"].as_array().unwrap().len(), 3);
}

#[test]
fn restore_journal_recovery_rolls_forward_before_bank_commit() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply(&root, &sample_pack(), &app).unwrap();
    let modded = fs::read(&question_file).unwrap();
    let error = restore_game_with_faults(
        &path,
        &app,
        Faults {
            fail_before_restore_bank: true,
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert!(store::journal_exists(&app, &key));
    assert_eq!(fs::read(&question_file).unwrap(), modded);

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    assert_eq!(fs::read(&question_file).unwrap(), VANILLA_BANK.as_bytes());
    assert!(!assets_dir(&root).join("201").exists());
    assert!(!store::journal_exists(&app, &key));
}

#[test]
fn restore_journal_recovery_finishes_cleanup_after_bank_commit() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply(&root, &sample_pack(), &app).unwrap();
    let error = restore_game_with_faults(
        &path,
        &app,
        Faults {
            fail_after_restore_bank: true,
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert_eq!(fs::read(&question_file).unwrap(), VANILLA_BANK.as_bytes());
    assert!(store::journal_exists(&app, &key));

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    assert!(!assets_dir(&root).join("201").exists());
    assert!(!store::journal_exists(&app, &key));
}

#[test]
fn restore_quarantines_an_edited_generated_folder() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);

    apply(&root, &sample_pack(), &app).unwrap();
    fs::write(
        assets_dir(&root).join("201/data.jet"),
        br#"{"edited":true}"#,
    )
    .unwrap();

    let status = restore(&root, &app).unwrap();
    assert!(!status.installed);
    assert!(!status.warnings.is_empty());
    assert!(!assets_dir(&root).join("201").exists());

    let quarantine = app.join("backups").join(&key).join("quarantine");
    let entries: Vec<_> = fs::read_dir(&quarantine)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].join("data.jet").is_file());
}

#[test]
fn reapplying_the_same_pack_is_idempotent() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");

    let first = apply(&root, &sample_pack(), &app).unwrap();
    assert_eq!(first.question_count, 3);

    let second = apply(&root, &sample_pack(), &app).unwrap();
    assert!(second.installed);
    assert_eq!(second.question_count, 3);

    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    assert_eq!(bank["content"].as_array().unwrap().len(), 3);
}

#[test]
fn refuses_a_second_pack_while_one_is_active() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");

    apply(&root, &sample_pack(), &app).unwrap();

    let mut other = sample_pack();
    other.pack_id = "other-pack".into();
    other.name = "Other Pack".into();
    let audio = audio_for(&other);
    let error = apply_pack(&root.to_string_lossy(), &other, &audio, &app).unwrap_err();
    assert!(error.contains("already applied"));
}

#[test]
fn replace_mode_clears_the_pool_and_restores_byte_identically() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let assets = assets_dir(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");
    let original = fs::read(&question_file).unwrap();
    fs::write(assets.join("100/data.jet"), b"vanilla sidecar").unwrap();
    let pack = sample_pack();
    let audio = audio_for(&pack);

    let status = apply_replace(&root, &pack, &app).unwrap();
    assert!(status.installed);
    assert!(!status.test_mode);
    assert_eq!(status.question_count, 1);
    assert_eq!(status.pack_id.as_deref(), Some("test-pack"));

    let bank = read_json(&question_file);
    assert_eq!(bank["customMetadata"], json!({ "keep": true }));
    let entries = bank["content"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["text"], "Which answer is right?");

    let state = store::read_state(&app, &key).unwrap().unwrap();
    assert_eq!(state.artifacts.len(), 1);
    let artifact = &state.artifacts[0];
    let directory = PathBuf::from(&artifact.dir);
    assert!(directory.join("data.jet").is_file());
    assert_eq!(
        fs::read(directory.join("questionAudio.ogg")).unwrap(),
        audio["prompt-1"]
    );
    assert!(store::artifact_matches(artifact).unwrap());
    // Vanilla entries keep their own assets.
    assert_eq!(
        fs::read(assets.join("100/data.jet")).unwrap(),
        b"vanilla sidecar"
    );

    let restored = restore(&root, &app).unwrap();
    assert!(!restored.installed);
    assert_eq!(fs::read(&question_file).unwrap(), original);
    assert_eq!(
        fs::read(assets.join("100/data.jet")).unwrap(),
        b"vanilla sidecar"
    );
    assert!(!directory.exists());
}

#[test]
fn replace_mode_reapplies_an_edited_pack_without_manual_restore() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");
    let original = fs::read(&question_file).unwrap();

    let mut pack = sample_pack();
    apply_replace(&root, &pack, &app).unwrap();

    pack.questions[0].text = "An edited question?".into();
    pack.questions[0].question_audio = Some("An edited question?".into());
    let status = apply_replace(&root, &pack, &app).unwrap();
    assert!(status.installed);
    assert_eq!(status.question_count, 1);

    let bank = read_json(&question_file);
    let entries = bank["content"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["text"], "An edited question?");
    assert_eq!(bank["customMetadata"], json!({ "keep": true }));

    let state = store::read_state(&app, &key).unwrap().unwrap();
    assert_eq!(state.artifacts.len(), 1);
    assert!(store::artifact_matches(&state.artifacts[0]).unwrap());
    let sidecar =
        fs::read_to_string(PathBuf::from(&state.artifacts[0].dir).join("data.jet")).unwrap();
    assert!(sidecar.contains("An edited question?"));

    restore(&root, &app).unwrap();
    assert_eq!(fs::read(&question_file).unwrap(), original);
}

#[test]
fn replace_mode_refuses_a_different_pack_while_active() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply_replace(&root, &sample_pack(), &app).unwrap();
    let installed = fs::read(&question_file).unwrap();

    let mut other = sample_pack();
    other.pack_id = "other-pack".into();
    other.name = "Other Pack".into();
    let error = apply_replace(&root, &other, &app).unwrap_err();
    assert!(error.contains("already applied"));
    assert_eq!(fs::read(&question_file).unwrap(), installed);
}

#[test]
fn replace_mode_reapplying_the_same_pack_is_idempotent() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    let first = apply_replace(&root, &sample_pack(), &app).unwrap();
    assert_eq!(first.question_count, 1);
    let installed = fs::read(&question_file).unwrap();

    let second = apply_replace(&root, &sample_pack(), &app).unwrap();
    assert!(second.installed);
    assert_eq!(second.question_count, 1);
    assert_eq!(fs::read(&question_file).unwrap(), installed);
}

#[test]
fn refuses_missing_or_invalid_audio() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let pack = sample_pack();
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");
    let original = fs::read(&question_file).unwrap();

    let error =
        apply_pack(&root.to_string_lossy(), &pack, &PromptAudioMap::new(), &app).unwrap_err();
    assert!(error.contains("missing generated audio"));
    assert_eq!(fs::read(&question_file).unwrap(), original);

    let audio: PromptAudioMap = [("prompt-1".to_string(), b"not an ogg".to_vec())]
        .into_iter()
        .collect();
    let error = apply_pack(&root.to_string_lossy(), &pack, &audio, &app).unwrap_err();
    assert!(error.contains("invalid OGG"));
    assert_eq!(fs::read(&question_file).unwrap(), original);
}

#[test]
fn rejects_bank_without_a_content_array() {
    let temp = tempdir().unwrap();
    let file = temp.path().join("TDQuestion.jet");
    fs::write(&file, br#"{"rows":[]}"#).unwrap();
    assert!(read_bank(&file).is_err());
    fs::write(&file, br#"{"content":[]}"#).unwrap();
    assert!(read_bank(&file).is_err());
}

#[test]
fn restore_without_an_install_is_a_clear_error() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let error = restore(&root, &app).unwrap_err();
    assert!(error.contains("no launcher-managed"));
}

#[test]
fn export_and_import_round_trip() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("pack.tmp2pack");
    let pack = sample_pack();

    export_pack(&path, &pack).unwrap();
    let imported = parse_pack(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(imported.pack_id, pack.pack_id);
    assert_eq!(imported.questions.len(), pack.questions.len());
    assert!(path.is_file());
}

#[test]
fn refuses_to_remove_artifacts_outside_the_question_folder() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    apply(&root, &sample_pack(), &app).unwrap();

    let sentinel = temp.path().join("sentinel");
    fs::create_dir_all(&sentinel).unwrap();
    fs::write(sentinel.join("data.jet"), b"keep").unwrap();

    let state_file = app.join("state").join(format!("{key}.json"));
    let mut state = read_json(&state_file);
    state["artifacts"][0]["dir"] = json!(sentinel.to_string_lossy());
    fs::write(&state_file, serde_json::to_vec_pretty(&state).unwrap()).unwrap();

    let error = restore(&root, &app).unwrap_err();
    assert!(error.contains("unexpected question folder"));
    assert!(sentinel.join("data.jet").is_file());
}

#[test]
fn refuses_to_restore_from_a_backup_outside_launcher_data() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    apply(&root, &sample_pack(), &app).unwrap();

    let outside = temp.path().join("outside.jet");
    fs::write(&outside, VANILLA_BANK).unwrap();
    let state_file = app.join("state").join(format!("{key}.json"));
    let mut state = read_json(&state_file);
    state["backupFile"] = json!(outside.to_string_lossy());
    fs::write(&state_file, serde_json::to_vec_pretty(&state).unwrap()).unwrap();

    let error = restore(&root, &app).unwrap_err();
    assert!(error.contains("outside the launcher data folder"));
}

#[test]
fn restore_cleans_up_when_the_bank_is_already_original() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply(&root, &sample_pack(), &app).unwrap();
    fs::write(&question_file, VANILLA_BANK).unwrap();

    // The bank no longer needs a backup to be cleaned up; removing it must not
    // strand the generated sidecars.
    let backup_dir = app.join("backups").join(&key);
    for entry in fs::read_dir(&backup_dir).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.starts_with("TDQuestion-"))
            .unwrap_or(false)
        {
            fs::remove_file(path).unwrap();
        }
    }

    let status = restore(&root, &app).unwrap();
    assert!(!status.installed);
    assert!(!assets_dir(&root).join("201").exists());
    assert!(!app.join("state").join(format!("{key}.json")).exists());
}

#[test]
fn rejects_more_than_300_questions() {
    let prompts = (0..=MAX_QUESTIONS)
        .map(|index| prompt(&format!("q{index}"), "Question?", None))
        .collect();
    let error = validate_pack(&pack_with(prompts)).unwrap_err();
    assert!(error.contains("300"));
}

#[test]
fn enforces_pack_text_limits() {
    let mut pack = sample_pack();
    pack.questions[0].text = "x".repeat(MAX_VISIBLE_CHARS + 1);
    assert!(validate_pack(&pack).unwrap_err().contains("visible text"));

    let mut pack = sample_pack();
    pack.questions[0].question_audio = Some("x".repeat(MAX_SPOKEN_CHARS + 1));
    assert!(validate_pack(&pack).unwrap_err().contains("spoken text"));

    let mut pack = sample_pack();
    pack.questions[0].choices[0].text = "x".repeat(MAX_CHOICE_CHARS + 1);
    assert!(validate_pack(&pack).unwrap_err().contains("answer choice"));

    let mut pack = sample_pack();
    pack.questions[0].text = "x".repeat(MAX_VISIBLE_CHARS);
    pack.questions[0].question_audio = Some("y".repeat(MAX_SPOKEN_CHARS));
    pack.questions[0].choices[0].text = "z".repeat(MAX_CHOICE_CHARS);
    assert!(validate_pack(&pack).is_ok());
}

#[test]
fn rejects_unsafe_ids_and_control_characters() {
    for bad_id in ["has space", "a/b", "a\\b", "a:b", ".."] {
        let mut pack = sample_pack();
        pack.questions[0].id = bad_id.into();
        assert!(
            validate_pack(&pack).unwrap_err().contains("package ID"),
            "{bad_id}"
        );
    }

    let mut pack = sample_pack();
    pack.questions[0].text = "bad\u{0}text".into();
    assert!(validate_pack(&pack).unwrap_err().contains("control"));

    let mut pack = sample_pack();
    pack.questions[0].choices[1].text = "bad\u{1}text".into();
    assert!(validate_pack(&pack).unwrap_err().contains("control"));

    let mut pack = sample_pack();
    pack.name = "bad\u{7f}name".into();
    assert!(validate_pack(&pack).unwrap_err().contains("control"));
}

#[test]
fn rejects_package_input_over_ten_mib() {
    let oversized = "x".repeat(MAX_PACK_BYTES + 1);
    let error = parse_pack(&oversized).unwrap_err();
    assert!(error.contains("MiB"));
}

#[test]
fn preserves_unknown_package_fields_through_import_and_export() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("future.tmp2pack");
    let raw = json!({
        "format": PACK_FORMAT,
        "version": PACK_VERSION,
        "game": GAME_ID,
        "packId": "future-pack",
        "name": "Future",
        "author": "Tester",
        "futurePack": { "keep": true },
        "questions": [{
            "id": "prompt-1",
            "text": "Question?",
            "questionAudio": "Question?",
            "futurePrompt": 7,
            "choices": [
                { "text": "A", "correct": true, "futureChoice": "a" },
                { "text": "B", "correct": false },
                { "text": "C", "correct": false },
                { "text": "D", "correct": false }
            ]
        }]
    });

    let pack = parse_pack(&raw.to_string()).unwrap();
    assert_eq!(pack.extra["futurePack"], json!({ "keep": true }));
    assert_eq!(pack.questions[0].extra["futurePrompt"], json!(7));
    assert_eq!(
        pack.questions[0].choices[0].extra["futureChoice"],
        json!("a")
    );

    export_pack(&path, &pack).unwrap();
    let written: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(written["futurePack"], json!({ "keep": true }));
    assert_eq!(written["questions"][0]["futurePrompt"], json!(7));
    assert_eq!(
        written["questions"][0]["choices"][0]["futureChoice"],
        json!("a")
    );

    let round_tripped = parse_pack(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(round_tripped.extra["futurePack"], json!({ "keep": true }));
    assert_eq!(round_tripped.questions[0].extra["futurePrompt"], json!(7));
    assert_eq!(
        round_tripped.questions[0].choices[0].extra["futureChoice"],
        json!("a")
    );
}

const EXTERNAL_BANK: &str = r#"{
  "content": [{
    "id": "999",
    "text": "External question",
    "questionAudio": "External question",
    "choices": [
      { "text": "A", "correct": true },
      { "text": "B", "correct": false },
      { "text": "C", "correct": false },
      { "text": "D", "correct": false }
    ],
    "introAudio": null,
    "outro": null
  }]
}"#;

#[test]
fn toctou_bank_change_rolls_back_sidecars_and_leaves_new_bank() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let pack = sample_pack();
    let audio = audio_for(&pack);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    let error = apply_pack_with_faults(
        &path,
        &pack,
        &audio,
        &app,
        Faults {
            replace_bank_before_commit: Some(EXTERNAL_BANK),
            ..Faults::default()
        },
    )
    .unwrap_err();

    assert!(error.contains("changed while the pack was being prepared"));
    assert_eq!(fs::read(&question_file).unwrap(), EXTERNAL_BANK.as_bytes());
    assert!(!assets_dir(&root).join("201").exists());
    assert!(!store::journal_exists(&app, &key));
    assert!(store::read_state(&app, &key).unwrap().is_none());
}

#[cfg(unix)]
#[test]
fn atomic_write_preserves_existing_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempdir().unwrap();
    let path = temp.path().join("existing.jet");
    fs::write(&path, b"old").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();

    store::atomic_write(&path, b"new").unwrap();

    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
}

#[cfg(unix)]
#[test]
fn restore_quarantines_a_symlinked_artifact_child() {
    use std::os::unix::fs::symlink;

    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    apply(&root, &sample_pack(), &app).unwrap();

    let outside = temp.path().join("outside.txt");
    fs::write(&outside, b"outside contents").unwrap();
    let data = assets_dir(&root).join("201/data.jet");
    fs::remove_file(&data).unwrap();
    symlink(&outside, &data).unwrap();

    let status = restore(&root, &app).unwrap();
    assert!(!status.installed);
    assert!(!assets_dir(&root).join("201").exists());

    let quarantine = app.join("backups").join(&key).join("quarantine");
    let entry = fs::read_dir(&quarantine)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let quarantined_data = entry.join("data.jet");
    assert!(
        fs::symlink_metadata(&quarantined_data)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&outside).unwrap(), b"outside contents");
}

#[cfg(unix)]
#[test]
fn restore_quarantines_a_symlinked_artifact_directory() {
    use std::os::unix::fs::symlink;

    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    apply(&root, &sample_pack(), &app).unwrap();

    let outside_dir = temp.path().join("outside-dir");
    fs::create_dir_all(&outside_dir).unwrap();
    fs::write(outside_dir.join("keep.txt"), b"keep").unwrap();
    let generated = assets_dir(&root).join("201");
    fs::remove_dir_all(&generated).unwrap();
    symlink(&outside_dir, &generated).unwrap();

    let status = restore(&root, &app).unwrap();
    assert!(!status.installed);
    assert_eq!(fs::read(outside_dir.join("keep.txt")).unwrap(), b"keep");

    let quarantine = app.join("backups").join(&key).join("quarantine");
    let entry = fs::read_dir(&quarantine)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(
        fs::symlink_metadata(&entry)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[cfg(unix)]
#[test]
fn quarantine_copy_fallback_refuses_symlinks() {
    use std::os::unix::fs::symlink;

    let temp = tempdir().unwrap();
    let source = temp.path().join("source");
    fs::create_dir_all(&source).unwrap();
    let outside = temp.path().join("outside.txt");
    fs::write(&outside, b"outside").unwrap();
    symlink(&outside, source.join("link.txt")).unwrap();

    let error = store::copy_dir(&source, &temp.path().join("copy")).unwrap_err();
    assert!(error.contains("symlink"));
    assert_eq!(fs::read(&outside).unwrap(), b"outside");
}

#[test]
fn detect_reports_malformed_candidates_instead_of_not_found() {
    let temp = tempdir().unwrap();
    let steam = temp.path().join("Steam");
    let library = temp.path().join("MalformedLibrary");
    let root = library.join("steamapps/common").join(GAME_DIR_NAME);
    write_bank(&root, "{ not valid json");
    let steamapps = library.join("steamapps");
    fs::create_dir_all(&steamapps).unwrap();
    fs::write(
        steamapps.join("appmanifest_1005300.acf"),
        manifest("15293851", "4"),
    )
    .unwrap();
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(
        steam.join("steamapps/libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" }} "1" {{ "path" "{}" }} }}"#,
            vdf_path(&steam),
            vdf_path(&library)
        ),
    )
    .unwrap();

    let error = detect_in_roots(&[steam], &temp.path().join("launcher-data")).unwrap_err();
    assert!(error.contains("none could be read"));
    assert!(error.contains("not valid JSON"));
}

#[test]
fn detect_prefers_a_valid_candidate_over_a_malformed_one() {
    let temp = tempdir().unwrap();
    let steam = temp.path().join("Steam");
    let bad_library = temp.path().join("BadLibrary");
    let good_library = temp.path().join("GoodLibrary");

    let bad_root = bad_library.join("steamapps/common").join(GAME_DIR_NAME);
    write_bank(&bad_root, "{ not valid json");
    let good_root = good_library.join("steamapps/common").join(GAME_DIR_NAME);
    write_bank(&good_root, VANILLA_BANK);
    fs::create_dir_all(assets_dir(&good_root).join("100")).unwrap();

    for library in [&bad_library, &good_library] {
        let steamapps = library.join("steamapps");
        fs::create_dir_all(&steamapps).unwrap();
        fs::write(
            steamapps.join("appmanifest_1005300.acf"),
            manifest("15293851", "4"),
        )
        .unwrap();
    }

    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(
        steam.join("steamapps/libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" }} "1" {{ "path" "{}" }} "2" {{ "path" "{}" }} }}"#,
            vdf_path(&steam),
            vdf_path(&bad_library),
            vdf_path(&good_library)
        ),
    )
    .unwrap();

    let status = detect_in_roots(&[steam], &temp.path().join("launcher-data"))
        .unwrap()
        .unwrap();
    assert_eq!(status.question_count, 2);
    assert_eq!(
        status.game_root,
        store::canonical_path(&good_root).to_string_lossy()
    );
}

#[test]
fn detect_returns_none_when_no_install_exists() {
    let temp = tempdir().unwrap();
    let steam = temp.path().join("Steam");
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(
        steam.join("steamapps/libraryfolders.vdf"),
        r#""libraryfolders" { "0" { "path" "/nonexistent/steam" } }"#,
    )
    .unwrap();

    let status = detect_in_roots(&[steam], &temp.path().join("launcher-data")).unwrap();
    assert!(status.is_none());
}

#[test]
fn steam_state_recheck_detects_build_and_flag_changes() {
    let temp = tempdir().unwrap();
    let (_steam, library, root) = fake_steam(temp.path());
    let game = resolve_game(&root.to_string_lossy()).unwrap();
    assert!(steam_state_unchanged(&game, game.build_id.as_deref(), game.state_flags).unwrap());

    fs::write(
        library.join("steamapps/appmanifest_1005300.acf"),
        manifest("16000000", "4"),
    )
    .unwrap();
    assert!(!steam_state_unchanged(&game, game.build_id.as_deref(), game.state_flags).unwrap());

    fs::write(
        library.join("steamapps/appmanifest_1005300.acf"),
        manifest("15293851", "2"),
    )
    .unwrap();
    assert!(!steam_state_unchanged(&game, game.build_id.as_deref(), game.state_flags).unwrap());
}

#[test]
fn restore_cleans_recorded_folders_when_original_after_build_change() {
    let temp = tempdir().unwrap();
    let (_steam, library, root) = fake_steam(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);

    apply_pack(&path, &sample_pack(), &audio_for(&sample_pack()), &app).unwrap();
    fs::write(
        library.join("steamapps/appmanifest_1005300.acf"),
        manifest("16000000", "4"),
    )
    .unwrap();
    fs::write(
        root.join("games/TriviaDeath2/content/TDQuestion.jet"),
        VANILLA_BANK,
    )
    .unwrap();

    let unrelated = assets_dir(&root).join("legacy-assets");
    fs::create_dir_all(&unrelated).unwrap();
    fs::write(unrelated.join("keep.txt"), b"keep").unwrap();

    let status = restore_game(&path, &app).unwrap();
    assert!(!status.installed);
    assert!(!assets_dir(&root).join("201").exists());
    assert!(unrelated.join("keep.txt").is_file());
    assert!(store::read_state(&app, &key).unwrap().is_none());
    assert!(!store::journal_exists(&app, &key));
}

#[test]
fn detect_reports_a_candidate_that_is_missing_its_bank() {
    let temp = tempdir().unwrap();
    let steam = temp.path().join("Steam");
    let library = temp.path().join("EmptyGameLibrary");
    let root = library.join("steamapps/common").join(GAME_DIR_NAME);
    fs::create_dir_all(&root).unwrap();

    let steamapps = library.join("steamapps");
    fs::create_dir_all(&steamapps).unwrap();
    fs::write(
        steamapps.join("appmanifest_1005300.acf"),
        manifest("15293851", "4"),
    )
    .unwrap();
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(
        steam.join("steamapps/libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" }} "1" {{ "path" "{}" }} }}"#,
            vdf_path(&steam),
            vdf_path(&library)
        ),
    )
    .unwrap();

    let error = detect_in_roots(&[steam], &temp.path().join("launcher-data")).unwrap_err();
    assert!(error.contains("none could be read"));
    assert!(error.contains("TDQuestion.jet"));
}

#[test]
fn restore_toctou_bank_change_leaves_the_current_bank_and_state() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply(&root, &sample_pack(), &app).unwrap();
    let error = restore_game_with_faults(
        &path,
        &app,
        Faults {
            replace_bank_before_restore_commit: Some(EXTERNAL_BANK),
            ..Faults::default()
        },
    )
    .unwrap_err();

    assert!(error.contains("changed while the launcher was preparing the restore"));
    assert_eq!(fs::read(&question_file).unwrap(), EXTERNAL_BANK.as_bytes());
    assert!(assets_dir(&root).join("201/data.jet").is_file());
    assert!(!store::journal_exists(&app, &key));
    assert!(store::read_state(&app, &key).unwrap().is_some());
}

#[test]
fn pending_restore_does_not_write_an_older_bank_after_a_build_change() {
    let temp = tempdir().unwrap();
    let (_steam, library, root) = fake_steam(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply_pack(&path, &sample_pack(), &audio_for(&sample_pack()), &app).unwrap();
    let modded = fs::read(&question_file).unwrap();
    restore_game_with_faults(
        &path,
        &app,
        Faults {
            fail_before_restore_bank: true,
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(store::journal_exists(&app, &key));

    fs::write(
        library.join("steamapps/appmanifest_1005300.acf"),
        manifest("16000000", "4"),
    )
    .unwrap();

    let status = inspect_game(&path, &app).unwrap();
    assert!(!status.installed);
    assert!(status.needs_attention);
    assert_eq!(fs::read(&question_file).unwrap(), modded);
    assert!(store::read_state(&app, &key).unwrap().is_some());
    assert!(!store::journal_exists(&app, &key));
}

#[test]
fn changed_build_and_original_bank_leaves_a_changed_game_folder_in_place() {
    let temp = tempdir().unwrap();
    let (_steam, library, root) = fake_steam(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);

    apply_pack(&path, &sample_pack(), &audio_for(&sample_pack()), &app).unwrap();

    // Simulate Steam changing the build without touching the bank, then adding
    // a game-owned folder at a numeric ID the launcher recorded.
    fs::write(
        library.join("steamapps/appmanifest_1005300.acf"),
        manifest("16000000", "4"),
    )
    .unwrap();
    fs::write(
        root.join("games/TriviaDeath2/content/TDQuestion.jet"),
        VANILLA_BANK,
    )
    .unwrap();

    let generated = assets_dir(&root).join("201");
    fs::remove_dir_all(&generated).unwrap();
    fs::create_dir_all(&generated).unwrap();
    fs::write(generated.join("steam-owned.txt"), b"new game content").unwrap();

    let status = restore_game(&path, &app).unwrap();
    assert!(!status.installed);
    assert!(status.needs_attention);
    assert!(
        status
            .warnings
            .iter()
            .any(|warning| warning.contains("201"))
    );

    // The changed folder remains in the game, untouched, and was not moved.
    assert_eq!(
        fs::read(generated.join("steam-owned.txt")).unwrap(),
        b"new game content"
    );
    let quarantine = app.join("backups").join(&key).join("quarantine");
    assert!(!quarantine.exists());

    // Enough state remains for an explicit retry/review.
    assert!(store::read_state(&app, &key).unwrap().is_some());
    assert!(!store::journal_exists(&app, &key));

    let retried = restore_game(&path, &app).unwrap();
    assert!(!retried.installed);
    assert!(fs::read(generated.join("steam-owned.txt")).is_ok());
    assert!(store::read_state(&app, &key).unwrap().is_some());
}

#[test]
fn test_mode_replaces_the_pool_with_24_unique_copies() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);

    let status = apply_test(&root, &app).unwrap();
    assert!(status.installed);
    assert!(status.test_mode);
    assert_eq!(status.question_count, TEST_POOL_SIZE);
    let name = status.pack_name.clone().unwrap();
    assert!(name.starts_with("Test Mode:"));
    assert!(name.contains("Test Pack"));
    let pack_id = status.pack_id.clone().unwrap();
    assert!(pack_id.starts_with("tmp2-test-"));
    assert_ne!(pack_id, "test-pack");

    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    assert_eq!(bank["customMetadata"], json!({ "keep": true }));
    let entries = bank["content"].as_array().unwrap();
    assert_eq!(entries.len(), TEST_POOL_SIZE);

    let spoken = spoken_text(&test_prompt());
    let mut game_ids = HashSet::new();
    for (index, entry) in entries.iter().enumerate() {
        let expected_id = 201 + index as u64;
        assert_eq!(entry, &main_question(&test_prompt(), expected_id, &spoken));
        let id = entry["id"].as_str().unwrap();
        assert_eq!(id, expected_id.to_string());
        assert!(game_ids.insert(id.to_string()));
    }

    let state = store::read_state(&app, &key).unwrap().unwrap();
    assert!(state.test_mode);
    assert_eq!(state.artifacts.len(), TEST_POOL_SIZE);
    let prompt_ids: HashSet<_> = state
        .artifacts
        .iter()
        .map(|artifact| artifact.prompt_id.clone())
        .collect();
    assert_eq!(prompt_ids.len(), TEST_POOL_SIZE);
    assert!(!prompt_ids.contains("prompt-1"));
    assert!(prompt_ids.iter().all(|id| valid_safe_id(id)));
    for artifact in &state.artifacts {
        assert_eq!(
            artifact.game_id.parse::<u64>().unwrap().to_string(),
            artifact.game_id
        );
        let directory = PathBuf::from(&artifact.dir);
        assert_eq!(read_json(&directory.join("data.jet")), sidecar(&spoken));
        assert_eq!(
            fs::read(directory.join("questionAudio.ogg")).unwrap(),
            test_audio()
        );
        assert!(store::artifact_matches(artifact).unwrap());
    }
}

#[test]
fn test_mode_restore_is_byte_identical_and_leaves_vanilla_assets() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let assets = assets_dir(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    fs::write(assets.join("100/data.jet"), b"vanilla sidecar").unwrap();
    fs::write(assets.join("100/questionAudio.ogg"), b"vanilla audio").unwrap();
    let original = fs::read(&question_file).unwrap();

    let installed = apply_test(&root, &app).unwrap();
    assert!(installed.test_mode);
    assert_eq!(
        fs::read(assets.join("100/data.jet")).unwrap(),
        b"vanilla sidecar"
    );
    assert_eq!(
        fs::read(assets.join("100/questionAudio.ogg")).unwrap(),
        b"vanilla audio"
    );

    let restored = restore(&root, &app).unwrap();
    assert!(!restored.installed);
    assert!(!restored.test_mode);
    assert_eq!(fs::read(&question_file).unwrap(), original);
    assert_eq!(
        fs::read(assets.join("100/data.jet")).unwrap(),
        b"vanilla sidecar"
    );
    assert_eq!(
        fs::read(assets.join("100/questionAudio.ogg")).unwrap(),
        b"vanilla audio"
    );
    for id in 201..=224_u64 {
        assert!(
            !assets.join(id.to_string()).exists(),
            "test folder {id} should be removed"
        );
    }
}

#[test]
fn normal_and_test_modes_refuse_each_other() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    apply(&root, &sample_pack(), &app).unwrap();
    let after_normal = fs::read(&question_file).unwrap();
    let error = apply_test(&root, &app).unwrap_err();
    assert!(error.contains("normal question pack is already applied"));
    assert_eq!(fs::read(&question_file).unwrap(), after_normal);

    restore(&root, &app).unwrap();

    apply_test(&root, &app).unwrap();
    let after_test = fs::read(&question_file).unwrap();
    let mut other = sample_pack();
    other.pack_id = "other-pack".into();
    let audio = audio_for(&other);
    let error = apply_pack(&root.to_string_lossy(), &other, &audio, &app).unwrap_err();
    assert!(error.contains("test question pool is active"));
    assert_eq!(fs::read(&question_file).unwrap(), after_test);

    // Restore remains the only explicit exit path from test mode.
    restore(&root, &app).unwrap();
    assert_eq!(fs::read(&question_file).unwrap(), VANILLA_BANK.as_bytes());
}

#[test]
fn test_mode_reapplies_a_changed_prompt_and_stays_idempotent() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);

    let first = apply_test(&root, &app).unwrap();
    let first_pack_id = first.pack_id.clone().unwrap();

    // The identical prompt still short-circuits without touching the pool.
    let again = apply_test(&root, &app).unwrap();
    assert_eq!(again.pack_id.as_deref(), Some(first_pack_id.as_str()));
    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    assert_eq!(bank["content"].as_array().unwrap().len(), TEST_POOL_SIZE);

    // A changed prompt re-installs instead of refusing.
    let mut changed = test_prompt();
    changed.text = "A different TEST question?".into();
    changed.question_audio = Some("A different TEST question?".into());
    let status = apply_test_question(
        &root.to_string_lossy(),
        "test-pack",
        "Test Pack",
        &changed,
        &test_audio(),
        &app,
    )
    .unwrap();
    assert!(status.installed);
    assert!(status.test_mode);
    assert_ne!(status.pack_id.as_deref(), Some(first_pack_id.as_str()));

    let bank = read_json(&root.join("games/TriviaDeath2/content/TDQuestion.jet"));
    let entries = bank["content"].as_array().unwrap();
    assert_eq!(entries.len(), TEST_POOL_SIZE);
    assert!(
        entries
            .iter()
            .all(|entry| entry["text"] == "A different TEST question?")
    );

    let state = store::read_state(&app, &key).unwrap().unwrap();
    assert_eq!(state.artifacts.len(), TEST_POOL_SIZE);
    assert!(
        state
            .artifacts
            .iter()
            .all(|artifact| store::artifact_matches(artifact).unwrap())
    );
}

#[test]
fn test_journal_recovery_rolls_back_before_bank_commit() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let assets = assets_dir(&root);
    let question_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");

    let error = apply_test_question_with_faults(
        &path,
        "test-pack",
        "Test Pack",
        &test_prompt(),
        &test_audio(),
        &app,
        Faults {
            fail_after_artifacts: Some(TEST_POOL_SIZE),
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    let journal = store::read_journal(&app, &key).unwrap().unwrap();
    assert!(journal.test_mode);
    assert_eq!(journal.artifacts.len(), TEST_POOL_SIZE);
    assert!(assets.join("201/data.jet").is_file());
    assert!(assets.join("224/data.jet").is_file());

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    assert!(!status.test_mode);
    assert_eq!(fs::read(&question_file).unwrap(), VANILLA_BANK.as_bytes());
    assert!(!assets.join("201").exists());
    assert!(!assets.join("224").exists());
    assert!(!store::journal_exists(&app, &key));
}

#[test]
fn test_journal_recovery_finalizes_after_bank_commit() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);

    let error = apply_test_question_with_faults(
        &path,
        "test-pack",
        "Test Pack",
        &test_prompt(),
        &test_audio(),
        &app,
        Faults {
            fail_after_bank: true,
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert!(store::journal_exists(&app, &key));

    let status = inspect(&root, &app).unwrap();
    assert!(status.installed);
    assert!(status.test_mode);
    assert_eq!(status.question_count, TEST_POOL_SIZE);
    assert!(!store::journal_exists(&app, &key));
    let state = store::read_state(&app, &key).unwrap().unwrap();
    assert!(state.test_mode);
    assert_eq!(state.artifacts.len(), TEST_POOL_SIZE);
}

#[test]
fn test_mode_build_change_cleanup_keeps_changed_folders_in_place() {
    let temp = tempdir().unwrap();
    let (_steam, library, root) = fake_steam(temp.path());
    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();
    let key = store::install_key(&root);
    let assets = assets_dir(&root);

    apply_test_question(
        &path,
        "test-pack",
        "Test Pack",
        &test_prompt(),
        &test_audio(),
        &app,
    )
    .unwrap();

    fs::write(
        library.join("steamapps/appmanifest_1005300.acf"),
        manifest("16000000", "4"),
    )
    .unwrap();
    fs::write(
        root.join("games/TriviaDeath2/content/TDQuestion.jet"),
        VANILLA_BANK,
    )
    .unwrap();

    let changed = assets.join("205");
    fs::remove_dir_all(&changed).unwrap();
    fs::create_dir_all(&changed).unwrap();
    fs::write(changed.join("steam-owned.txt"), b"new game content").unwrap();

    let status = restore_game(&path, &app).unwrap();
    assert!(!status.installed);
    assert!(status.needs_attention);
    assert!(
        status
            .warnings
            .iter()
            .any(|warning| warning.contains("205"))
    );

    for id in 201..=224_u64 {
        if id == 205 {
            continue;
        }
        assert!(
            !assets.join(id.to_string()).exists(),
            "recorded test folder {id} should be removed"
        );
    }
    assert_eq!(
        fs::read(changed.join("steam-owned.txt")).unwrap(),
        b"new game content"
    );
    assert!(assets.join("100").exists());

    let quarantine = app.join("backups").join(&key).join("quarantine");
    assert!(!quarantine.exists());
    assert!(store::read_state(&app, &key).unwrap().is_some());
    assert!(!store::journal_exists(&app, &key));
}
