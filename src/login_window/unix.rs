//! Browsers installed as system packages, Snaps and Flatpaks.

use std::io::{PipeReader, PipeWriter};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{Engine, LOGIN_URL};
use crate::config::Paths;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Package {
    Native(PathBuf),
    Snap { command: PathBuf, name: String },
    Flatpak(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Browser {
    pub(super) engine: Engine,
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
    pub(super) fn name(&self) -> String {
        match &self.package {
            Package::Native(path) => path.display().to_string(),
            Package::Snap { name, .. } => format!("{name} (Snap)"),
            Package::Flatpak(id) => format!("{id} (Flatpak)"),
        }
    }

    /// Snaps cannot read hidden folders in the home directory, so their
    /// profile goes into the folder the Snap owns.
    pub(super) fn profile_root(&self, paths: &Paths) -> PathBuf {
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

    /// Chromium gets the read and write ends of its DevTools pipes.
    pub(super) fn start(
        &self,
        profile: &Path,
        pipes: Option<(PipeReader, PipeWriter)>,
    ) -> std::io::Result<BrowserProcess> {
        spawn(
            self.command(profile),
            pipes
                .as_ref()
                .map(|(commands, replies)| (commands.as_raw_fd(), replies.as_raw_fd())),
        )
    }
}

pub(super) fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

pub(super) fn shell_is_running(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

/// Waits up to 100 ms for data or for the other end to close.
pub(super) fn wait_readable(pipe: &PipeReader) -> bool {
    let mut poll = libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `poll` is one valid pollfd that outlives the call.
    unsafe { libc::poll(&mut poll, 1, 100) > 0 }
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

pub(super) fn installed_browsers() -> Vec<Browser> {
    let mut search = crate::requirements::search_path();
    search.push(PathBuf::from("/snap/bin"));
    detect(&search, &flatpak_roots())
}

/// Flatpak starts Chromium's sandbox helper outside the browser's process
/// group and can leave it running. Only processes given this profile match.
pub(super) fn kill_leftovers(profile: &Path) {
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

pub(super) struct BrowserProcess(Child);

impl BrowserProcess {
    pub(super) fn exited(&mut self) -> bool {
        !matches!(self.0.try_wait(), Ok(None))
    }

    pub(super) fn wait(&mut self, limit: Duration) -> bool {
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

#[cfg(test)]
fn executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A browser that exits right away.
#[cfg(test)]
pub(super) fn broken(engine: Engine, root: &Path) -> Browser {
    let command = root.join("bin/broken");
    executable(&command, "#!/bin/sh\nexit 1\n");
    Browser {
        engine,
        package: Package::Native(command),
    }
}

#[cfg(test)]
pub(super) fn processes_with_profile() -> usize {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
        .filter(|line| String::from_utf8_lossy(line).contains(super::PROFILE_PREFIX))
        .count()
}

#[cfg(test)]
mod tests {
    use super::super::tests::scratch;
    use super::*;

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
}
