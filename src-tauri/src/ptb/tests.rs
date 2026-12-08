use super::*;
use crate::modding;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use tempfile::tempdir;

fn vanilla_id(kind: PtbTestKind) -> u64 {
    match kind {
        PtbTestKind::Writing => 100,
        PtbTestKind::Drawing => 200,
        PtbTestKind::Rating => 300,
        PtbTestKind::Morality => 400,
    }
}

fn vanilla_index(kind: PtbTestKind) -> Value {
    json!({
        "episodeid": kind.episode_id(),
        "futureTopLevel": { "keep": true },
        "content": [{
            "id": vanilla_id(kind),
            "difficulty": 0,
            "x": false,
            "alienPrompts": { "ff": [0, 0, 0], "total": [1, 0, 0] },
            "futureRecord": { "keep": true }
        }]
    })
}

fn content_dir(root: &Path) -> PathBuf {
    root.join(CONTENT_RELATIVE)
}

fn index_path(root: &Path, kind: PtbTestKind) -> PathBuf {
    content_dir(root).join(kind.index_file())
}

fn write_index(root: &Path, kind: PtbTestKind, value: &Value) -> Vec<u8> {
    let bytes = serde_json::to_vec_pretty(value).unwrap();
    fs::write(index_path(root, kind), &bytes).unwrap();
    bytes
}

fn read_index_bytes(root: &Path, kind: PtbTestKind) -> Vec<u8> {
    fs::read(index_path(root, kind)).unwrap()
}

fn fake_install(parent: &Path) -> PathBuf {
    let root = parent.join(GAME_DIR_NAME);
    let content = content_dir(&root);
    fs::create_dir_all(&content).unwrap();
    let types: Vec<&str> = PtbTestKind::ALL
        .iter()
        .map(|kind| kind.content_type())
        .collect();
    fs::write(
        content.join(MANIFEST_FILE),
        serde_json::to_vec(&json!({
            "id": "Main",
            "name": "PushTheButton Main",
            "types": types,
        }))
        .unwrap(),
    )
    .unwrap();

    for kind in PtbTestKind::ALL {
        write_index(&root, kind, &vanilla_index(kind));
        let dir = content
            .join(kind.content_type())
            .join(vanilla_id(kind).to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("data.jet"), b"vanilla sidecar").unwrap();
        fs::write(dir.join("promptAudio.ogg"), b"vanilla audio").unwrap();
    }
    root
}

fn prompt(kind: PtbTestKind, id: &str, difficulty: u8) -> PtbPrompt {
    PtbPrompt {
        id: id.into(),
        kind,
        difficulty,
        text: format!("{id} prompt?"),
        spoken: None,
        decoys: vec![
            format!("{id} decoy one"),
            format!("{id} decoy two"),
            format!("{id} decoy three"),
        ],
        extra: BTreeMap::new(),
    }
}

fn pack_with(prompts: Vec<PtbPrompt>) -> PtbPack {
    PtbPack {
        format: PACK_FORMAT.into(),
        version: PACK_VERSION,
        game: GAME_ID.into(),
        pack_id: "test-pack".into(),
        name: "Test Pack".into(),
        author: "Tester".into(),
        prompts,
        extra: BTreeMap::new(),
    }
}

fn sample_pack() -> PtbPack {
    pack_with(vec![
        prompt(PtbTestKind::Writing, "w1", 0),
        prompt(PtbTestKind::Drawing, "d1", 1),
        prompt(PtbTestKind::Rating, "r1", 2),
        prompt(PtbTestKind::Morality, "m1", 1),
    ])
}

fn ogg(tag: u8) -> Vec<u8> {
    let mut bytes = b"OggS".to_vec();
    for offset in 0..64_u8 {
        bytes.push(tag.wrapping_add(offset));
    }
    bytes
}

fn audio_for(pack: &PtbPack) -> PtbAudioMap {
    pack.prompts
        .iter()
        .enumerate()
        .map(|(index, prompt)| (prompt.id.clone(), ogg(index as u8)))
        .collect()
}

fn apply(root: &Path, pack: &PtbPack, app: &Path) -> Result<PtbInstallStatus, String> {
    apply_ptb_pack(&root.to_string_lossy(), pack, &audio_for(pack), app)
}

fn restore(root: &Path, app: &Path) -> Result<PtbInstallStatus, String> {
    restore_ptb_pack(&root.to_string_lossy(), app)
}

