//! Steam discovery that works without extra dependencies.
//!
//! Linux is the current target; the same code path handles Windows library
//! folders and manifest files once the app is packaged there. Steam's VDF files
//! are parsed strictly enough to read keys and nested sections, but unknown
//! entries are harmless.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use super::GAME_DIR_NAME;

pub(crate) const APP_ID: &str = "1005300";
const MANIFEST_NAME: &str = "appmanifest_1005300.acf";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VdfValue {
    Str(String),
    Map(Vec<(String, VdfValue)>),
}

impl VdfValue {
    pub(crate) fn get(&self, key: &str) -> Option<&VdfValue> {
        match self {
            VdfValue::Map(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            VdfValue::Str(_) => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            VdfValue::Str(value) => Some(value),
            VdfValue::Map(_) => None,
        }
    }

    pub(crate) fn entries(&self) -> &[(String, VdfValue)] {
        match self {
            VdfValue::Map(entries) => entries,
            VdfValue::Str(_) => &[],
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SteamManifest {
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
                _ => return Err("A Steam config file contains an unexpected '/'.".into()),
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

pub(crate) fn parse_vdf(text: &str) -> Result<VdfValue, String> {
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

pub(crate) fn parse_manifest(text: &str) -> Result<SteamManifest, String> {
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

pub(crate) fn read_manifest(path: &Path) -> Result<SteamManifest, String> {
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

pub(crate) fn dedupe_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for path in paths {
        if seen.insert(path_key(&path)) {
            result.push(path);
        }
    }
    result
}

fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !paths
        .iter()
        .any(|existing| path_key(existing) == path_key(&path))
    {
        paths.push(path);
    }
}

/// Places where the Steam client may live on Linux, plus the environment
/// locations Windows uses. Manual game folders do not depend on this list.
pub(crate) fn steam_roots() -> Vec<PathBuf> {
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

/// Every library root Steam knows about, including the roots themselves.
pub(crate) fn library_roots(steam_roots: &[PathBuf]) -> Vec<PathBuf> {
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
                    // Old Steam format: "1" "D:\\SteamLibrary"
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
    // A folder named by the app manifest (or the fixed fallback) is a candidate
    // even when its question bank is missing or unreadable. Detection should
    // report that instead of pretending the game is not installed.
    path.is_dir()
}

/// Candidate install folders for app 1005300, derived from `libraryfolders.vdf`
/// and each library's `appmanifest_1005300.acf`. A manifest with a missing or
/// unsafe `installdir` is skipped; the fixed folder name is only a fallback.
pub(crate) fn install_candidates(steam_roots: &[PathBuf]) -> Vec<PathBuf> {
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

/// Find the app manifest governing a game folder. Handles both a standard
/// `steamapps/common/<game>` root and a manually chosen inner folder.
pub(crate) fn discover_manifest(root: &Path) -> Option<SteamManifest> {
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
