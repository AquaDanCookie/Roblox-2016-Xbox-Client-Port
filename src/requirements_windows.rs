//! Finds the programs the shell uses on Windows and says how to get them.

use std::path::{Path, PathBuf};

use crate::launch::DOWNLOAD_URL;
use crate::windows;

const INSTALL_FFMPEG: &str = "winget install --id Gyan.FFmpeg -e";
const INSTALL_BROWSER: &str = "winget install --id Mozilla.Firefox -e";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub name: &'static str,
    pub needed_for: &'static str,
    pub install: String,
}

fn find_in(directories: &[PathBuf], name: &str) -> Option<PathBuf> {
    directories
        .iter()
        // An empty or relative entry would mean the current folder.
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(name))
        .find(|path| path.is_file())
}

/// Looks next to the app first, then on PATH. winget's own link folder comes
/// last because an app that is already running keeps its old PATH.
pub fn media_program(name: &str) -> Option<PathBuf> {
    let mut directories: Vec<PathBuf> = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .into_iter()
        .collect();
    if let Some(path) = std::env::var_os("PATH") {
        directories.extend(std::env::split_paths(&path));
    }
    if let Some(local) = windows::env_dir("LOCALAPPDATA") {
        directories.push(local.join(r"Microsoft\WinGet\Links"));
    }
    find_in(&directories, &format!("{name}.exe"))
}

/// Programs the shell runs without, but with a feature turned off.
pub fn missing_programs(game_runtime_installed: bool) -> Vec<Missing> {
    let mut missing = Vec::new();
    if !crate::login_window::browser_available() {
        missing.push(Missing {
            name: "Web browser",
            needed_for: "signing in",
            install: INSTALL_BROWSER.to_owned(),
        });
    }
    if !game_runtime_installed {
        missing.push(Missing {
            name: "Roblox",
            needed_for: "playing games",
            install: DOWNLOAD_URL.to_owned(),
        });
    }
    if media_program("ffmpeg").is_none() {
        missing.push(Missing {
            name: "ffmpeg",
            needed_for: "menu background video",
            install: INSTALL_FFMPEG.to_owned(),
        });
    }
    missing
}

pub fn browser_help() -> String {
    format!(
        "Signing in needs Edge, Chrome, Brave, Firefox or a similar browser. To install one: {INSTALL_BROWSER}"
    )
}

pub fn runtime_help() -> String {
    format!("Roblox is not installed. Get it from {DOWNLOAD_URL}")
}

pub fn ffmpeg_help() -> String {
    format!(
        "ffmpeg is not installed, so the generated background is in use. To install it: {INSTALL_FFMPEG}, then restart this app."
    )
}

/// `--check`. Nothing listed here stops the window from opening.
pub fn print_check(game_runtime_installed: bool) -> i32 {
    let missing = missing_programs(game_runtime_installed);
    if missing.is_empty() {
        println!("Everything the shell needs is installed.");
    }
    for item in missing {
        println!(
            "Missing: {} ({})\n  {}",
            item.name, item.needed_for, item.install
        );
    }
    0
}

/// Explains why the window could not open or stay open. Started from
/// Explorer there is no terminal to read, so this also opens a dialog.
pub fn report_fatal(error: &str, log_file: &Path) {
    let message = format!(
        "Roblox 2016 Xbox had to close.\n\n{error}\n\nLog: {}",
        log_file.display()
    );
    log::error!("{message}");
    if !windows::stderr_is_visible() {
        windows::message_box(&message, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_only_taken_from_absolute_folders() {
        let root = std::env::temp_dir().join(format!("roblox-find-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("ffmpeg.exe"), "").unwrap();
        assert_eq!(
            find_in(&[PathBuf::from("."), PathBuf::new()], "Cargo.toml"),
            None
        );
        assert_eq!(
            find_in(std::slice::from_ref(&root), "ffmpeg.exe"),
            Some(root.join("ffmpeg.exe"))
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_missing_player_names_the_download_page() {
        let missing = missing_programs(false);
        let player = missing.iter().find(|item| item.name == "Roblox").unwrap();
        assert_eq!(player.install, DOWNLOAD_URL);
        assert!(
            missing_programs(true)
                .iter()
                .all(|item| item.name != "Roblox")
        );
    }
}