fn inspect(root: &Path, app: &Path) -> Result<PtbInstallStatus, String> {
    inspect_ptb_install(&root.to_string_lossy(), app)
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn pack_round_trips_and_preserves_unknown_fields() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("future.ptbpack");
    let raw = json!({
        "format": PACK_FORMAT,
        "version": PACK_VERSION,
        "game": GAME_ID,
        "packId": "future-pack",
        "name": "Future",
        "author": "Tester",
        "futurePack": { "keep": true },
        "prompts": [{
            "id": "prompt-1",
            "kind": "writing",
            "difficulty": 1,
            "text": "A prompt?",
            "spoken": "A spoken prompt?",
            "futurePrompt": 7,
            "decoys": ["one", "two", "three"]
        }]
    });

    let pack = parse_ptb_pack(&raw.to_string()).unwrap();
    assert_eq!(pack.extra["futurePack"], json!({ "keep": true }));
    assert_eq!(pack.prompts[0].extra["futurePrompt"], json!(7));
    assert_eq!(pack.prompts[0].kind, PtbTestKind::Writing);

    export_ptb_pack(&path, &pack).unwrap();
    let written: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(written["futurePack"], json!({ "keep": true }));
    assert_eq!(written["prompts"][0]["futurePrompt"], json!(7));

    let round_tripped = parse_ptb_pack(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(round_tripped.extra["futurePack"], json!({ "keep": true }));
    assert_eq!(round_tripped.prompts[0].extra["futurePrompt"], json!(7));
}

#[test]
fn spoken_defaults_to_the_visible_text() {
    let mut value = prompt(PtbTestKind::Rating, "spoken", 0);
    assert_eq!(spoken_text(&value), "spoken prompt?");
    value.spoken = Some("  ".into());
    assert_eq!(spoken_text(&value), "spoken prompt?");
    value.spoken = Some("  Say this instead  ".into());
    assert_eq!(spoken_text(&value), "Say this instead");
}

#[test]
fn enforces_per_kind_text_caps_and_decoy_caps() {
    for kind in PtbTestKind::ALL {
        let mut pack = pack_with(vec![prompt(kind, "p1", 0)]);
        pack.prompts[0].text = "x".repeat(kind.prompt_limit());
        assert!(validate_ptb_pack(&pack).is_ok(), "{kind:?} at the limit");

        pack.prompts[0].text = "x".repeat(kind.prompt_limit() + 1);
        let error = validate_ptb_pack(&pack).unwrap_err();
        assert!(error.contains(kind.pool_label()), "{error}");
        assert!(error.contains("p1"), "{error}");

        let mut pack = pack_with(vec![prompt(kind, "p1", 0)]);
        pack.prompts[0].decoys[0] = "y".repeat(MAX_DECOY_CHARS);
        assert!(validate_ptb_pack(&pack).is_ok());
        pack.prompts[0].decoys[0] = "y".repeat(MAX_DECOY_CHARS + 1);
        assert!(validate_ptb_pack(&pack).is_err());
    }
}

#[test]
fn rejects_invalid_prompt_packs() {
    let mut pack = sample_pack();
    pack.prompts[0].id = "../../evil".into();
    assert!(validate_ptb_pack(&pack).unwrap_err().contains("package ID"));

    let mut pack = sample_pack();
    pack.prompts.push(prompt(PtbTestKind::Writing, "w1", 0));
    assert!(validate_ptb_pack(&pack).unwrap_err().contains("duplicate"));

    let mut pack = sample_pack();
    pack.prompts[0].decoys.pop();
    assert!(validate_ptb_pack(&pack).unwrap_err().contains("three"));

    let mut pack = sample_pack();
    pack.prompts[0].decoys[1] = "  ".into();
    assert!(validate_ptb_pack(&pack).unwrap_err().contains("text"));

    let mut pack = sample_pack();
    pack.prompts[0].decoys[1] = pack.prompts[0].decoys[0].clone();
    assert!(validate_ptb_pack(&pack).unwrap_err().contains("duplicate"));

    let mut pack = sample_pack();
    pack.prompts[0].difficulty = 3;
    assert!(validate_ptb_pack(&pack).unwrap_err().contains("difficulty"));

    let mut pack = sample_pack();
    pack.prompts[0].text = "bad\u{0}text".into();
    assert!(validate_ptb_pack(&pack).unwrap_err().contains("control"));

    let mut pack = sample_pack();
    pack.prompts[0].decoys[1] = "bad\u{1}text".into();
    assert!(validate_ptb_pack(&pack).unwrap_err().contains("control"));

    let prompts = (0..=MAX_PROMPTS)
        .map(|index| prompt(PtbTestKind::Writing, &format!("q{index}"), 0))
        .collect();
    let error = validate_ptb_pack(&pack_with(prompts)).unwrap_err();
    assert!(error.contains("300"));
}

#[test]
fn rejects_pack_input_over_ten_mib() {
    let oversized = "x".repeat(MAX_PACK_BYTES + 1);
    let error = parse_ptb_pack(&oversized).unwrap_err();
    assert!(error.contains("MiB"));
}

#[test]
fn install_writes_all_four_pools_and_derives_index_counts() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let pack = sample_pack();
    let audio = audio_for(&pack);

    let status = apply(&root, &pack, &app).unwrap();
    assert!(status.installed);
    assert!(!status.needs_attention);
    assert_eq!(status.custom_count, 4);
    assert_eq!(
        status.per_type_counts,
        PtbTypeCounts {
            writing: 2,
            drawing: 2,
            rating: 2,
            morality: 2,
        }
    );
    assert_eq!(status.pack_name.as_deref(), Some("Test Pack"));

    for (index, source) in pack.prompts.iter().enumerate() {
        let kind = source.kind;
        let value = read_json(&index_path(&root, kind));
        assert_eq!(value["episodeid"], json!(kind.episode_id()));
        assert_eq!(value["futureTopLevel"], json!({ "keep": true }));
        let content = value["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["futureRecord"], json!({ "keep": true }));

        let game_id = 401 + index as u64;
        let record = &content[1];
        // Vanilla stores IDs as JSON numbers; new records must match.
        assert_eq!(record["id"], json!(game_id));
        assert!(record["id"].is_number());
        assert_eq!(record["difficulty"], json!(source.difficulty));
        assert_eq!(record["x"], json!(false));
        let mut total = [0, 0, 0];
        total[source.difficulty as usize] = 3;
        assert_eq!(record["alienPrompts"]["total"], json!(total));
        assert_eq!(record["alienPrompts"]["ff"], json!([0, 0, 0]));

        let dir = content_dir(&root)
            .join(kind.content_type())
            .join(game_id.to_string());
        let sidecar = read_json(&dir.join("data.jet"));
        let fields = sidecar["fields"].as_array().unwrap();
        assert_eq!(fields.len(), 12);
        assert_eq!(
            fields[0],
            json!({ "t": "N", "v": source.difficulty.to_string(), "n": "Difficulty" })
        );
        assert_eq!(
            fields[1],
            json!({ "t": "S", "v": source.text, "n": "HumanPromptText" })
        );
        assert_eq!(
            fields[2],
            json!({
                "t": "A",
                "v": "promptAudio",
                "n": "HumanPromptAudio",
                "s": source.text,
            })
        );
        for slot in 0..3 {
            assert_eq!(
                fields[3 + slot],
                json!({
                    "t": "S",
                    "v": source.decoys[slot],
                    "n": format!("AlienPromptText{slot}"),
                })
            );
            assert_eq!(
                fields[6 + slot],
                json!({
                    "t": "N",
                    "v": source.difficulty.to_string(),
                    "n": format!("AlienPromptDifficulty{slot}"),
                })
            );
            assert_eq!(
                fields[9 + slot],
                json!({
                    "t": "S",
                    "v": "false",
                    "n": format!("AlienPromptAdultt{slot}"),
                })
            );
        }
        assert_eq!(
            fs::read(dir.join("promptAudio.ogg")).unwrap(),
            audio[&source.id]
        );
    }

    let high_water = read_json(&app.join("ptb/high-water.json"));
    assert_eq!(high_water["lastId"], json!(404));
}

#[test]
fn install_leaves_untouched_pools_byte_identical() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let before: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    apply(
        &root,
        &pack_with(vec![prompt(PtbTestKind::Writing, "w1", 1)]),
        &app,
    )
    .unwrap();

    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        if *kind == PtbTestKind::Writing {
            assert_ne!(read_index_bytes(&root, *kind), before[index]);
        } else {
            assert_eq!(read_index_bytes(&root, *kind), before[index], "{kind:?}");
        }
    }
}

