//! Launch one Jackbox game directly instead of stopping at the pack menu or
//! going through the Megapicker.
//!
//! The pack ships one `The Jackbox Party Pack 6.exe`; per-game entry points are
//! `games/<Name>/<Name>.swf`, selected with the exe's own options
//! `-launchTo <swf> -jbg.config isBundle=false`.
//!
//! A direct launch needs two things Steam normally provides:
//!
//! * the Steam client running, because `steam_api` talks to it;
//! * an app id hint, otherwise `SteamAPI_RestartAppIfNecessary` bounces the
//!   process back into Steam, which runs `launch_mp.bat` and the Megapicker.
//!
//! The hint is `steam_appid.txt` in the game root plus the `SteamAppId` /
//! `SteamGameId` environment variables.
//!
//! On Linux the game is a Windows executable, so it runs through Proton with
//! the environment Steam itself uses (`STEAM_COMPAT_DATA_PATH`,
//! `STEAM_COMPAT_CLIENT_INSTALL_PATH`, plus the app id and install/library
//! paths Proton maps its drives from). The preferred invocation goes through
//! SteamLinuxRuntime's `_v2-entry-point`; when that runtime is unavailable,
//! `proton run` is used instead (tested to reach the game menu). The game is
//! started in its own session so it survives the launcher exiting.
//!
//! When a direct launch cannot even be attempted (no Proton, no exe), the
//! equivalent `steam://run/...` URI is opened. That path goes through Steam's
//! selected launch option, which on current installs is `launch_mp.bat` and
//! therefore the Megapicker, so it is only a last resort.

use serde::Serialize;
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::modding::steam;

/// Steam app id of The Jackbox Party Pack 6.
const STEAM_APP_ID: &str = steam::APP_ID;
/// The pack's only executable.
const GAME_EXE: &str = "The Jackbox Party Pack 6.exe";
/// Steam reads this next to the exe to know which app is starting.
const APPID_HINT_FILE: &str = "steam_appid.txt";
/// Steam Linux Runtime entry point, relative to the Steam root.
const SLR_ENTRY_POINT: &str = "steamapps/common/SteamLinuxRuntime_4/_v2-entry-point";
/// Proton prefix for app 1005300, relative to the game's library.
const COMPAT_DATA: &str = "steamapps/compatdata/1005300";

/// Launch log inside the app data logs folder.
const LAUNCH_LOG_FILE: &str = "launch.log";
/// Startup checks after spawn, measured from spawn time. A child that is gone
/// at one of them died during startup; one that survives the last is treated
/// as running and left alone.
const EXIT_CHECK_SCHEDULE: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_secs(1),
    Duration::from_secs(3),
];
/// Lines of the launch log quoted in a failure message.
const LOG_TAIL_LINES: usize = 40;
/// Longest log line quoted in a failure message.
const LOG_LINE_CHARS: usize = 200;
/// Start of the error returned when the process exited instead of running.
const IMMEDIATE_EXIT_PREFIX: &str = "The game process exited immediately";

/// Environment the AppImage wrapper exports that breaks the launch chain.
///
/// Both SteamLinuxRuntime and Proton are Python programs, and the wrapper
/// points `PYTHONHOME`/`PYTHONPATH` at an AppDir that carries no Python
/// standard library, so every Python process dies at interpreter start
/// (`ModuleNotFoundError: No module named 'encodings'`). The runtime sets up
/// its own library paths, so the AppImage's `LD_*` must not leak in either.
#[cfg(target_os = "linux")]
const SCRUBBED_ENV: &[&str] = &[
    "PYTHONHOME",
    "PYTHONPATH",
    "PYTHONDONTWRITEBYTECODE",
    "APPIMAGE",
    "APPDIR",
    "ARGV0",
    "OWD",
    "LD_PRELOAD",
    "LD_AUDIT",
    "LD_LIBRARY_PATH",
];

/// Windows only inherits the AppImage-style variables in unusual setups, but
/// removing them is harmless and keeps the two launch paths aligned.
#[cfg(not(target_os = "linux"))]
const SCRUBBED_ENV: &[&str] = &["APPIMAGE", "APPDIR", "ARGV0", "OWD"];

/// Result of a launch attempt, forwarded to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LaunchOutcome {
    /// The game process was started directly.
    DirectLaunched { pid: u32 },
    /// The Steam URI was opened instead; Steam may route through the Megapicker.
    UriFallback,
}

impl LaunchOutcome {
    /// User-facing message returned by the Tauri commands.
    pub fn message(self) -> &'static str {
        match self {
            LaunchOutcome::DirectLaunched { .. } => "Game launched.",
            LaunchOutcome::UriFallback => "Opened through Steam (may use the Megapicker).",
        }
    }
}

