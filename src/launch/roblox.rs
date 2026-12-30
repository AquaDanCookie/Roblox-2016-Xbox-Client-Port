//! Hands games to the official Roblox app for Windows and follows them
//! through its logs and processes.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{JoinTarget, RuntimeStatus, uri_for_place};
use crate::windows;

pub const DOWNLOAD_URL: &str = "https://www.roblox.com/download";
const PLAYER: &str = "RobloxPlayerBeta.exe";
const STORE_PACKAGE: &str = "ROBLOXCORPORATION.ROBLOX_55nm5eh3cm0pr";
/// The player and the programs that update it before a game opens.
const PROCESSES: [&str; 3] = [
    PLAYER,
    "RobloxPlayerLauncher.exe",
    "RobloxPlayerInstaller.exe",
];
const STORE_PROCESS: &str = "Windows10Universal.exe";
/// The player can restart itself, so a short gap does not mean it closed.
const EXIT_GRACE: Duration = Duration::from_secs(4);
/// A teleport between places disconnects first and joins again.
const TELEPORT_GRACE: Duration = Duration::from_secs(45);

fn version_dirs() -> Vec<PathBuf> {
    ["LOCALAPPDATA", "ProgramFiles(x86)", "ProgramFiles"]
        .into_iter()
        .filter_map(windows::env_dir)
        .map(|root| root.join(r"Roblox\Versions"))
        .collect()
}

/// Updates leave older version folders behind, so the newest player wins.
fn find_player(roots: &[PathBuf]) -> Option<PathBuf> {
    roots
        .iter()
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path().join(PLAYER))
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            Some((modified, path))
        })
        .max()
        .map(|(_, path)| path)
}

fn store_dir() -> Option<PathBuf> {
    windows::env_dir("LOCALAPPDATA")
        .map(|root| root.join("Packages").join(STORE_PACKAGE))
        .filter(|path| path.is_dir())
}

pub fn detect() -> RuntimeStatus {
    let handler = windows::protocol_handler("roblox");
    let player = find_player(&version_dirs());
    let version = player
        .as_deref()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let detail = match (&handler, &player) {
        (Some(path), _) => format!("roblox:// opens {}", path.display()),
        (None, Some(path)) => path.display().to_string(),
        (None, None) if store_dir().is_some() => "Microsoft Store app".to_owned(),
        (None, None) => {
            return RuntimeStatus {
                installed: false,
                version,
                detail: "not installed".to_owned(),
            };
        }
    };
    RuntimeStatus {
        installed: true,
        version,
        detail,
    }
}

pub fn spawn_launch(place_id: u64, target: JoinTarget<'_>) -> Result<GameProcess, String> {
    let uri = uri_for_place(place_id, target);
    let result = if windows::protocol_handler("roblox").is_some() {
        windows::open(&uri)
    } else if let Some(player) = find_player(&version_dirs()) {
        let mut command = std::process::Command::new(player);
        command.arg(&uri);
        crate::util::spawn_detached(command)
    } else if store_dir().is_some() {
        windows::open(&uri)
    } else {
        return Err(crate::requirements::runtime_help());
    };
    result.map_err(|error| format!("Could not start Roblox: {error}"))?;
    Ok(GameProcess::new())
}

/// Opens the Roblox app, or its download page when it is not installed.
pub fn open_runtime() -> Result<(), String> {
    let result = match find_player(&version_dirs()) {
        Some(player) => crate::util::spawn_detached(std::process::Command::new(player)),
        None if detect().installed => windows::open("roblox://"),
        None => windows::open(DOWNLOAD_URL),
    };
    result.map_err(|error| format!("Could not open Roblox: {error}"))
}

/// The Roblox player. Windows starts it through the protocol handler, so it
/// is not a child of the shell and is followed by its program name instead.
pub struct GameProcess {
    names: Vec<&'static str>,
    checked: Instant,
    seen: bool,
    missing_since: Option<Instant>,
}

impl GameProcess {
    fn new() -> Self {
        let mut names = PROCESSES.to_vec();
        if store_dir().is_some() {
            names.push(STORE_PROCESS);
        }
        Self {
            names,
            checked: Instant::now(),
            seen: false,
            missing_since: None,
        }
    }

    /// `Some` once the player was running and has closed.
    pub fn try_wait(&mut self) -> std::io::Result<Option<bool>> {
        let now = Instant::now();
        if now.duration_since(self.checked) < Duration::from_secs(1) {
            return Ok(None);
        }
        self.checked = now;
        let running = windows::processes().iter().any(|(_, name)| {
            self.names
                .iter()
                .any(|wanted| name.eq_ignore_ascii_case(wanted))
        });
        Ok(self.update(running, now))
    }