fn replace_pack() -> PtbPack {
    let mut prompts = Vec::new();
    for kind in PtbTestKind::ALL {
        for difficulty in 0..3u8 {
            prompts.push(prompt(
                kind,
                &format!("{}-{}", kind.slug(), difficulty),
                difficulty,
            ));
        }
    }
    pack_with(prompts)
}

fn apply_replace(root: &Path, pack: &PtbPack, app: &Path) -> Result<PtbInstallStatus, String> {
    apply_ptb_pack_replace(&root.to_string_lossy(), pack, &audio_for(pack), app)
}

#[test]
fn replace_install_keeps_only_generated_records_and_restores() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let pack = replace_pack();
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();
    let vanilla_dir = content_dir(&root)
        .join(PtbTestKind::Writing.content_type())
        .join(vanilla_id(PtbTestKind::Writing).to_string());

    let status = apply_replace(&root, &pack, &app).unwrap();
    assert!(status.installed);
    assert!(!status.needs_attention);
    assert_eq!(status.custom_count, 12);
    assert_eq!(
        status.per_type_counts,
        PtbTypeCounts {
            writing: 3,
            drawing: 3,
            rating: 3,
            morality: 3,
        }
    );

    let state = store::read_state(&app, &key).unwrap().unwrap();
    assert!(state.replace_mode);
    assert_eq!(state.files.len(), 4);
    let generated_dirs: Vec<PathBuf> = state
        .artifacts
        .iter()
        .map(|artifact| PathBuf::from(&artifact.dir))
        .collect();

    for kind in PtbTestKind::ALL {
        let value = read_json(&index_path(&root, kind));
        assert_eq!(value["episodeid"], json!(kind.episode_id()));
        assert_eq!(value["futureTopLevel"], json!({ "keep": true }));
        let content = value["content"].as_array().unwrap();
        assert_eq!(content.len(), 3, "{kind:?}");
        let mut difficulties = Vec::new();
        for record in content {
            let id = record["id"].as_u64().unwrap();
            assert_ne!(id, vanilla_id(kind));
            let difficulty = record["difficulty"].as_u64().unwrap();
            difficulties.push(difficulty);
            assert_eq!(record["x"], json!(false));
            let mut total = [0, 0, 0];
            total[difficulty as usize] = 3;
            assert_eq!(record["alienPrompts"]["total"], json!(total));
            assert_eq!(record["alienPrompts"]["ff"], json!([0, 0, 0]));

            let sidecar = read_json(
                &content_dir(&root)
                    .join(kind.content_type())
                    .join(id.to_string())
                    .join("data.jet"),
            );
            assert_eq!(
                sidecar["fields"][0],
                json!({ "t": "N", "v": difficulty.to_string(), "n": "Difficulty" })
            );
        }
        difficulties.sort_unstable();
        assert_eq!(difficulties, vec![0, 1, 2], "{kind:?}");
    }

    // Replace mode removes vanilla records from the indexes but never their
    // asset folders; the game ignores orphan folders.
    assert_eq!(
        fs::read(vanilla_dir.join("data.jet")).unwrap(),
        b"vanilla sidecar"
    );
    assert_eq!(
        fs::read(vanilla_dir.join("promptAudio.ogg")).unwrap(),
        b"vanilla audio"
    );

    let restored = restore(&root, &app).unwrap();
    assert!(!restored.installed);
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), originals[index], "{kind:?}");
    }
    for dir in generated_dirs {
        assert!(!dir.exists(), "generated folder should be removed");
    }
    assert!(vanilla_dir.join("data.jet").is_file());
}