/// Why a direct launch failed.
enum DirectLaunchError {
    /// Nothing ran (no Proton, no exe, no runtime). Opening the Steam URI may
    /// still start the game.
    Unavailable(String),
    /// A process was started and exited right away. The message carries the
    /// log tail and must reach the user instead of a silent fallback.
    Exited(String),
}

impl From<String> for DirectLaunchError {
    fn from(message: String) -> Self {
        DirectLaunchError::Unavailable(message)
    }
}

/// Start `game_id` from `game_root`, preferring a direct launch.
///
/// `game_id` is the folder name under `games/` (`TriviaDeath2`,
/// `PushTheButton`). Launch output is appended to `log_dir/launch.log`. This
/// returns once the game process is started; it never waits for the game.
pub fn launch_game(
    game_root: &Path,
    game_id: &str,
    log_dir: &Path,
) -> Result<LaunchOutcome, String> {
    let swf = game_swf(game_id);
    if !game_root.join(&swf).is_file() {
        return Err(format!(
            "Could not find {swf} in {}. Is The Jackbox Party Pack 6 installed?",
            game_root.display()
        ));
    }

    if let Err(error) = ensure_appid_hint(game_root) {
        // The environment hint below still applies, so a read-only game folder
        // should not block the launch.
        log::warn!("{error}");
    }

    let args = launch_arguments(game_id);
    match direct_launch(game_root, &args, log_dir, game_id) {
        Ok(pid) => Ok(LaunchOutcome::DirectLaunched { pid }),
        // The process died during startup: report it with the log instead of
        // claiming a launch or hiding the failure behind the Steam fallback.
        Err(DirectLaunchError::Exited(error)) => Err(error),
        Err(DirectLaunchError::Unavailable(error)) => {
            log::warn!("Direct launch failed, opening Steam instead: {error}");
            open_uri(&launch_uri(&args))
                .map(|()| LaunchOutcome::UriFallback)
                .map_err(|uri_error| format!("{error} {uri_error}"))
        }
    }
}

/// Relative path of one game's SWF inside the pack.
fn game_swf(game_id: &str) -> String {
    format!("games/{game_id}/{game_id}.swf")
}

/// Arguments passed to the pack executable.
fn launch_arguments(game_id: &str) -> Vec<String> {
    vec![
        "-launchTo".to_string(),
        game_swf(game_id),
        "-jbg.config".to_string(),
        "isBundle=false".to_string(),
    ]
}

/// Equivalent Steam URI, percent-encoded the way the desktop handler expects.
fn launch_uri(args: &[String]) -> String {
    format!(
        "steam://run/{STEAM_APP_ID}//{}",
        percent_encode(&args.join(" "))
    )
}

/// Percent-encode everything except RFC 3986 unreserved characters.
fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte));
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// Make sure Steam knows this process belongs to app 1005300.
///
/// `steam_appid.txt` is written into the game root when missing. This is a
/// deliberate, idempotent modification of the user's game folder: Jackbox
/// games tolerate the file and Steam's "verify integrity" only replaces known
/// files, so an unknown file survives. An existing file is never overwritten.
/// Returns whether the file was created.
fn ensure_appid_hint(game_root: &Path) -> Result<bool, String> {
    let path = game_root.join(APPID_HINT_FILE);
    if path.exists() {
        if let Ok(contents) = fs::read_to_string(&path) {
            if contents.trim() != STEAM_APP_ID {
                log::warn!(
                    "{} contains {:?}, not {STEAM_APP_ID}; leaving it untouched.",
                    path.display(),
                    contents.trim()
                );
            }
        }
        return Ok(false);
    }
    fs::write(&path, STEAM_APP_ID)
        .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    Ok(true)
}

#[cfg(windows)]
fn direct_launch(
    game_root: &Path,
    args: &[String],
    log_dir: &Path,
    game_id: &str,
) -> Result<u32, DirectLaunchError> {
    windows_direct_launch(game_root, args, log_dir, game_id)
}