    fn update(&mut self, running: bool, now: Instant) -> Option<bool> {
        if running {
            self.seen = true;
            self.missing_since = None;
            return None;
        }
        if !self.seen {
            return None;
        }
        let since = *self.missing_since.get_or_insert(now);
        (now.duration_since(since) >= EXIT_GRACE).then_some(false)
    }

    /// Only a child process needs reaping.
    pub fn release(self) {}
}

pub fn log_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(local) = windows::env_dir("LOCALAPPDATA") {
        dirs.push(local.join(r"Roblox\logs"));
    }
    if let Some(store) = store_dir() {
        dirs.push(store.join(r"LocalState\logs"));
    }
    dirs
}

/// Follows every player log written after the launch. A new player writes a
/// new file; one that was already open keeps writing to its own.
pub struct LaunchLog {
    dirs: Vec<PathBuf>,
    offsets: HashMap<PathBuf, u64>,
    path: PathBuf,
    state: JoinState,
}

impl LaunchLog {
    pub fn start() -> Self {
        Self::snapshot(log_dirs())
    }

    fn snapshot(dirs: Vec<PathBuf>) -> Self {
        let offsets = player_logs(&dirs)
            .into_iter()
            .map(|path| {
                let length = file_length(&path);
                (path, length)
            })
            .collect();
        Self {
            path: dirs.first().cloned().unwrap_or_default(),
            dirs,
            offsets,
            state: JoinState::default(),
        }
    }

    /// The log in use, or the log folder until the player has written one.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn poll(&mut self, place_id: u64) -> bool {
        for path in player_logs(&self.dirs) {
            let offset = self.offsets.entry(path.clone()).or_insert(0);
            let text = read_lines_from(&path, offset);
            if text.is_empty() {
                continue;
            }
            for line in text.lines() {
                self.state.read(line, place_id, Instant::now());
            }
            self.path = path;
        }
        self.state.joined
    }

    /// The player went back to the Roblox app, which stays open.
    pub fn left(&self) -> bool {
        self.state.left(Instant::now())
    }

    /// The account that joined, as Roblox reports it.
    pub fn user_id(&self) -> Option<u64> {
        self.state.user_id
    }
}

fn player_logs(dirs: &[PathBuf]) -> Vec<PathBuf> {
    dirs.iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy().to_ascii_lowercase();
                name.contains("player") && name.ends_with(".log")
            })
        })
        .collect()
}

/// Folder listings show an old size while a program still has the file open.
fn file_length(path: &Path) -> u64 {
    std::fs::File::open(path)
        .and_then(|mut file| file.seek(SeekFrom::End(0)))
        .unwrap_or(0)
}

/// Reads complete lines after `offset`; a half-written one waits.
fn read_lines_from(path: &Path, offset: &mut u64) -> String {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|mut file| {
        file.seek(SeekFrom::Start(*offset))?;
        file.read_to_end(&mut bytes)
    });
    if read.is_err() {
        return String::new();
    }
    let end = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    *offset += end as u64;
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

#[derive(Default)]
struct JoinState {
    /// Roblox is connecting to the requested place.
    joining: bool,
    joined: bool,
    user_id: Option<u64>,
    back_in_app: bool,
    disconnected: Option<Instant>,
}

impl JoinState {
    /// Lines look like `2025-01-01T00:00:00.000Z,1.0,2b4c,6 [FLog::Network] ...`.
    /// Matching the start of the message keeps text printed by a game from
    /// passing for one of these.
    fn read(&mut self, line: &str, place_id: u64, now: Instant) {
        let Some((_, message)) = line.split_once(' ') else {
            return;
        };
        if let Some(rest) = message.strip_prefix("[FLog::Output] ! Joining game '") {
            let place = rest
                .split_once("' place ")
                .and_then(|(_, rest)| rest.split(' ').next())
                .and_then(|place| place.parse::<u64>().ok());
            self.joining = place == Some(place_id);
            self.back_in_app = false;
            self.disconnected = None;
        } else if let Some(rest) =
            message.strip_prefix("[FLog::GameJoinLoadTime] Report game_join_loadtime:")
        {
            if self.joining {
                self.user_id = rest
                    .split(',')
                    .find_map(|field| field.trim().strip_prefix("userid:"))
                    .and_then(|id| id.trim().parse().ok());
            }
        } else if message.starts_with("[FLog::Network] serverId: ")
            || message.starts_with("[FLog::Network] Replicator created")
        {
            self.joined |= self.joining;
        } else if message.starts_with("[FLog::SingleSurfaceApp] leaveUGCGameInternal") {
            self.back_in_app = true;
            self.joining = false;
        } else if message.starts_with("[FLog::Network] Time to disconnect replication data:") {
            self.disconnected = Some(now);
        }
    }