#[test]
fn replace_refuses_a_covered_pool_without_every_difficulty() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    let pack = pack_with(vec![
        prompt(PtbTestKind::Writing, "w-easy", 0),
        prompt(PtbTestKind::Writing, "w-medium", 1),
    ]);
    let error = apply_replace(&root, &pack, &app).unwrap_err();
    assert!(error.contains("Writing"), "{error}");
    assert!(error.contains("Hard"), "{error}");
    assert!(error.contains("difficulty 2"), "{error}");

    let pack = pack_with(vec![
        prompt(PtbTestKind::Morality, "m-easy", 0),
        prompt(PtbTestKind::Morality, "m-hard", 2),
    ]);
    let error = apply_replace(&root, &pack, &app).unwrap_err();
    assert!(error.contains("Morality"), "{error}");
    assert!(error.contains("Medium"), "{error}");

    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), originals[index], "{kind:?}");
    }
    assert!(!store::journal_exists(&app, &key));
    assert!(store::read_state(&app, &key).unwrap().is_none());
}

#[test]
fn replace_one_pool_leaves_the_other_pools_untouched() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let before: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    let pack = pack_with(vec![
        prompt(PtbTestKind::Writing, "w-easy", 0),
        prompt(PtbTestKind::Writing, "w-medium", 1),
        prompt(PtbTestKind::Writing, "w-hard", 2),
    ]);
    apply_replace(&root, &pack, &app).unwrap();

    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        if *kind == PtbTestKind::Writing {
            assert_ne!(read_index_bytes(&root, *kind), before[index]);
        } else {
            assert_eq!(read_index_bytes(&root, *kind), before[index], "{kind:?}");
        }
    }
    let state = store::read_state(&app, &key).unwrap().unwrap();
    assert_eq!(state.files.len(), 1);
    assert_eq!(state.files[0].kind, "writing");

    restore(&root, &app).unwrap();
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), before[index], "{kind:?}");
    }
}