#[cfg(target_os = "linux")]
fn direct_launch(
    game_root: &Path,
    args: &[String],
    log_dir: &Path,
    game_id: &str,
) -> Result<u32, DirectLaunchError> {
    linux_direct_launch(game_root, args, log_dir, game_id)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn direct_launch(
    _game_root: &Path,
    _args: &[String],
    _log_dir: &Path,
    _game_id: &str,
) -> Result<u32, DirectLaunchError> {
    Err("Direct launch is only implemented for Windows and Linux."
        .to_string()
        .into())
}

#[cfg(windows)]
fn windows_direct_launch(
    game_root: &Path,
    args: &[String],
    log_dir: &Path,
    game_id: &str,
) -> Result<u32, DirectLaunchError> {
    let exe = game_root.join(GAME_EXE);
    if !exe.is_file() {
        return Err(format!("Could not find {}.", exe.display()).into());
    }
    let mut command = windows_launch_command(game_root, &exe);
    spawn_detached(&mut command, game_root, args, log_dir, game_id)
}

#[cfg(windows)]
fn windows_launch_command(game_root: &Path, exe: &Path) -> Command {
    let library_root = game_library_root(game_root).or_else(|| locate_steam_root(game_root));
    let mut command = Command::new(exe);
    apply_steam_env(&mut command, game_root, library_root.as_deref());
    scrub_launch_env(&mut command);
    command
}

#[cfg(target_os = "linux")]
fn linux_direct_launch(
    game_root: &Path,
    args: &[String],
    log_dir: &Path,
    game_id: &str,
) -> Result<u32, DirectLaunchError> {
    let exe = game_root.join(GAME_EXE);
    if !exe.is_file() {
        return Err(format!("Could not find {}.", exe.display()).into());
    }
    let steam_root = locate_steam_root(game_root)
        .ok_or_else(|| "Could not find a Steam installation.".to_string())?;
    let proton = resolve_proton(&steam_root).ok_or_else(|| {
        format!(
            "Could not find a Proton installation under {}.",
            steam_root.display()
        )
    })?;

    // Steam keeps the prefix in the library that owns the game.
    let compat_data = compat_library_root(game_root, &steam_root).join(COMPAT_DATA);
    fs::create_dir_all(&compat_data)
        .map_err(|error| format!("Could not create {}: {error}", compat_data.display()))?;

    let mut command = linux_launch_command(game_root, &steam_root, &compat_data, &proton, &exe);
    spawn_detached(&mut command, game_root, args, log_dir, game_id)
}

/// Command that runs the game through Proton with Steam's environment.
#[cfg(target_os = "linux")]
fn linux_launch_command(
    game_root: &Path,
    steam_root: &Path,
    compat_data: &Path,
    proton: &Path,
    exe: &Path,
) -> Command {
    let entry_point = steam_root.join(SLR_ENTRY_POINT);
    let mut command = if entry_point.is_file() {
        let mut command = Command::new(&entry_point);
        command
            .arg("--verb=waitforexitandrun")
            .arg("--")
            .arg(proton)
            .arg("waitforexitandrun")
            .arg(exe);
        command
    } else {
        // SteamLinuxRuntime is missing; `proton run` is the next best thing
        // and was enough to reach the game menu in testing.
        let mut command = Command::new(proton);
        command.arg("run").arg(exe);
        command
    };
    apply_steam_env(
        &mut command,
        game_root,
        Some(&compat_library_root(game_root, steam_root)),
    );
    command
        .env("STEAM_COMPAT_DATA_PATH", compat_data)
        .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam_root);
    scrub_launch_env(&mut command);
    command
}

/// Remove variables inherited from the AppImage wrapper that break the
/// runtime and Proton interpreter startup (see [`SCRUBBED_ENV`]).
fn scrub_launch_env(command: &mut Command) {
    for name in SCRUBBED_ENV {
        command.env_remove(name);
    }
}

/// Library that owns the game folder, or the Steam root when it is not in one.
#[cfg(target_os = "linux")]
fn compat_library_root(game_root: &Path, steam_root: &Path) -> PathBuf {
    game_library_root(game_root).unwrap_or_else(|| steam_root.to_path_buf())
}

/// Environment Steam sets when it starts app 1005300 itself. The
/// `STEAM_COMPAT_*` values let Proton map its drives and identify the app.
fn apply_steam_env(command: &mut Command, game_root: &Path, library_root: Option<&Path>) {
    command
        .env("SteamAppId", STEAM_APP_ID)
        .env("SteamGameId", STEAM_APP_ID)
        .env("SteamClientLaunch", "1")
        .env("STEAM_COMPAT_APP_ID", STEAM_APP_ID)
        .env("STEAM_COMPAT_INSTALL_PATH", game_root);
    if let Some(library_root) = library_root {
        command.env("STEAM_COMPAT_LIBRARY_PATHS", library_root.join("steamapps"));
    }
}

