//! Roblox sign-in through a browser that is already installed.
//!
//! The browser runs with a temporary profile. A background thread waits for
//! the Roblox session cookie, closes the browser and deletes the profile.

use std::io::{PipeReader, PipeWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::config::Paths;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

use platform::{Browser, BrowserProcess, installed_browsers};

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
        platform::create_private_dir(&path)?;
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

impl Drop for Profile {
    fn drop(&mut self) {
        platform::kill_leftovers(&self.path);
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
        if pid
            .parse::<u32>()
            .is_ok_and(|pid| !platform::shell_is_running(pid))
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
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
        let process = browser.start(profile, Some((child_commands, child_replies)))?;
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
            if !platform::wait_readable(&self.replies) {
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
        // Another program started at the same moment can hold a copy of the
        // pipe open on Windows, so a closed window may not end the replies.
        if cfg!(windows) && process.exited() {
            return Outcome::Closed;
        }
        std::thread::sleep(POLL);
    }
}

fn run_firefox(browser: &Browser, profile: &Path, cookie: &str, stop: &AtomicBool) -> Outcome {
    let mut process = match browser.start(profile, None) {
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

    pub(super) fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("roblox-login-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn test_paths(root: &Path) -> Paths {
        let mut paths = Paths::new();
        paths.data_dir = root.join("data");
        paths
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
        let browsers =
            [Engine::Chromium, Engine::Firefox].map(|engine| platform::broken(engine, &root));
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
            // On Windows the job object was empty before the profile went.
            #[cfg(unix)]
            let left = platform::processes_with_profile();
            #[cfg(unix)]
            assert_eq!(left, 0, "{name} left processes running");
            println!("{name}: {:.1}s", started.elapsed().as_secs_f32());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