#[test]
fn replace_install_crash_rolls_back_generated_folders_and_indexes() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let pack = replace_pack();
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    let error = apply_ptb_pack_replace_with_faults(
        &root.to_string_lossy(),
        &pack,
        &audio_for(&pack),
        &app,
        Faults {
            fail_after_index_writes: Some(1),
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert!(store::journal_exists(&app, &key));
    assert_ne!(read_index_bytes(&root, PtbTestKind::Writing), originals[0]);

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), originals[index], "{kind:?}");
    }
    assert!(
        !content_dir(&root)
            .join("PushTheButtonWritingTests/401")
            .exists()
    );
    assert!(!store::journal_exists(&app, &key));
    assert!(store::read_state(&app, &key).unwrap().is_none());
}

#[test]
fn install_then_restore_is_byte_identical_and_keeps_vanilla_assets() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let content = content_dir(&root);
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();
    let manifest = fs::read(content.join(MANIFEST_FILE)).unwrap();
    let vanilla_dir = content
        .join(PtbTestKind::Writing.content_type())
        .join(vanilla_id(PtbTestKind::Writing).to_string());

    let installed = apply(&root, &sample_pack(), &app).unwrap();
    assert!(installed.installed);
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert!(
            content
                .join(kind.content_type())
                .join((401 + index as u64).to_string())
                .join("data.jet")
                .is_file()
        );
    }

    let restored = restore(&root, &app).unwrap();
    assert!(!restored.installed);
    assert_eq!(restored.custom_count, 0);
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), originals[index], "{kind:?}");
        for offset in 0..4 {
            assert!(
                !content
                    .join(kind.content_type())
                    .join((401 + offset).to_string())
                    .exists(),
                "generated folder should be removed"
            );
        }
    }
    assert_eq!(fs::read(content.join(MANIFEST_FILE)).unwrap(), manifest);
    assert_eq!(
        fs::read(vanilla_dir.join("data.jet")).unwrap(),
        b"vanilla sidecar"
    );
    assert_eq!(
        fs::read(vanilla_dir.join("promptAudio.ogg")).unwrap(),
        b"vanilla audio"
    );

    for sub in ["ptb/state", "ptb/journal"] {
        let leftovers = fs::read_dir(app.join(sub))
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false);
        assert!(!leftovers, "{sub} should be empty");
    }
}

#[test]
fn reapplying_the_same_pack_id_replaces_the_previous_install() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let content = content_dir(&root);
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    let first = apply(&root, &sample_pack(), &app).unwrap();
    assert!(first.installed);
    let first_ids: Vec<u64> = (0..4).map(|offset| 401 + offset).collect();
    for (kind, id) in PtbTestKind::ALL.iter().zip(&first_ids) {
        assert!(
            content
                .join(kind.content_type())
                .join(id.to_string())
                .is_dir()
        );
    }

    // Same packId with edited prompts: the previous install is undone first,
    // so append mode does not grow the pool by both installs.
    let edited = pack_with(vec![
        prompt(PtbTestKind::Writing, "w2", 0),
        prompt(PtbTestKind::Writing, "w3", 2),
    ]);
    let second = apply(&root, &edited, &app).unwrap();
    assert!(second.installed);
    assert_eq!(second.custom_count, 2);

    let writing = read_json(&index_path(&root, PtbTestKind::Writing));
    assert_eq!(writing["content"].as_array().unwrap().len(), 3);
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        if *kind == PtbTestKind::Writing {
            continue;
        }
        assert_eq!(read_index_bytes(&root, *kind), originals[index], "{kind:?}");
    }
    for (kind, id) in PtbTestKind::ALL.iter().zip(&first_ids) {
        assert!(
            !content
                .join(kind.content_type())
                .join(id.to_string())
                .exists(),
            "the previous install's folder should be removed"
        );
    }
}

#[test]
fn refuses_a_different_pack_id_while_one_is_active() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");

    apply(&root, &sample_pack(), &app).unwrap();
    let before: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    let mut other = sample_pack();
    other.pack_id = "other-pack".into();
    let error = apply(&root, &other, &app).unwrap_err();
    assert!(error.contains("different prompt pack"));
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), before[index]);
    }
    assert!(inspect(&root, &app).unwrap().installed);
}