/// Start `command` without waiting for it, with cwd at the game root and its
/// output appended to the launch log.
///
/// The process is watched through the startup window: an entry point that
/// exits right away (broken environment, missing runtime) is reported with
/// the log tail instead of being announced as a successful launch.
fn spawn_detached(
    command: &mut Command,
    game_root: &Path,
    args: &[String],
    log_dir: &Path,
    game_id: &str,
) -> Result<u32, DirectLaunchError> {
    let log_path = launch_log_path(log_dir)?;
    append_log_line(&log_path, &launch_header(game_id))?;

    command.args(args).current_dir(game_root);
    #[cfg(target_os = "linux")]
    unsafe {
        // Own session: the game keeps running when the launcher exits and is
        // not killed together with its process group.
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    match spawn_and_monitor(command, &log_path) {
        Ok(pid) => Ok(pid),
        Err(error) if error.starts_with(IMMEDIATE_EXIT_PREFIX) => {
            Err(DirectLaunchError::Exited(error))
        }
        Err(error) => Err(DirectLaunchError::Unavailable(error)),
    }
}

/// Spawn `command` with stdout/stderr appended to `log_path`, then check it at
/// [`EXIT_CHECK_SCHEDULE`] points.
///
/// Returns the pid once the process survived the startup window. If it exited,
/// returns an actionable error containing the tail of the log. A surviving
/// process is reaped by a background thread so it does not stay a zombie.
fn spawn_and_monitor(command: &mut Command, log_path: &Path) -> Result<u32, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|error| log_error(log_path, &error))?;
    let stdout = log
        .try_clone()
        .map_err(|error| log_error(log_path, &error))?;
    let stderr = log
        .try_clone()
        .map_err(|error| log_error(log_path, &error))?;

    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));

    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start {program}: {error}"))?;
    let pid = child.id();
    append_log_line(
        log_path,
        &format!("{} started {program} (pid {pid})", utc_timestamp()),
    )
    .ok();

    let mut elapsed = Duration::ZERO;
    for checkpoint in EXIT_CHECK_SCHEDULE {
        thread::sleep(checkpoint - elapsed);
        elapsed = checkpoint;
        match child.try_wait() {
            Ok(Some(status)) => {
                append_log_line(
                    log_path,
                    &format!(
                        "{} {program} (pid {pid}) exited immediately: {status}",
                        utc_timestamp()
                    ),
                )
                .ok();
                return Err(immediate_exit_error(log_path, &program, pid, status));
            }
            // Still running; check again at the next point.
            Ok(None) => {}
            Err(error) => {
                // The child is probably fine; do not kill or misreport it.
                append_log_line(
                    log_path,
                    &format!(
                        "{} could not check {program} (pid {pid}): {error}",
                        utc_timestamp()
                    ),
                )
                .ok();
                break;
            }
        }
    }

    // Survived the startup window: reap it silently when it eventually exits.
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

/// Actionable error for a process that exited during startup.
fn immediate_exit_error(log_path: &Path, program: &str, pid: u32, status: ExitStatus) -> String {
    format!(
        "{IMMEDIATE_EXIT_PREFIX} ({program}, pid {pid}, {status}). Check the launch log at {}. Details:\n{}",
        log_path.display(),
        log_tail(log_path)
    )
}

/// `<log_dir>/launch.log`, creating `log_dir`.
fn launch_log_path(log_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(log_dir)
        .map_err(|error| format!("Could not create {}: {error}", log_dir.display()))?;
    Ok(log_dir.join(LAUNCH_LOG_FILE))
}

/// Header written before each attempt, tying log lines to one Play click.
fn launch_header(game_id: &str) -> String {
    format!("=== {} launch {game_id} ===", utc_timestamp())
}

fn append_log_line(log_path: &Path, line: &str) -> Result<(), String> {
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|error| log_error(log_path, &error))?;
    writeln!(log, "{line}").map_err(|error| log_error(log_path, &error))
}

fn log_error(log_path: &Path, error: &std::io::Error) -> String {
    format!(
        "Could not write the launch log {}: {error}",
        log_path.display()
    )
}

/// Last [`LOG_TAIL_LINES`] lines of the launch log, each shortened to
/// [`LOG_LINE_CHARS`] characters.
fn log_tail(log_path: &Path) -> String {
    let Ok(bytes) = fs::read(log_path) else {
        return "The launch log could not be read.".to_string();
    };
    // Child output is arbitrary bytes; keep the readable parts.
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(LOG_TAIL_LINES);
    lines[start..]
        .iter()
        .map(|line| truncate_chars(line, LOG_LINE_CHARS))
        .collect::<Vec<_>>()
        .join("\n")
}

fn truncate_chars(line: &str, limit: usize) -> String {
    if line.chars().count() <= limit {
        return line.to_string();
    }
    let mut truncated: String = line.chars().take(limit).collect();
    truncated.push('…');
    truncated
}

/// Current time as an ISO 8601 UTC timestamp (`2026-12-07T12:34:56Z`).
fn utc_timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    utc_timestamp_at(seconds)
}

fn utc_timestamp_at(seconds: u64) -> String {
    let days = seconds / 86_400;
    let day_seconds = seconds % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    let (hour, minute, second) = (
        day_seconds / 3600,
        (day_seconds % 3600) / 60,
        day_seconds % 60,
    );
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Days since 1970-01-01 to a civil date (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day as u32)
}

