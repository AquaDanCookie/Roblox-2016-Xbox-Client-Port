use std::collections::HashMap;
#[cfg(unix)]
use std::io::Write;
use std::path::Path;

use secrecy::SecretString;

use crate::config::Paths;
use crate::models::{AuthenticatedUser, Friend, Load, Presence};

const KEYRING_SERVICE: &str = "roblox-2016-xbox";
const KEYRING_USER: &str = "session";
const KEYRING_NAME: &str = if cfg!(windows) {
    "Windows Credential Manager"
} else {
    "Secret Service"
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthState {
    SignedOut,
    Checking,
    SigningIn,
    SignedIn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStorage {
    Keyring,
    File,
    None,
}

impl SessionStorage {
    pub fn label(self) -> &'static str {
        match self {
            SessionStorage::Keyring => KEYRING_NAME,
            SessionStorage::File => "Protected file",
            SessionStorage::None => "This session only",
        }
    }
}

pub struct Session {
    pub token: SecretString,
    pub user: AuthenticatedUser,
    pub storage: SessionStorage,
    pub headshots: HashMap<u64, String>,
    pub avatar: Option<String>,
    pub friends: Load<Vec<Friend>>,
    pub presence: HashMap<u64, Presence>,
    pub robux: Load<u64>,
}

pub struct LoadedSession {
    pub token: String,
}

#[derive(Clone)]
pub struct SessionStore {
    paths: Paths,
}

impl SessionStore {
    pub fn new(paths: Paths) -> Self {
        Self { paths }
    }

    pub fn load(&self) -> Result<Option<LoadedSession>, String> {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
            match read_entry(&entry) {
                Ok(token) if !token.trim().is_empty() => {
                    return Ok(Some(LoadedSession {
                        token: token.trim().to_owned(),
                    }));
                }
                Ok(_) => {}
                Err(error) => log::debug!("{KEYRING_NAME} session lookup: {error}"),
            }
        }

        let path = self.paths.data_dir.join("session");
        match read_private(&path) {
            Ok(token) if !token.trim().is_empty() => {
                log::warn!("Using the fallback session file at {}", path.display());
                Ok(Some(LoadedSession {
                    token: token.trim().to_owned(),
                }))
            }
            Ok(_) => Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("could not read the session file: {error}")),
        }
    }

    pub fn save(&self, token: &str) -> SessionStorage {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
            && write_entry(&entry, token).is_ok()
        {
            // Drop a token left in the fallback file by an earlier session.
            let _ = std::fs::remove_file(self.paths.data_dir.join("session"));
            return SessionStorage::Keyring;
        }

        log::warn!("{KEYRING_NAME} is unavailable; using a protected session file.");
        // An older session left in the keyring would be read first next time.
        #[cfg(windows)]
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
            let _ = entry.delete_credential();
        }
        match write_private(&self.paths.data_dir.join("session"), token) {
            Ok(()) => SessionStorage::File,
            Err(error) => {
                log::warn!("Could not write the fallback session file: {error}");
                SessionStorage::None
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
            && let Err(error) = entry.delete_credential()
        {
            log::debug!("{KEYRING_NAME} session delete: {error}");
        }
        let _ = std::fs::remove_file(self.paths.data_dir.join("session"));
    }
}

#[cfg(unix)]
pub fn read_sober_token(paths: &Paths) -> Result<String, String> {
    let path = paths.sober_cookie_file();
    let metadata = std::fs::metadata(&path)
        .map_err(|_| "No Sober session found. Sign in to Sober first.".to_owned())?;
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            log::warn!(
                "Sober cookie file is readable by other users: {}",
                path.display()
            );
        }
    }
    let raw = std::fs::read_to_string(&path)
        .map_err(|error| format!("Could not read the Sober session: {error}"))?;
    for part in raw.split(';') {
        let part = part.trim();
        if let Some(token) = part.strip_prefix(".ROBLOSECURITY=")
            && !token.is_empty()
        {
            return Ok(token.to_owned());
        }
    }
    Err("Sober is installed but not signed in.".to_owned())
}

#[cfg(unix)]
fn read_entry(entry: &keyring::Entry) -> keyring::Result<String> {
    entry.get_password()
}

#[cfg(unix)]
fn write_entry(entry: &keyring::Entry, token: &str) -> keyring::Result<()> {
    entry.set_password(token)
}

/// Credential Manager holds 2560 bytes. Passwords are stored as UTF-16, which
/// leaves 1280 characters, too few for some sessions. Bytes fit twice that.
#[cfg(windows)]
fn write_entry(entry: &keyring::Entry, token: &str) -> keyring::Result<()> {
    entry.set_secret(token.as_bytes())
}

#[cfg(windows)]
fn read_entry(entry: &keyring::Entry) -> keyring::Result<String> {
    let secret = entry.get_secret()?;
    Ok(String::from_utf8_lossy(&secret).into_owned())
}

#[cfg(unix)]
fn read_private(path: &Path) -> std::io::Result<String> {
    std::fs::read_to_string(path)
}

/// Encrypted for this Windows account, inside its own AppData folder.
#[cfg(windows)]
fn read_private(path: &Path) -> std::io::Result<String> {
    let token = crate::windows::unprotect(&std::fs::read(path)?)?;
    String::from_utf8(token).map_err(std::io::Error::other)
}

#[cfg(windows)]
fn write_private(path: &Path, value: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, crate::windows::protect(value.as_bytes())?)
}

#[cfg(unix)]
fn write_private(path: &Path, value: &str) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // `mode` only applies to new files; tighten an existing one before the
    // token is written into it.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(value.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn long_sessions_fit_and_longer_ones_go_to_an_encrypted_file() {
        let entry = keyring::Entry::new("roblox-2016-xbox-test", "session").unwrap();
        let long = "t".repeat(2500);
        write_entry(&entry, &long).unwrap();
        assert_eq!(read_entry(&entry).unwrap(), long);
        entry.delete_credential().unwrap();
        assert!(write_entry(&entry, &"t".repeat(2561)).is_err());

        let path = std::env::temp_dir().join(format!("roblox-session-{}", std::process::id()));
        write_private(&path, "not a real session").unwrap();
        assert_ne!(std::fs::read(&path).unwrap(), b"not a real session");
        assert_eq!(read_private(&path).unwrap(), "not a real session");
        std::fs::remove_file(path).unwrap();
    }
}