#[test]
fn switching_append_to_replace_with_the_same_pack_id_reinstalls() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");

    let pack = pack_with(vec![
        prompt(PtbTestKind::Writing, "w1", 0),
        prompt(PtbTestKind::Writing, "w2", 1),
        prompt(PtbTestKind::Writing, "w3", 2),
    ]);
    let appended = apply(&root, &pack, &app).unwrap();
    assert!(appended.installed);
    assert_eq!(
        read_json(&index_path(&root, PtbTestKind::Writing))["content"]
            .as_array()
            .unwrap()
            .len(),
        4
    );

    let replaced = apply_replace(&root, &pack, &app).unwrap();
    assert!(replaced.installed);
    assert_eq!(
        read_json(&index_path(&root, PtbTestKind::Writing))["content"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn accepts_numeric_string_ids_and_writes_numbers() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let mut value = read_json(&index_path(&root, PtbTestKind::Writing));
    value["content"][0]["id"] = json!("500");
    write_index(&root, PtbTestKind::Writing, &value);

    apply(
        &root,
        &pack_with(vec![prompt(PtbTestKind::Writing, "w1", 0)]),
        &app,
    )
    .unwrap();

    let installed = read_json(&index_path(&root, PtbTestKind::Writing));
    assert_eq!(installed["content"][0]["id"], json!("500"));
    assert_eq!(installed["content"][1]["id"], json!(501));
    assert!(installed["content"][1]["id"].is_number());
}

#[test]
fn partial_install_crash_rolls_back_written_indexes() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let pack = sample_pack();
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    let error = apply_ptb_pack_with_faults(
        &root.to_string_lossy(),
        &pack,
        &audio_for(&pack),
        &app,
        Faults {
            fail_after_index_writes: Some(1),
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert!(store::journal_exists(&app, &key));
    assert_ne!(read_index_bytes(&root, PtbTestKind::Writing), originals[0]);

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), originals[index], "{kind:?}");
    }
    assert!(
        !content_dir(&root)
            .join("PushTheButtonWritingTests/401")
            .exists()
    );
    assert!(!store::journal_exists(&app, &key));
    assert!(store::read_state(&app, &key).unwrap().is_none());
}

#[test]
fn crash_after_last_index_finalizes() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let pack = sample_pack();

    let error = apply_ptb_pack_with_faults(
        &root.to_string_lossy(),
        &pack,
        &audio_for(&pack),
        &app,
        Faults {
            fail_after_index_writes: Some(4),
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert!(store::journal_exists(&app, &key));

    let status = inspect(&root, &app).unwrap();
    assert!(status.installed);
    assert_eq!(status.custom_count, 4);
    assert_eq!(status.pack_name.as_deref(), Some("Test Pack"));
    assert!(!store::journal_exists(&app, &key));
    assert!(store::read_state(&app, &key).unwrap().is_some());
}

#[test]
fn partial_restore_crash_completes_on_recovery() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    apply(&root, &sample_pack(), &app).unwrap();
    let error = restore_ptb_pack_with_faults(
        &root.to_string_lossy(),
        &app,
        Faults {
            fail_after_restore_index: Some(1),
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("Simulated"));
    assert!(store::journal_exists(&app, &key));

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), originals[index], "{kind:?}");
    }
    assert!(!store::journal_exists(&app, &key));
    assert!(store::read_state(&app, &key).unwrap().is_none());
}

#[test]
fn index_conflict_keeps_the_journal_and_the_external_change() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let external = r#"{"episodeid":1404,"content":[]}"#;

    let error = apply_ptb_pack_with_faults(
        &root.to_string_lossy(),
        &sample_pack(),
        &audio_for(&sample_pack()),
        &app,
        Faults {
            replace_index_before_commit: Some((1, external)),
            ..Faults::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("changed while the pack was being prepared"));
    assert!(store::journal_exists(&app, &key));

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    assert!(status.needs_attention);
    assert!(store::journal_exists(&app, &key));
    assert_eq!(
        fs::read(index_path(&root, PtbTestKind::Drawing)).unwrap(),
        external.as_bytes()
    );
}

#[test]
fn allocates_ids_globally_and_never_reuses_them_after_restore() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");

    let mut writing = read_json(&index_path(&root, PtbTestKind::Writing));
    writing["content"][0]["id"] = json!(500);
    write_index(&root, PtbTestKind::Writing, &writing);
    fs::create_dir_all(content_dir(&root).join("PushTheButtonDrawingTests/900")).unwrap();
    let mut rating = read_json(&index_path(&root, PtbTestKind::Rating));
    rating["content"][0]["id"] = json!(1300);
    write_index(&root, PtbTestKind::Rating, &rating);
    fs::create_dir_all(content_dir(&root).join("PushTheButtonMoralityTests/1700")).unwrap();

    let pack = pack_with(vec![
        prompt(PtbTestKind::Writing, "w1", 0),
        prompt(PtbTestKind::Morality, "m1", 2),
    ]);

    apply(&root, &pack, &app).unwrap();
    let writing = read_json(&index_path(&root, PtbTestKind::Writing));
    let morality = read_json(&index_path(&root, PtbTestKind::Morality));
    assert_eq!(writing["content"][1]["id"], json!(1701));
    assert_eq!(morality["content"][1]["id"], json!(1702));
    assert_eq!(
        read_json(&app.join("ptb/high-water.json"))["lastId"],
        json!(1702)
    );

    restore(&root, &app).unwrap();
    assert_eq!(
        read_json(&app.join("ptb/high-water.json"))["lastId"],
        json!(1702)
    );

    apply(&root, &pack, &app).unwrap();
    let writing = read_json(&index_path(&root, PtbTestKind::Writing));
    let morality = read_json(&index_path(&root, PtbTestKind::Morality));
    assert_eq!(writing["content"][1]["id"], json!(1703));
    assert_eq!(morality["content"][1]["id"], json!(1704));
}