/// Steam client installation (the root that owns `config/config.vdf`).
fn locate_steam_root(game_root: &Path) -> Option<PathBuf> {
    for ancestor in game_root.ancestors().take(6) {
        if ancestor.join("config/config.vdf").is_file() {
            return Some(ancestor.to_path_buf());
        }
    }
    let roots = steam::steam_roots();
    roots
        .iter()
        .find(|root| root.join("config/config.vdf").is_file())
        .cloned()
        .or_else(|| {
            roots
                .into_iter()
                .find(|root| root.join("steamapps").is_dir())
        })
}

/// Library that owns the game folder, where Steam keeps its compat data.
fn game_library_root(game_root: &Path) -> Option<PathBuf> {
    game_root
        .ancestors()
        .take(6)
        .find(|ancestor| ancestor.join("steamapps").is_dir())
        .map(Path::to_path_buf)
}

/// Compatibility tool Steam has selected for app 1005300, e.g. `proton_11`.
///
/// The per-app entry wins over the global `"0"` default, matching Steam.
fn compat_tool_name(steam_root: &Path) -> Option<String> {
    let text = fs::read_to_string(steam_root.join("config/config.vdf")).ok()?;
    let config = steam::parse_vdf(&text).ok()?;
    let mapping = config
        .get("InstallConfigStore")?
        .get("Software")?
        .get("Valve")?
        .get("Steam")?
        .get("CompatToolMapping")?;
    [STEAM_APP_ID, "0"]
        .iter()
        .find_map(|key| mapping.get(*key)?.get("name")?.as_str().map(str::to_string))
}

/// Proton executable for this Steam root, or `None` when none is installed.
fn resolve_proton(steam_root: &Path) -> Option<PathBuf> {
    proton_candidates(steam_root)
        .into_iter()
        .find_map(|dir| proton_executable(&dir))
}

/// Proton directories in preference order: Steam's selected tool first, then
/// every installed Proton from newest to oldest (Experimental counts as newest).
fn proton_candidates(steam_root: &Path) -> Vec<PathBuf> {
    let common = steam_root.join("steamapps/common");
    let mut candidates = Vec::new();
    if let Some(tool) = compat_tool_name(steam_root) {
        if let Some(dir) = proton_for_tool(&common, &tool) {
            candidates.push(dir);
        }
    }
    let mut installed = proton_dirs(&common);
    installed.sort_by(|left, right| {
        proton_rank(right)
            .cmp(&proton_rank(left))
            .then_with(|| left.cmp(right))
    });
    for dir in installed {
        if !candidates.contains(&dir) {
            candidates.push(dir);
        }
    }
    candidates
}

/// Installed Proton folders (only those that actually contain `proton`).
fn proton_dirs(common: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(common) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.to_lowercase().starts_with("proton"))
        })
        .filter(|path| proton_executable(path).is_some())
        .collect()
}

fn proton_executable(dir: &Path) -> Option<PathBuf> {
    let executable = dir.join("proton");
    executable.is_file().then_some(executable)
}

/// Map a Steam compat tool name (`proton_11`, `proton_experimental`, ...) to an
/// installed Proton directory. Steam's own mapping is not public, so the words
/// of the tool name are matched against the folder name.
fn proton_for_tool(common: &Path, tool: &str) -> Option<PathBuf> {
    let direct = common.join(tool);
    if proton_executable(&direct).is_some() {
        return Some(direct);
    }
    let wanted = tool.strip_prefix("proton_").unwrap_or(tool).to_lowercase();
    let mut matching: Vec<PathBuf> = proton_dirs(common)
        .into_iter()
        .filter(|dir| {
            dir.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.to_lowercase()
                        .split(|character: char| !character.is_ascii_alphanumeric())
                        .any(|token| token == wanted)
                })
        })
        .collect();
    matching.sort_by(|left, right| {
        proton_rank(right)
            .cmp(&proton_rank(left))
            .then_with(|| left.cmp(right))
    });
    matching.into_iter().next()
}

/// Sort key for installed Protons: Experimental is newest, then larger numeric
/// versions; folders without a version rank below numbered ones.
fn proton_rank(dir: &Path) -> (u8, u32, u32) {
    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_lowercase();
    if name.contains("experimental") {
        return (2, 0, 0);
    }
    let mut numbers = name
        .split(|character: char| !character.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u32>().ok());
    let major = numbers.next().unwrap_or(0);
    let minor = numbers.next().unwrap_or(0);
    (1, major, minor)
}

