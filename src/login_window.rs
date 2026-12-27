//! Roblox sign-in through a browser that is already installed.
//!
//! The browser runs with a temporary profile. A background thread waits for
//! the Roblox session cookie, closes the browser and deletes the profile.

use std::io::{PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::config::Paths;

const LOGIN_URL: &str = "https://www.roblox.com/login";
const SESSION_COOKIE: &str = ".ROBLOSECURITY";
const PROFILE_PREFIX: &str = "login-profile-";
const POLL: Duration = Duration::from_millis(500);
/// A cold Flatpak or Snap start can take this long on a slow disk.
const START_TIMEOUT: Duration = Duration::from_secs(45);

const FIREFOX_PREFS: &str = r#"user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.preonboarding.enabled", false);
user_pref("browser.privatebrowsing.autostart", false);
user_pref("browser.sessionstore.resume_from_crash", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("datareporting.policy.dataSubmissionPolicyBypassNotification", true);
user_pref("datareporting.policy.firstRunURL", "");
user_pref("signon.rememberSignons", false);
user_pref("startup.homepage_welcome_url", "");
user_pref("termsofuse.bypassNotification", true);
user_pref("toolkit.legacyUserProfileCustomizations.stylesheets", true);
"#;
/// The address bar stays visible so the page can be checked before typing a
/// password.
const FIREFOX_CSS: &str = "#TabsToolbar, #PersonalToolbar { visibility: collapse !important; }\n";
const CHROMIUM_PREFS: &str =
    r#"{"credentials_enable_service":false,"profile":{"password_manager_enabled":false}}"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Chromium,
    Firefox,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Package {
    Native(PathBuf),
    Snap { command: PathBuf, name: String },
    Flatpak(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Browser {
    engine: Engine,
    package: Package,
}

/// Chromium comes first: its app mode gives a plain window without tabs.
const COMMANDS: &[(Engine, &[&str])] = &[
    (
        Engine::Chromium,
        &[
            "chromium",
            "chromium-browser",
            "google-chrome-stable",
            "google-chrome",
            "brave",
            "brave-browser",
            "microsoft-edge-stable",
            "microsoft-edge",
            "vivaldi-stable",
            "vivaldi",
            "helium-browser",
            "helium",
            "thorium-browser",
        ],
    ),
    (
        Engine::Firefox,
        &[
            "firefox",
            "firefox-esr",
            "librewolf",
            "floorp",
            "waterfox",
            "zen-browser",
            "zen",
        ],
    ),
];

const FLATPAKS: &[(Engine, &[&str])] = &[
    (
        Engine::Chromium,
        &[
            "org.chromium.Chromium",
            "io.github.ungoogled_software.ungoogled_chromium",
            "com.google.Chrome",
            "com.brave.Browser",
            "com.microsoft.Edge",
            "com.vivaldi.Vivaldi",
        ],
    ),
    (
        Engine::Firefox,
        &[
            "org.mozilla.firefox",
            "io.gitlab.librewolf-community",
            "one.ablaze.floorp",
            "net.waterfox.waterfox",
            "app.zen_browser.zen",
        ],
    ),
];

impl Browser {
    fn name(&self) -> String {
        match &self.package {
            Package::Native(path) => path.display().to_string(),
            Package::Snap { name, .. } => format!("{name} (Snap)"),
            Package::Flatpak(id) => format!("{id} (Flatpak)"),
        }
    }

    /// Snaps cannot read hidden folders in the home directory, so their
    /// profile goes into the folder the Snap owns.
    fn profile_root(&self, paths: &Paths) -> PathBuf {
        match &self.package {
            Package::Snap { name, .. } => snap_common(name),
            _ => paths.data_dir.clone(),
        }
    }

    fn command(&self, profile: &Path) -> Command {
        let mut command = match &self.package {
            Package::Native(path) | Package::Snap { command: path, .. } => Command::new(path),
            Package::Flatpak(id) => {
                let mut command = Command::new("flatpak");
                command
                    .args(["run", "--die-with-parent"])
                    .arg(format!("--filesystem={}", profile.display()))
                    .arg(id);
                command
            }
        };
        match self.engine {
            Engine::Chromium => command
                .arg(format!("--app={LOGIN_URL}"))
                .arg(format!("--user-data-dir={}", profile.display()))
                .args([
                    "--remote-debugging-pipe",
                    "--no-first-run",
                    "--no-default-browser-check",
                    // Without this a new profile can open a keyring prompt.
                    "--password-store=basic",
                    "--window-size=1000,800",
                ]),
            Engine::Firefox => command
                .args(["--new-instance", "--profile"])
                .arg(profile)
                .args(["--width", "1000", "--height", "800", LOGIN_URL]),
        };
        command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn snap_common(name: &str) -> PathBuf {
    home().join("snap").join(name).join("common")
}

/// Ubuntu ships `/usr/bin/firefox` as a script that starts the Snap.
fn snap_name(command: &Path) -> Option<String> {
    if let Ok(name) = command.strip_prefix("/snap/bin") {
        return Some(name.display().to_string());
    }
    if std::fs::metadata(command).ok()?.len() > 16 * 1024 {
        return None;
    }
    let script = std::fs::read_to_string(command).ok()?;
    let (_, rest) = script.split_once("/snap/bin/")?;
    let name: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .collect();
    (!name.is_empty()).then_some(name)
}

fn flatpak_roots() -> Vec<PathBuf> {
    let user = std::env::var_os("FLATPAK_USER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share/flatpak"));
    vec![user, PathBuf::from("/var/lib/flatpak")]
}

fn detect(search: &[PathBuf], flatpak_roots: &[PathBuf]) -> Vec<Browser> {
    let mut found = Vec::new();
    for engine in [Engine::Chromium, Engine::Firefox] {
        for (_, names) in COMMANDS.iter().filter(|(kind, _)| *kind == engine) {
            for name in *names {
                let Some(command) = crate::requirements::find_in(search, name) else {
                    continue;
                };
                let package = match snap_name(&command) {
                    Some(name) => Package::Snap { command, name },
                    None => Package::Native(command),
                };
                found.push(Browser { engine, package });
            }
        }
        for (_, ids) in FLATPAKS.iter().filter(|(kind, _)| *kind == engine) {
            for id in *ids {
                if flatpak_roots
                    .iter()
                    .any(|root| root.join("app").join(id).join("current").exists())
                {
                    found.push(Browser {
                        engine,
                        package: Package::Flatpak(id),
                    });
                }
            }
        }
    }
    found
}

fn installed_browsers() -> Vec<Browser> {
    let mut search = crate::requirements::search_path();
    search.push(PathBuf::from("/snap/bin"));
    detect(&search, &flatpak_roots())
}

pub fn browser_available() -> bool {
    !installed_browsers().is_empty()
}

pub enum LoginEvent {
    SignedIn(String),
    Closed,
    Failed(String),
}

pub struct LoginWindow {
    events: Receiver<LoginEvent>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LoginWindow {
    /// Returns `None` when no supported browser is installed.
    pub fn open(paths: &Paths) -> Option<Self> {
        let browsers = installed_browsers();
        if browsers.is_empty() {
            return None;
        }
        let paths = paths.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let (sender, events) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let _ = sender.send(sign_in(&browsers, &paths, SESSION_COOKIE, &thread_stop));
        });
        Some(Self {
            events,
            stop,
            thread: Some(thread),
        })
    }

    pub fn poll(&self) -> Option<LoginEvent> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(LoginEvent::Failed(
                "The sign-in window stopped unexpectedly.".to_owned(),
            )),
        }
    }
}

impl Drop for LoginWindow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

enum Outcome {
    Cookie(String),
    Closed,
    /// The browser never got as far as showing a page.
    Unusable(String),
}

fn sign_in(browsers: &[Browser], paths: &Paths, cookie: &str, stop: &AtomicBool) -> LoginEvent {
    for browser in browsers {
        let root = browser.profile_root(paths);
        remove_stale_profiles(&root);
        let profile = match Profile::create(&root, browser.engine) {
            Ok(profile) => profile,
            Err(error) => {
                log::warn!(
                    "Could not create a sign-in profile in {}: {error}",
                    root.display()
                );
                continue;
            }
        };
        log::info!("sign-in window: {}", browser.name());
        let outcome = match browser.engine {
            Engine::Chromium => run_chromium(browser, &profile.path, cookie, stop),
            Engine::Firefox => run_firefox(browser, &profile.path, cookie, stop),
        };
        match outcome {
            Outcome::Cookie(value) => return LoginEvent::SignedIn(value),
            Outcome::Closed => return LoginEvent::Closed,
            Outcome::Unusable(reason) => {
                log::warn!(
                    "{} could not show the sign-in page: {reason}",
                    browser.name()
                );
            }
        }
    }
    LoginEvent::Failed(
        "None of the installed browsers could open the sign-in page. See the app log.".to_owned(),
    )
}

struct Profile {
    path: PathBuf,
}

impl Profile {
    fn create(root: &Path, engine: Engine) -> std::io::Result<Self> {
        let path = root.join(format!("{PROFILE_PREFIX}{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(root)?;
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        let profile = Self { path };
        match engine {
            Engine::Chromium => {
                std::fs::create_dir(profile.path.join("Default"))?;
                std::fs::write(profile.path.join("Default/Preferences"), CHROMIUM_PREFS)?;
            }
            Engine::Firefox => {
                std::fs::write(profile.path.join("user.js"), FIREFOX_PREFS)?;
                std::fs::create_dir(profile.path.join("chrome"))?;
                std::fs::write(profile.path.join("chrome/userChrome.css"), FIREFOX_CSS)?;
            }
        }
        Ok(profile)
    }
}

/// Flatpak starts Chromium's sandbox helper outside the browser's process
/// group and can leave it running. Only processes given this profile match.
fn kill_leftovers(profile: &Path) {
    let argument = format!("--user-data-dir={}", profile.display());
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<libc::pid_t>().ok())
        else {
            continue;
        };
        let command = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        if command
            .split(|byte| *byte == 0)
            .any(|part| part == argument.as_bytes())
        {
            // SAFETY: plain system call; a process that already exited is fine.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        kill_leftovers(&self.path);
        // A browser child that is still exiting can write one more file.
        for _ in 0..10 {
            match std::fs::remove_dir_all(&self.path) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        log::warn!(
            "Could not delete the sign-in profile {}",
            self.path.display()
        );
    }
}

/// Deletes profiles left by a shell that was killed during sign-in.
fn remove_stale_profiles(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix(PROFILE_PREFIX))
        else {
            continue;
        };
        if pid.parse::<u32>().is_ok() && !Path::new("/proc").join(pid).exists() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

struct BrowserProcess(Child);

impl BrowserProcess {
    fn exited(&mut self) -> bool {
        !matches!(self.0.try_wait(), Ok(None))
    }

    fn wait(&mut self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if self.exited() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn signal_group(&self, signal: libc::c_int) {
        // SAFETY: the browser leads its own process group, so this cannot
        // reach the shell or the user's other browser windows.
        unsafe {
            libc::kill(-(self.0.id() as libc::pid_t), signal);
        }
    }
}

impl Drop for BrowserProcess {
    fn drop(&mut self) {
        if !self.exited() {
            self.signal_group(libc::SIGTERM);
            self.wait(Duration::from_secs(2));
        }
        self.signal_group(libc::SIGKILL);
        let _ = self.0.wait();
    }
}

fn spawn(mut command: Command, pipes: Option<(RawFd, RawFd)>) -> std::io::Result<BrowserProcess> {
    // SAFETY: the closure only makes async-signal-safe system calls.
    unsafe {
        command.pre_exec(move || {
            // Close the browser if the shell is killed.
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            if let Some((commands, replies)) = pipes {
                // Move both ends above 9 first so neither dup2 overwrites one.
                let commands = libc::fcntl(commands, libc::F_DUPFD_CLOEXEC, 10);
                let replies = libc::fcntl(replies, libc::F_DUPFD_CLOEXEC, 10);
                if commands < 0
                    || replies < 0
                    || libc::dup2(commands, 3) < 0
                    || libc::dup2(replies, 4) < 0
                {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    command.spawn().map(BrowserProcess)
}

/// Chromium's DevTools protocol over inherited pipes. Unlike the usual
/// debugging port, no other program on the machine can connect to it.
struct DevTools {
    commands: PipeWriter,
    replies: PipeReader,
    buffer: Vec<u8>,
    next_id: u64,
}

enum DevToolsError {
    Closed,
    TimedOut,
}

impl DevTools {
    fn start(browser: &Browser, profile: &Path) -> std::io::Result<(Self, BrowserProcess)> {
        let (child_commands, commands) = std::io::pipe()?;
        let (replies, child_replies) = std::io::pipe()?;
        let process = spawn(
            browser.command(profile),
            Some((child_commands.as_raw_fd(), child_replies.as_raw_fd())),
        )?;
        let tools = Self {
            commands,
            replies,
            buffer: Vec::new(),
            next_id: 0,
        };
        Ok((tools, process))
    }

    fn call(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
        stop: &AtomicBool,
    ) -> Result<Value, DevToolsError> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({ "id": id, "method": method, "params": params })
            .to_string()
            .into_bytes();
        message.push(0);
        self.commands
            .write_all(&message)
            .map_err(|_| DevToolsError::Closed)?;

        let deadline = Instant::now() + timeout;
        loop {
            while let Some(end) = self.buffer.iter().position(|byte| *byte == 0) {
                let reply: Vec<u8> = self.buffer.drain(..=end).collect();
                let reply: Value = serde_json::from_slice(&reply[..end]).unwrap_or_default();
                if reply["id"] == id {
                    return Ok(reply["result"].clone());
                }
            }
            if stop.load(Ordering::Relaxed) {
                return Err(DevToolsError::Closed);
            }
            if Instant::now() >= deadline {
                return Err(DevToolsError::TimedOut);
            }
            let mut poll = libc::pollfd {
                fd: self.replies.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `poll` is one valid pollfd that outlives the call.
            if unsafe { libc::poll(&mut poll, 1, 100) } <= 0 {
                continue;
            }
            let mut chunk = [0; 16 * 1024];
            match self.replies.read(&mut chunk) {
                Ok(0) | Err(_) => return Err(DevToolsError::Closed),
                Ok(count) => self.buffer.extend_from_slice(&chunk[..count]),
            }
        }
    }

    fn cookie(
        &mut self,
        name: &str,
        timeout: Duration,
        stop: &AtomicBool,
    ) -> Result<Option<String>, DevToolsError> {
        let result = self.call("Storage.getCookies", json!({}), timeout, stop)?;
        Ok(find_cookie(&result, name))
    }
}

fn is_roblox_host(host: &str) -> bool {
    let host = host.trim_start_matches('.');
    host == "roblox.com" || host.ends_with(".roblox.com")
}

fn find_cookie(result: &Value, name: &str) -> Option<String> {
    result["cookies"]
        .as_array()?
        .iter()
        .find(|cookie| {
            cookie["name"] == name && cookie["domain"].as_str().is_some_and(is_roblox_host)
        })
        .and_then(|cookie| cookie["value"].as_str())
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn run_chromium(browser: &Browser, profile: &Path, cookie: &str, stop: &AtomicBool) -> Outcome {
    let (mut tools, mut process) = match DevTools::start(browser, profile) {
        Ok(started) => started,
        Err(error) => return Outcome::Unusable(error.to_string()),
    };
    match tools.cookie(cookie, START_TIMEOUT, stop) {
        Ok(_) => {}
        Err(_) if stop.load(Ordering::Relaxed) => return Outcome::Closed,
        Err(DevToolsError::Closed) => return Outcome::Unusable("it exited".to_owned()),
        Err(DevToolsError::TimedOut) => return Outcome::Unusable("it did not respond".to_owned()),
    }
    loop {
        // A busy or suspended browser can miss a poll; keep waiting for it.
        match tools.cookie(cookie, START_TIMEOUT, stop) {
            Ok(Some(value)) => {
                let _ = tools.call("Browser.close", json!({}), Duration::from_secs(1), stop);
                process.wait(Duration::from_secs(2));
                return Outcome::Cookie(value);
            }
            Ok(None) | Err(DevToolsError::TimedOut) => {}
            Err(DevToolsError::Closed) => return Outcome::Closed,
        }
        std::thread::sleep(POLL);
    }
}

fn run_firefox(browser: &Browser, profile: &Path, cookie: &str, stop: &AtomicBool) -> Outcome {
    let mut process = match spawn(browser.command(profile), None) {
        Ok(process) => process,
        Err(error) => return Outcome::Unusable(error.to_string()),
    };
    let started = Instant::now();
    let database = profile.join("cookies.sqlite");
    loop {
        if stop.load(Ordering::Relaxed) {
            return Outcome::Closed;
        }
        // Checked before the cookies, so a sign-in finished right before the
        // window closed still counts.
        let exited = process.exited();
        match read_firefox_cookie(&database, cookie) {
            Ok(Some(value)) => return Outcome::Cookie(value),
            Ok(None) => {}
            // Expected while Firefox is writing the file.
            Err(error) => log::debug!("sign-in cookies not readable yet: {error}"),
        }
        if exited {
            return if database.exists() {
                Outcome::Closed
            } else {
                Outcome::Unusable("it exited".to_owned())
            };
        }
        if !database.exists() && started.elapsed() > START_TIMEOUT {
            return Outcome::Unusable("it did not open the profile".to_owned());
        }
        std::thread::sleep(POLL);
    }
}

/// Firefox can hold an exclusive lock on its cookie database, so this reads a
/// copy. New cookies are in the write-ahead log until Firefox merges them.
fn read_firefox_cookie(database: &Path, name: &str) -> Result<Option<String>, String> {
    if !database.exists() {
        return Ok(None);
    }
    let copy = database.with_file_name("shell-cookies.sqlite");
    let copy_log = database.with_file_name("shell-cookies.sqlite-wal");
    std::fs::copy(database, &copy).map_err(|error| error.to_string())?;
    match std::fs::copy(database.with_file_name("cookies.sqlite-wal"), &copy_log) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::remove_file(&copy_log);
        }
        Err(error) => return Err(error.to_string()),
    }
    query_cookie(&copy, name).map_err(|error| error.to_string())
}

fn query_cookie(database: &Path, name: &str) -> rusqlite::Result<Option<String>> {
    let connection = rusqlite::Connection::open(database)?;
    let mut statement =
        connection.prepare("SELECT host, value FROM moz_cookies WHERE name = ?1")?;
    let mut rows = statement.query([name])?;
    while let Some(row) = rows.next()? {
        let (host, value): (String, String) = (row.get(0)?, row.get(1)?);
        if is_roblox_host(&host) && !value.is_empty() {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("roblox-login-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn executable(path: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn test_paths(root: &Path) -> Paths {
        let mut paths = Paths::new();
        paths.data_dir = root.join("data");
        paths
    }

    #[test]
    fn finds_native_snap_and_flatpak_browsers() {
        let root = scratch("detect");
        let bin = root.join("bin");
        executable(&bin.join("librewolf"), "#!/bin/sh\n");
        executable(
            &bin.join("firefox"),
            "#!/bin/sh\nexec /snap/bin/firefox \"$@\"\n",
        );
        std::fs::create_dir_all(root.join("flatpak/app/org.chromium.Chromium/current")).unwrap();

        let found = detect(std::slice::from_ref(&bin), &[root.join("flatpak")]);
        assert_eq!(
            found,
            [
                Browser {
                    engine: Engine::Chromium,
                    package: Package::Flatpak("org.chromium.Chromium"),
                },
                Browser {
                    engine: Engine::Firefox,
                    package: Package::Snap {
                        command: bin.join("firefox"),
                        name: "firefox".to_owned(),
                    },
                },
                Browser {
                    engine: Engine::Firefox,
                    package: Package::Native(bin.join("librewolf")),
                },
            ]
        );
        assert!(detect(&[root.join("empty")], &[]).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_roblox_cookies_count() {
        let result = json!({ "cookies": [
            { "name": SESSION_COOKIE, "domain": ".notroblox.com", "value": "a" },
            { "name": SESSION_COOKIE, "domain": ".roblox.com", "value": "" },
        ]});
        assert_eq!(find_cookie(&result, SESSION_COOKIE), None);
        let result = json!({ "cookies": [
            { "name": "GuestData", "domain": ".roblox.com", "value": "g" },
            { "name": SESSION_COOKIE, "domain": ".roblox.com", "value": "token" },
        ]});
        assert_eq!(
            find_cookie(&result, SESSION_COOKIE).as_deref(),
            Some("token")
        );
    }

    #[test]
    fn reads_firefox_cookies_from_a_locked_write_ahead_log() {
        let root = scratch("sqlite");
        let database = root.join("cookies.sqlite");
        assert_eq!(read_firefox_cookie(&database, SESSION_COOKIE), Ok(None));

        let firefox = rusqlite::Connection::open(&database).unwrap();
        firefox
            .execute_batch(
                "PRAGMA locking_mode = EXCLUSIVE; PRAGMA journal_mode = WAL;
                 CREATE TABLE moz_cookies (name TEXT, value TEXT, host TEXT);",
            )
            .unwrap();
        assert_eq!(read_firefox_cookie(&database, SESSION_COOKIE), Ok(None));
        firefox
            .execute(
                "INSERT INTO moz_cookies VALUES (?1, 'token', '.roblox.com')",
                [SESSION_COOKIE],
            )
            .unwrap();
        assert_eq!(
            read_firefox_cookie(&database, SESSION_COOKIE),
            Ok(Some("token".to_owned()))
        );
        drop(firefox);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn broken_browsers_are_skipped_and_leave_no_profile() {
        let root = scratch("broken");
        let command = root.join("bin/broken");
        executable(&command, "#!/bin/sh\nexit 1\n");
        let browsers = [Engine::Chromium, Engine::Firefox].map(|engine| Browser {
            engine,
            package: Package::Native(command.clone()),
        });
        let paths = test_paths(&root);
        let event = sign_in(&browsers, &paths, SESSION_COOKIE, &AtomicBool::new(false));
        assert!(matches!(event, LoginEvent::Failed(_)));
        assert_eq!(std::fs::read_dir(&paths.data_dir).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Opens every installed browser on the real login page and waits for a
    /// cookie Roblox gives to signed-out visitors.
    /// Run with: cargo test installed_browsers -- --ignored --nocapture
    #[test]
    #[ignore = "opens browser windows and needs a network connection"]
    fn installed_browsers_return_a_roblox_cookie() {
        let root = scratch("live");
        let paths = test_paths(&root);
        let browsers = installed_browsers();
        assert!(!browsers.is_empty());
        for browser in browsers {
            let name = browser.name();
            let started = Instant::now();
            let event = sign_in(
                &[browser],
                &paths,
                "RBXEventTrackerV2",
                &AtomicBool::new(false),
            );
            assert!(matches!(event, LoginEvent::SignedIn(_)), "{name}");
            assert_eq!(std::fs::read_dir(&paths.data_dir).unwrap().count(), 0);
            std::thread::sleep(Duration::from_millis(500));
            let left = std::fs::read_dir("/proc")
                .unwrap()
                .flatten()
                .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
                .filter(|line| String::from_utf8_lossy(line).contains(PROFILE_PREFIX))
                .count();
            assert_eq!(left, 0, "{name} left processes running");
            println!("{name}: {:.1}s", started.elapsed().as_secs_f32());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