#[test]
fn refuses_restore_after_external_index_change() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    apply(&root, &sample_pack(), &app).unwrap();
    fs::write(
        index_path(&root, PtbTestKind::Writing),
        serde_json::to_vec_pretty(&json!({ "episodeid": 1402, "content": [] })).unwrap(),
    )
    .unwrap();

    let error = restore(&root, &app).unwrap_err();
    assert!(error.contains("changed outside the launcher"));
    assert!(store::read_state(&app, &key).unwrap().is_some());
    // The other pools remain installed until the user resolves this one.
    assert_ne!(read_index_bytes(&root, PtbTestKind::Drawing), originals[1]);

    let status = inspect(&root, &app).unwrap();
    assert!(!status.installed);
    assert!(status.needs_attention);
    assert_eq!(status.custom_count, 4);
}

#[test]
fn refuses_to_remove_artifacts_outside_the_pool_folders() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    apply(&root, &sample_pack(), &app).unwrap();

    let sentinel = temp.path().join("sentinel");
    fs::create_dir_all(&sentinel).unwrap();
    fs::write(sentinel.join("data.jet"), b"keep").unwrap();

    let state_file = app.join("ptb/state").join(format!("{key}.json"));
    let mut state = read_json(&state_file);
    state["artifacts"][0]["dir"] = json!(sentinel.to_string_lossy());
    fs::write(&state_file, serde_json::to_vec_pretty(&state).unwrap()).unwrap();

    let error = restore(&root, &app).unwrap_err();
    assert!(error.contains("unexpected prompt folder"), "{error}");
    assert!(sentinel.join("data.jet").is_file());
    assert!(store::read_state(&app, &key).unwrap().is_some());
}

#[cfg(unix)]
#[test]
fn restore_quarantines_a_symlinked_prompt_folder_without_following_it() {
    use std::os::unix::fs::symlink;

    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);

    apply(&root, &sample_pack(), &app).unwrap();

    let outside = temp.path().join("outside-dir");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), b"keep").unwrap();
    let generated = content_dir(&root)
        .join(PtbTestKind::Writing.content_type())
        .join("401");
    fs::remove_dir_all(&generated).unwrap();
    symlink(&outside, &generated).unwrap();

    let status = restore(&root, &app).unwrap();
    assert!(!status.installed);
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"keep");

    let quarantine = app.join("ptb/backups").join(&key).join("quarantine");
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
    assert!(fs::symlink_metadata(&generated).is_err());
}

#[test]
fn detects_install_from_steam_library() {
    let temp = tempdir().unwrap();
    let steam = temp.path().join("Steam");
    let library = temp.path().join("SteamLibrary");
    let root = fake_install(&library.join("steamapps/common"));

    let steamapps = library.join("steamapps");
    fs::create_dir_all(&steamapps).unwrap();
    fs::write(
        steamapps.join("appmanifest_1005300.acf"),
        r#""AppState"
        {
            "appid" "1005300"
            "name" "The Jackbox Party Pack 6"
            "StateFlags" "4"
            "installdir" "The Jackbox Party Pack 6"
            "buildid" "15293851"
        }"#,
    )
    .unwrap();

    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(
        steam.join("steamapps/libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" }} }}"#,
            library.display()
        ),
    )
    .unwrap();

    let app = temp.path().join("launcher-data");
    let status = detect_ptb_in_roots(&[steam], &app).unwrap().unwrap();
    assert_eq!(status.per_type_counts.writing, 1);
    assert_eq!(status.game_build_id.as_deref(), Some("15293851"));
    assert_eq!(
        status.game_root,
        store::canonical_path(&root).to_string_lossy()
    );
}

#[test]
fn detects_nothing_without_a_marker() {
    let temp = tempdir().unwrap();
    let steam = temp.path().join("Steam");
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(
        steam.join("steamapps/libraryfolders.vdf"),
        r#""libraryfolders" { "0" { "path" "/nonexistent/steam" } }"#,
    )
    .unwrap();
    let status = detect_ptb_in_roots(&[steam], &temp.path().join("launcher-data")).unwrap();
    assert!(status.is_none());
}