fn open_uri(url: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(windows)]
    let mut command = {
        // `start` is a cmd builtin; the empty title keeps the URL out of the
        // title position.
        let mut command = Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    };

    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open {url}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn fake_proton(steam_root: &Path, name: &str) {
        let dir = steam_root.join("steamapps/common").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("proton"), "").unwrap();
    }

    fn write_compat_mapping(steam_root: &Path, entries: &str) {
        let config = steam_root.join("config");
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("config.vdf"),
            format!(
                r#""InstallConfigStore"
{{
	"Software"
	{{
		"Valve"
		{{
			"Steam"
			{{
				"CompatToolMapping"
				{{
{entries}
				}}
			}}
		}}
	}}
}}
"#
            ),
        )
        .unwrap();
    }

    #[test]
    fn game_swf_points_at_the_installed_game_entries() {
        assert_eq!(
            game_swf("TriviaDeath2"),
            "games/TriviaDeath2/TriviaDeath2.swf"
        );
        assert_eq!(
            game_swf("PushTheButton"),
            "games/PushTheButton/PushTheButton.swf"
        );
    }

    #[test]
    fn launch_arguments_use_the_exe_option_spelling() {
        assert_eq!(
            launch_arguments("TriviaDeath2"),
            vec![
                "-launchTo",
                "games/TriviaDeath2/TriviaDeath2.swf",
                "-jbg.config",
                "isBundle=false",
            ]
        );
    }

    #[test]
    fn launch_uri_is_percent_encoded() {
        assert_eq!(
            launch_uri(&launch_arguments("PushTheButton")),
            "steam://run/1005300//-launchTo%20games%2FPushTheButton%2FPushTheButton.swf%20-jbg.config%20isBundle%3Dfalse"
        );
    }

    #[test]
    fn percent_encoding_keeps_unreserved_characters() {
        assert_eq!(percent_encode("Az09-._~"), "Az09-._~");
        assert_eq!(percent_encode("a b/c=d"), "a%20b%2Fc%3Dd");
    }

    #[test]
    fn missing_swf_is_named_in_the_error() {
        let temp = tempdir().unwrap();
        let log_dir = temp.path().join("logs");
        let error = launch_game(temp.path(), "TriviaDeath2", &log_dir).unwrap_err();
        assert!(
            error.contains("games/TriviaDeath2/TriviaDeath2.swf"),
            "{error}"
        );
        // Nothing is written when the game is not there.
        assert!(!temp.path().join(APPID_HINT_FILE).exists());
    }

    #[test]
    fn appid_hint_is_written_once_and_never_overwritten() {
        let temp = tempdir().unwrap();
        assert!(ensure_appid_hint(temp.path()).unwrap());
        assert_eq!(
            fs::read_to_string(temp.path().join(APPID_HINT_FILE)).unwrap(),
            STEAM_APP_ID
        );
        assert!(!ensure_appid_hint(temp.path()).unwrap());

        fs::write(temp.path().join(APPID_HINT_FILE), "2828500").unwrap();
        assert!(!ensure_appid_hint(temp.path()).unwrap());
        assert_eq!(
            fs::read_to_string(temp.path().join(APPID_HINT_FILE)).unwrap(),
            "2828500"
        );
    }

    #[test]
    fn compat_tool_mapping_prefers_the_app_entry_then_the_default() {
        let temp = tempdir().unwrap();
        let steam_root = temp.path().join("Steam");
        write_compat_mapping(
            &steam_root,
            r#""0" { "name" "proton_11" }
"1005300" { "name" "proton_9" }"#,
        );
        assert_eq!(compat_tool_name(&steam_root).as_deref(), Some("proton_9"));

        write_compat_mapping(&steam_root, r#""0" { "name" "proton_11" }"#);
        assert_eq!(compat_tool_name(&steam_root).as_deref(), Some("proton_11"));
    }

    #[test]
    fn proton_resolution_prefers_the_configured_tool() {
        let temp = tempdir().unwrap();
        let steam_root = temp.path().join("Steam");
        fake_proton(&steam_root, "Proton 9.0");
        fake_proton(&steam_root, "Proton 11.0");
        fake_proton(&steam_root, "Proton - Experimental");
        write_compat_mapping(&steam_root, r#""0" { "name" "proton_9" }"#);

        assert_eq!(
            resolve_proton(&steam_root),
            Some(steam_root.join("steamapps/common/Proton 9.0/proton"))
        );
    }

    #[test]
    fn proton_fallback_prefers_experimental_then_the_newest_version() {
        let temp = tempdir().unwrap();
        let steam_root = temp.path().join("Steam");
        for name in [
            "Proton 9.0",
            "Proton 10.0",
            "Proton 11.0",
            "Proton - Experimental",
        ] {
            fake_proton(&steam_root, name);
        }

        let names: Vec<String> = proton_candidates(&steam_root)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "Proton - Experimental",
                "Proton 11.0",
                "Proton 10.0",
                "Proton 9.0"
            ]
        );
    }

    #[test]
    fn proton_dirs_without_an_executable_are_skipped() {
        let temp = tempdir().unwrap();
        let steam_root = temp.path().join("Steam");
        fs::create_dir_all(steam_root.join("steamapps/common/Proton 12.0")).unwrap();
        fake_proton(&steam_root, "Proton 11.0");

        assert_eq!(
            resolve_proton(&steam_root),
            Some(steam_root.join("steamapps/common/Proton 11.0/proton"))
        );
    }

    #[test]
    fn steam_root_and_library_are_found_from_the_game_folder() {
        let temp = tempdir().unwrap();
        let steam_root = temp.path().join("Steam");
        let game_root = steam_root.join("steamapps/common/The Jackbox Party Pack 6");
        fs::create_dir_all(&game_root).unwrap();
        write_compat_mapping(&steam_root, "");

        assert_eq!(locate_steam_root(&game_root), Some(steam_root.clone()));
        assert_eq!(game_library_root(&game_root), Some(steam_root));
    }

    /// Value of one explicitly set environment variable on `command`.
    #[cfg(target_os = "linux")]
    fn command_env(command: &Command, name: &str) -> Option<String> {
        command
            .get_envs()
            .find(|(key, _)| key.to_str() == Some(name))
            .and_then(|(_, value)| value)
            .map(|value| value.to_string_lossy().into_owned())
    }

    /// Whether `command` explicitly removes `name` from the inherited env.
    fn command_removes_env(command: &Command, name: &str) -> bool {
        command
            .get_envs()
            .any(|(key, value)| key.to_str() == Some(name) && value.is_none())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_launch_sets_the_steam_environment() {
        let temp = tempdir().unwrap();
        let steam_root = temp.path().join("Steam");
        let library_root = temp.path().join("Library");
        let game_root = library_root.join("steamapps/common/The Jackbox Party Pack 6");
        fs::create_dir_all(&game_root).unwrap();
        let compat_data = library_root.join(COMPAT_DATA);
        let proton = steam_root.join("steamapps/common/Proton 11.0/proton");
        let exe = game_root.join(GAME_EXE);

        let command = linux_launch_command(&game_root, &steam_root, &compat_data, &proton, &exe);

        assert_eq!(
            command_env(&command, "SteamAppId").as_deref(),
            Some(STEAM_APP_ID)
        );
        assert_eq!(
            command_env(&command, "SteamGameId").as_deref(),
            Some(STEAM_APP_ID)
        );
        assert_eq!(
            command_env(&command, "SteamClientLaunch").as_deref(),
            Some("1")
        );
        assert_eq!(
            command_env(&command, "STEAM_COMPAT_APP_ID").as_deref(),
            Some(STEAM_APP_ID)
        );
        assert_eq!(
            command_env(&command, "STEAM_COMPAT_DATA_PATH"),
            Some(compat_data.to_string_lossy().into_owned())
        );
        assert_eq!(
            command_env(&command, "STEAM_COMPAT_CLIENT_INSTALL_PATH"),
            Some(steam_root.to_string_lossy().into_owned())
        );
        assert_eq!(
            command_env(&command, "STEAM_COMPAT_INSTALL_PATH"),
            Some(game_root.to_string_lossy().into_owned())
        );
        assert_eq!(
            command_env(&command, "STEAM_COMPAT_LIBRARY_PATHS"),
            Some(
                library_root
                    .join("steamapps")
                    .to_string_lossy()
                    .into_owned()
            )
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_launch_library_paths_fall_back_to_the_steam_root() {
        let temp = tempdir().unwrap();
        let steam_root = temp.path().join("Steam");
        let game_root = temp.path().join("Elsewhere/The Jackbox Party Pack 6");
        fs::create_dir_all(&game_root).unwrap();

        let command = linux_launch_command(
            &game_root,
            &steam_root,
            &steam_root.join(COMPAT_DATA),
            &steam_root.join("proton"),
            &game_root.join(GAME_EXE),
        );

        assert_eq!(
            command_env(&command, "STEAM_COMPAT_LIBRARY_PATHS"),
            Some(steam_root.join("steamapps").to_string_lossy().into_owned())
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_launch_scrubs_the_appimage_environment() {
        let temp = tempdir().unwrap();
        let steam_root = temp.path().join("Steam");
        let game_root = temp.path().join("The Jackbox Party Pack 6");
        fs::create_dir_all(&game_root).unwrap();

        let command = linux_launch_command(
            &game_root,
            &steam_root,
            &steam_root.join(COMPAT_DATA),
            &steam_root.join("proton"),
            &game_root.join(GAME_EXE),
        );

        for name in SCRUBBED_ENV {
            assert!(command_removes_env(&command, name), "{name} is not removed");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn scrubbed_variables_do_not_reach_the_child() {
        let mut command = Command::new("env");
        command
            .env("PYTHONHOME", "/broken/appdir/usr")
            .env("PYTHONPATH", "/broken/appdir/usr/share/pyshared")
            .env("APPIMAGE", "/tmp/launcher.AppImage")
            .env("LD_PRELOAD", "/broken/libpreload.so");
        scrub_launch_env(&mut command);

        let output = command.output().unwrap();
        let environment = String::from_utf8_lossy(&output.stdout);
        for line in environment.lines() {
            assert!(!line.starts_with("PYTHONHOME="), "{line}");
            assert!(!line.starts_with("PYTHONPATH="), "{line}");
            assert!(!line.starts_with("APPIMAGE="), "{line}");
            assert!(!line.starts_with("LD_PRELOAD="), "{line}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn immediate_exit_is_reported_with_the_log_tail() {
        let temp = tempdir().unwrap();
        let log_path = temp.path().join(LAUNCH_LOG_FILE);
        let mut command = Command::new("/bin/false");

        let error = spawn_and_monitor(&mut command, &log_path).unwrap_err();

        assert!(error.starts_with(IMMEDIATE_EXIT_PREFIX), "{error}");
        assert!(
            error.contains(&log_path.display().to_string()),
            "the error names the log: {error}"
        );
        assert!(
            error.contains("/bin/false"),
            "the error has details: {error}"
        );
        let log = fs::read_to_string(&log_path).unwrap();
        assert!(log.contains("/bin/false"), "{log}");
        assert!(log.contains("exited immediately"), "{log}");
    }

    #[cfg(unix)]
    #[test]
    fn a_process_that_survives_the_startup_window_is_reported_launched() {
        let temp = tempdir().unwrap();
        let log_path = temp.path().join(LAUNCH_LOG_FILE);
        let mut command = Command::new("sleep");
        command.arg("5");

        let pid = spawn_and_monitor(&mut command, &log_path).unwrap();

        assert!(pid > 0);
        assert!(fs::read_to_string(&log_path).unwrap().contains("sleep"));
        // The reaper thread owns the child now; stop the sleeper early.
        #[cfg(target_os = "linux")]
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn spawn_detached_writes_the_attempt_header() {
        let temp = tempdir().unwrap();
        let log_dir = temp.path().join("logs");
        let mut command = Command::new("/bin/true");
        let args: [String; 0] = [];

        let error =
            spawn_detached(&mut command, temp.path(), &args, &log_dir, "TriviaDeath2").unwrap_err();

        assert!(matches!(error, DirectLaunchError::Exited(_)));
        let log = fs::read_to_string(log_dir.join(LAUNCH_LOG_FILE)).unwrap();
        assert!(log.contains("launch TriviaDeath2"), "{log}");
        assert!(log.contains('T') && log.contains('Z'), "{log}");
    }

    #[test]
    fn utc_timestamps_are_iso_8601() {
        assert_eq!(utc_timestamp_at(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_timestamp_at(1_672_531_200), "2023-01-01T00:00:00Z");
        assert_eq!(utc_timestamp_at(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn log_tail_keeps_the_last_lines_and_shortens_long_ones() {
        let temp = tempdir().unwrap();
        let log_path = temp.path().join(LAUNCH_LOG_FILE);
        let long_line = "x".repeat(LOG_LINE_CHARS + 50);
        let mut lines: Vec<String> = (0..LOG_TAIL_LINES + 5)
            .map(|i| format!("line {i}"))
            .collect();
        lines.push(long_line);
        fs::write(&log_path, lines.join("\n")).unwrap();

        let tail = log_tail(&log_path);
        let tail_lines: Vec<&str> = tail.lines().collect();
        assert_eq!(tail_lines.len(), LOG_TAIL_LINES);
        assert!(!tail.contains("line 0\n"), "old lines are dropped: {tail}");
        let last = tail_lines.last().unwrap();
        assert_eq!(last.chars().count(), LOG_LINE_CHARS + 1);
        assert!(last.ends_with('…'));
    }

    #[test]
    fn direct_launch_reports_a_missing_game_executable() {
        let temp = tempdir().unwrap();
        let error = direct_launch(
            temp.path(),
            &launch_arguments("TriviaDeath2"),
            &temp.path().join("logs"),
            "TriviaDeath2",
        )
        .unwrap_err();
        let message = match error {
            DirectLaunchError::Unavailable(message) | DirectLaunchError::Exited(message) => message,
        };
        assert!(!message.is_empty());
    }
}