    fn left(&self, now: Instant) -> bool {
        self.joined
            && (self.back_in_app
                || self
                    .disconnected
                    .is_some_and(|at| now.duration_since(at) >= TELEPORT_GRACE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const JOINING: &str = "2026-01-01T00:00:01.000Z,1.000000,2750,6 [FLog::Output] ! Joining game '0b6a7c1e-1111-2222-3333-444455556666' place 189707 at 10.0.0.1\r\n";
    const LOADTIME: &str = "2026-01-01T00:00:01.001Z,1.001000,2750,6 [FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:189707, join_time:0.69, universeid:65241, referral_page:RequestGame, sid:0b6a7c1e-1111-2222-3333-444455556666, clienttime:1.5, userid:1234, \r\n";
    const CONNECTED: &str =
        "2026-01-01T00:00:02.000Z,2.000000,2754,7 [FLog::Network] serverId: 192.0.2.1|62302\r\n";
    const BACK: &str = "2026-01-01T00:01:02.000Z,62.000000,2ef0,6 [FLog::SingleSurfaceApp] leaveUGCGameInternal\r\n";
    const DISCONNECTED: &str = "2026-01-01T00:01:02.100Z,62.100000,2ef0,7 [FLog::Network] Time to disconnect replication data: 0.9\r\n";

    fn state(lines: &[&str], place_id: u64) -> JoinState {
        let mut state = JoinState::default();
        for line in lines {
            state.read(line.trim_end(), place_id, Instant::now());
        }
        state
    }

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("roblox-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_join_needs_the_place_and_a_server_connection() {
        assert!(!state(&[JOINING, LOADTIME], 189707).joined);
        assert!(!state(&[CONNECTED], 189707).joined);
        assert!(!state(&[JOINING, CONNECTED], 18970).joined);
        let joined = state(&[JOINING, LOADTIME, CONNECTED], 189707);
        assert!(joined.joined);
        assert_eq!(joined.user_id, Some(1234));
        assert!(!joined.left(Instant::now()));
    }

    #[test]
    fn text_printed_by_a_game_is_not_a_join() {
        let printed = "2026-01-01T00:00:01.000Z,1.0,2750,6 [FLog::Output] [FLog::Network] serverId: 192.0.2.1|1";
        assert!(!state(&[JOINING, printed], 189707).joined);
    }

    #[test]
    fn leaving_is_told_apart_from_a_teleport() {
        let now = Instant::now();
        assert!(state(&[JOINING, CONNECTED, BACK], 189707).left(now));
        let later = now + TELEPORT_GRACE + Duration::from_secs(1);
        let dropped = state(&[JOINING, CONNECTED, DISCONNECTED], 189707);
        assert!(!dropped.left(now));
        assert!(dropped.left(later));
        let teleported = state(&[JOINING, CONNECTED, DISCONNECTED, JOINING], 189707);
        assert!(!teleported.left(later));
    }

    #[test]
    fn only_lines_written_after_the_launch_count() {
        let dir = scratch("offset");
        let old = dir.join("0.700.0_20260101T000000Z_Player_AAAAA_last.log");
        std::fs::write(&old, [JOINING, CONNECTED].concat()).unwrap();
        std::fs::write(dir.join("RobloxPlayerInstaller_1.txt"), JOINING).unwrap();
        let mut log = LaunchLog::snapshot(vec![dir.clone(), dir.join("missing")]);
        assert_eq!(log.path(), dir);
        assert!(!log.poll(189707));

        let new = dir.join("0.700.0_20260101T000100Z_Player_BBBBB_last.log");
        let mut file = std::fs::File::create(&new).unwrap();
        file.write_all(JOINING.as_bytes()).unwrap();
        file.write_all(&CONNECTED.as_bytes()[..40]).unwrap();
        assert!(!log.poll(189707));
        assert_eq!(log.path(), new);
        file.write_all(&CONNECTED.as_bytes()[40..]).unwrap();
        assert!(log.poll(189707));
        drop(file);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_player_counts_as_closed_only_after_it_ran() {
        let mut game = GameProcess::new();
        let start = Instant::now();
        assert_eq!(game.update(false, start + Duration::from_secs(60)), None);
        assert_eq!(game.update(true, start), None);
        assert_eq!(game.update(false, start), None);
        assert_eq!(game.update(true, start + Duration::from_secs(1)), None);
        assert_eq!(game.update(false, start + Duration::from_secs(2)), None);
        assert_eq!(
            game.update(false, start + Duration::from_secs(2) + EXIT_GRACE),
            Some(false)
        );
    }

    #[test]
    fn the_newest_installed_player_is_used() {
        let root = scratch("versions");
        assert_eq!(find_player(std::slice::from_ref(&root)), None);
        std::fs::create_dir_all(root.join("version-studio")).unwrap();
        for name in ["version-a", "version-b"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join(PLAYER), "").unwrap();
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(
            find_player(std::slice::from_ref(&root)),
            Some(root.join("version-b").join(PLAYER))
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