/// TMP2 and Push the Button share a game root but must never share launcher
/// state, backups, journals or locks.
#[test]
fn tmp2_and_ptb_state_never_mix() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let tmp2_file = root.join("games/TriviaDeath2/content/TDQuestion.jet");
    fs::create_dir_all(tmp2_file.parent().unwrap()).unwrap();
    let tmp2_bank = r#"{"content":[{"id":"100","text":"Original?","questionAudio":"Original?","choices":[{"text":"A","correct":true},{"text":"B","correct":false},{"text":"C","correct":false},{"text":"D","correct":false}],"introAudio":null,"outro":null}]}"#;
    fs::write(&tmp2_file, tmp2_bank).unwrap();

    let app = temp.path().join("launcher-data");
    let path = root.to_string_lossy().to_string();

    let tmp2_pack = modding::parse_pack(
        &json!({
            "format": "tmp2-question-pack",
            "version": 1,
            "game": "trivia-murder-party-2",
            "packId": "tmp2-pack",
            "name": "TMP2 Pack",
            "author": "Tester",
            "questions": [{
                "id": "q1",
                "text": "Question?",
                "choices": [
                    {"text": "A", "correct": true},
                    {"text": "B", "correct": false},
                    {"text": "C", "correct": false},
                    {"text": "D", "correct": false}
                ]
            }]
        })
        .to_string(),
    )
    .unwrap();
    let tmp2_audio: modding::PromptAudioMap = [("q1".to_string(), ogg(7))].into_iter().collect();

    modding::apply_pack(&path, &tmp2_pack, &tmp2_audio, &app).unwrap();
    let tmp2_state_file = fs::read_dir(app.join("state"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let tmp2_state_before = fs::read(&tmp2_state_file).unwrap();
    let tmp2_bank_before = fs::read(&tmp2_file).unwrap();

    let pack = sample_pack();
    let audio = audio_for(&pack);
    apply_ptb_pack(&path, &pack, &audio, &app).unwrap();
    assert!(
        fs::read_dir(app.join("ptb/state"))
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false)
    );

    restore_ptb_pack(&path, &app).unwrap();
    assert_eq!(fs::read(&tmp2_state_file).unwrap(), tmp2_state_before);
    assert_eq!(fs::read(&tmp2_file).unwrap(), tmp2_bank_before);

    apply_ptb_pack(&path, &pack, &audio, &app).unwrap();
    let ptb_state_file = fs::read_dir(app.join("ptb/state"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let ptb_state_before = fs::read(&ptb_state_file).unwrap();
    let ptb_index_before = read_index_bytes(&root, PtbTestKind::Writing);

    modding::restore_game(&path, &app).unwrap();
    assert_eq!(fs::read(&ptb_state_file).unwrap(), ptb_state_before);
    assert_eq!(
        read_index_bytes(&root, PtbTestKind::Writing),
        ptb_index_before
    );

    restore_ptb_pack(&path, &app).unwrap();
}

#[test]
#[ignore = "requires the pinned offline Kitten voice model resources"]
fn generated_speech_installs_and_restores_on_a_temporary_game_copy() {
    let temp = tempdir().unwrap();
    let root = fake_install(temp.path());
    let app = temp.path().join("launcher-data");
    let key = store::install_key(&root);
    let originals: Vec<Vec<u8>> = PtbTestKind::ALL
        .iter()
        .map(|kind| read_index_bytes(&root, *kind))
        .collect();

    let pack = pack_with(
        PtbTestKind::ALL
            .iter()
            .enumerate()
            .map(|(index, kind)| prompt(*kind, &format!("tts-{index}"), (index % 3) as u8))
            .collect(),
    );

    let model_dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/kitten-nano-en-v0_1-fp16");
    let engine = crate::tts::TtsEngine::load(&model_dir).unwrap();
    let mut audio = HashMap::new();
    for source in &pack.prompts {
        audio.insert(
            source.id.clone(),
            engine
                .synthesize_question(&spoken_text(source), crate::tts::DEFAULT_VOICE_ID)
                .unwrap(),
        );
    }

    let installed = apply_ptb_pack(&root.to_string_lossy(), &pack, &audio, &app).unwrap();
    assert!(installed.installed);
    assert_eq!(installed.custom_count, 4);

    let state = store::read_state(&app, &key).unwrap().unwrap();
    for artifact in &state.artifacts {
        let bytes = fs::read(Path::new(&artifact.dir).join(PROMPT_AUDIO_FILE)).unwrap();
        crate::tts::validate_mono_vorbis(&bytes, 10.0).unwrap();
    }

    let restored = restore_ptb_pack(&root.to_string_lossy(), &app).unwrap();
    assert!(!restored.installed);
    for (index, kind) in PtbTestKind::ALL.iter().enumerate() {
        assert_eq!(read_index_bytes(&root, *kind), originals[index], "{kind:?}");
    }
}
