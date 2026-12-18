//! In-game classic look, applied through Sober's documented extension points:
//! the `asset_overlay` folder (files that replace the Roblox APK's assets) and
//! `config.json`. The leaderboard, player list and Esc menu are CoreScripts
//! compiled into the Roblox binary, so they are out of reach here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::Paths;

const CURSOR_DIR: &str = "content/textures/Cursors/KeyboardMouse";
const BUILDER_SANS_FAMILY: &str = "content/fonts/families/BuilderSans.json";
const MAX_USER_FILE: u64 = 64 * 1024 * 1024;

pub use crate::cursor::CursorStyle;

#[derive(Clone, Copy, Debug, Default)]
pub struct ClassicOptions {
    pub cursor: bool,
    pub cursor_style: CursorStyle,
    pub font: bool,
    pub user_files: bool,
}

#[derive(Debug, Default)]
pub struct ApplyReport {
    pub written: usize,
    pub removed: usize,
    pub user_files: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoberSettings {
    pub close_on_leave: bool,
    pub console_ui: bool,
    pub hidpi: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Manifest {
    /// Overlay paths (relative to `asset_overlay`) that this app wrote.
    #[serde(default)]
    files: BTreeSet<String>,
}

/// Sober's own `close_on_leave` value, saved while a shell launch has
/// replaced it. `original: None` means the key was absent.
#[derive(Serialize, Deserialize)]
struct CloseOnLeaveRestore {
    original: Option<bool>,
    applied: bool,
}

pub struct InGame {
    overlay_dir: PathBuf,
    sober_config: PathBuf,
    user_dir: PathBuf,
    manifest_file: PathBuf,
    backup_dir: PathBuf,
    close_restore_file: PathBuf,
}

impl InGame {
    pub fn new(paths: &Paths) -> Self {
        let sober = paths.sober_root();
        let ingame = paths.data_dir.join("ingame");
        Self {
            overlay_dir: sober.join("data/sober/asset_overlay"),
            sober_config: sober.join("config/sober/config.json"),
            user_dir: ingame.join("overlay"),
            manifest_file: ingame.join("overlay-manifest.json"),
            backup_dir: ingame.join("overlay-backup"),
            close_restore_file: ingame.join("close-on-leave-restore.json"),
        }
    }

    pub fn user_dir(&self) -> &Path {
        &self.user_dir
    }

    /// Sober creates its data folder on first start.
    pub fn sober_ready(&self) -> bool {
        self.overlay_dir.parent().is_some_and(|data| data.is_dir())
    }

    pub fn user_file_count(&self) -> usize {
        let mut files = BTreeMap::new();
        collect_user_files(&self.user_dir, &self.user_dir, &mut files, false);
        files.len()
    }

    /// Brings the overlay in line with `options`. Files this app did not
    /// write are backed up before being replaced and restored when the
    /// option that replaced them is turned off.
    pub fn apply(&self, options: ClassicOptions) -> Result<ApplyReport, String> {
        if !self.sober_ready() {
            if !options.cursor && !options.font && !options.user_files {
                return Ok(ApplyReport::default());
            }
            return Err("Sober has not been started yet. Open Sober once, then try again.".into());
        }
        let mut desired: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        if options.cursor {
            // ArrowFarCursor is the everyday pointer; ArrowCursor shows over
            // clickable parts, so it gets the other colour as feedback.
            let normal = crate::cursor::roblox_cursor_png(options.cursor_style)?;
            let hover = crate::cursor::roblox_cursor_png(options.cursor_style.other())?;
            desired.insert(format!("{CURSOR_DIR}/ArrowFarCursor.png"), normal);
            desired.insert(format!("{CURSOR_DIR}/ArrowCursor.png"), hover);
        }
        if options.font {
            desired.insert(
                BUILDER_SANS_FAMILY.to_owned(),
                source_sans_family().into_bytes(),
            );
        }
        let mut report = ApplyReport::default();
        if options.user_files {
            let mut files = BTreeMap::new();
            collect_user_files(&self.user_dir, &self.user_dir, &mut files, true);
            report.user_files = files.len();
            desired.extend(files);
        }

        let mut manifest = self.load_manifest();
        for owned in manifest.files.clone() {
            if desired.contains_key(&owned) {
                continue;
            }
            let target = self.overlay_dir.join(&owned);
            let backup = self.backup_dir.join(&owned);
            if backup.is_file() {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                std::fs::rename(&backup, &target)
                    .or_else(|_| std::fs::copy(&backup, &target).map(|_| ()))
                    .map_err(|error| format!("could not restore {owned}: {error}"))?;
                std::fs::remove_file(&backup).ok();
            } else if target.exists() {
                std::fs::remove_file(&target)
                    .map_err(|error| format!("could not remove {owned}: {error}"))?;
                prune_empty_parents(&target, &self.overlay_dir);
            }
            manifest.files.remove(&owned);
            report.removed += 1;
        }
        self.save_manifest(&manifest)?;

        for (relative, bytes) in &desired {
            let target = self.overlay_dir.join(relative);
            if !manifest.files.contains(relative) && target.is_file() {
                let backup = self.backup_dir.join(relative);
                if !backup.exists() {
                    if let Some(parent) = backup.parent() {
                        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                    }
                    std::fs::copy(&target, &backup)
                        .map_err(|error| format!("could not back up {relative}: {error}"))?;
                }
            }
            if std::fs::read(&target).ok().as_deref() != Some(bytes.as_slice()) {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                std::fs::write(&target, bytes)
                    .map_err(|error| format!("could not write {relative}: {error}"))?;
                report.written += 1;
            }
            manifest.files.insert(relative.clone());
        }
        self.save_manifest(&manifest)?;
        Ok(report)
    }

    fn load_manifest(&self) -> Manifest {
        std::fs::read_to_string(&self.manifest_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save_manifest(&self, manifest: &Manifest) -> Result<(), String> {
        if let Some(parent) = self.manifest_file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let text = serde_json::to_string_pretty(manifest).map_err(|error| error.to_string())?;
        std::fs::write(&self.manifest_file, text).map_err(|error| error.to_string())
    }

    pub fn sober_settings(&self) -> Result<SoberSettings, String> {
        let (_, value) = read_sober_config(&self.sober_config)?;
        let flag = |key: &str, default: bool| {
            value
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(default)
        };
        Ok(SoberSettings {
            // Sober's documented defaults.
            close_on_leave: flag("close_on_leave", true),
            console_ui: flag("use_console_experience", false),
            hidpi: flag("enable_hidpi", false),
        })
    }

    /// Sets Sober's `close_on_leave` for a game the shell is about to start.
    /// Sober's own value is recorded first and put back by
    /// [`Self::restore_close_on_leave`] once that game ends, so starting
    /// Sober by itself keeps the user's choice.
    pub fn apply_close_on_leave_for_launch(&self, value: bool) -> Result<(), String> {
        let (_, config) = read_sober_config(&self.sober_config)?;
        let current = config
            .get("close_on_leave")
            .and_then(serde_json::Value::as_bool);
        let pending = self.load_close_restore();
        if pending.is_none() && current.unwrap_or(true) == value {
            return Ok(());
        }
        // A record left by an earlier launch still holds the user's value.
        let original = pending.map_or(current, |record| record.original);
        self.save_close_restore(&CloseOnLeaveRestore {
            original,
            applied: value,
        })?;
        self.edit_sober_config(|object| {
            object.insert("close_on_leave".to_owned(), serde_json::Value::Bool(value));
        })
    }

    /// Puts back the `close_on_leave` value Sober had before a shell launch.
    /// Returns true when Sober's config was changed.
    pub fn restore_close_on_leave(&self) -> Result<bool, String> {
        let Some(record) = self.load_close_restore() else {
            return Ok(false);
        };
        let result = match read_sober_config(&self.sober_config) {
            Ok((_, config)) => {
                let current = config
                    .get("close_on_leave")
                    .and_then(serde_json::Value::as_bool);
                // Changed in Sober's own settings since the launch: keep it.
                if current != Some(record.applied) || current == record.original {
                    Ok(false)
                } else {
                    self.edit_sober_config(|object| match record.original {
                        Some(value) => {
                            object.insert(
                                "close_on_leave".to_owned(),
                                serde_json::Value::Bool(value),
                            );
                        }
                        None => {
                            object.remove("close_on_leave");
                        }
                    })
                    .map(|()| true)
                }
            }
            // Sober's config is gone; Sober recreates it with its defaults.
            Err(_) if !self.sober_config.exists() => Ok(false),
            Err(error) => Err(error),
        };
        if result.is_ok() {
            std::fs::remove_file(&self.close_restore_file).ok();
        }
        result
    }

    /// The value the shell's "return to shell" toggle showed before it
    /// stopped writing to Sober's config: what Sober's config held then,
    /// read from the backup the first edit left behind. `None` when the
    /// shell never edited Sober's config.
    pub fn close_on_leave_before_shell(&self) -> Option<Option<bool>> {
        let (_, config) = read_sober_config(&self.sober_backup()).ok()?;
        Some(
            config
                .get("close_on_leave")
                .and_then(serde_json::Value::as_bool),
        )
    }

    /// Sets or removes `close_on_leave` in Sober's config outright. Used
    /// once to undo the permanent edit older versions made.
    pub fn reset_close_on_leave(&self, value: Option<bool>) -> Result<(), String> {
        self.edit_sober_config(|object| match value {
            Some(value) => {
                object.insert("close_on_leave".to_owned(), serde_json::Value::Bool(value));
            }
            None => {
                object.remove("close_on_leave");
            }
        })
    }

    fn load_close_restore(&self) -> Option<CloseOnLeaveRestore> {
        std::fs::read_to_string(&self.close_restore_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
    }

    fn save_close_restore(&self, record: &CloseOnLeaveRestore) -> Result<(), String> {
        if let Some(parent) = self.close_restore_file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let text = serde_json::to_string(record).map_err(|error| error.to_string())?;
        std::fs::write(&self.close_restore_file, text)
            .map_err(|error| format!("could not save Sober's close_on_leave: {error}"))
    }

    pub fn set_console_ui(&self, value: bool) -> Result<(), String> {
        self.set_sober_flag("use_console_experience", value)
    }

    pub fn set_hidpi(&self, value: bool) -> Result<(), String> {
        self.set_sober_flag("enable_hidpi", value)
    }

    fn set_sober_flag(&self, key: &str, value: bool) -> Result<(), String> {
        self.edit_sober_config(|object| {
            object.insert(key.to_owned(), serde_json::Value::Bool(value));
        })
    }

    fn sober_backup(&self) -> PathBuf {
        self.sober_config
            .with_extension("json.roblox-2016-xbox.bak")
    }

    fn edit_sober_config(
        &self,
        edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
    ) -> Result<(), String> {
        let (header, mut config) = read_sober_config(&self.sober_config)?;
        let object = config
            .as_object_mut()
            .ok_or("Sober's config.json is not a JSON object")?;
        edit(object);

        let backup = self.sober_backup();
        if !backup.exists() {
            std::fs::copy(&self.sober_config, &backup)
                .map_err(|error| format!("could not back up Sober's config: {error}"))?;
        }
        let mut body = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        let mut serializer = serde_json::Serializer::with_formatter(&mut body, formatter);
        config
            .serialize(&mut serializer)
            .map_err(|error| error.to_string())?;
        let mut text = header;
        text.push_str(&String::from_utf8_lossy(&body));
        text.push('\n');
        let temp = self.sober_config.with_extension("json.tmp");
        std::fs::write(&temp, text).map_err(|error| error.to_string())?;
        std::fs::rename(&temp, &self.sober_config).map_err(|error| error.to_string())
    }
}

/// Sober's config starts with `//` comment lines that plain JSON parsers
/// reject. Returns those lines unchanged plus the parsed body.
fn read_sober_config(path: &Path) -> Result<(String, serde_json::Value), String> {
    let text = std::fs::read_to_string(path).map_err(|_| {
        "Sober's config.json was not found. Open Sober once, then try again.".to_owned()
    })?;
    let mut header = String::new();
    let mut body = String::new();
    let mut in_body = false;
    for line in text.lines() {
        if !in_body && (line.trim().is_empty() || line.trim_start().starts_with("//")) {
            header.push_str(line);
            header.push('\n');
        } else {
            in_body = true;
            body.push_str(line);
            body.push('\n');
        }
    }
    let value = serde_json::from_str(&body)
        .map_err(|error| format!("Sober's config.json could not be read: {error}"))?;
    Ok((header, value))
}

fn collect_user_files(root: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>, read: bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            collect_user_files(root, &path, files, read);
            continue;
        }
        if !metadata.is_file() || metadata.len() > MAX_USER_FILE {
            continue;
        }
        let Some(relative) = relative_key(root, &path) else {
            continue;
        };
        let bytes = if read {
            match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    log::warn!("Skipping overlay file {}: {error}", path.display());
                    continue;
                }
            }
        } else {
            Vec::new()
        };
        files.insert(relative, bytes);
    }
}

fn relative_key(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_owned()),
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

fn prune_empty_parents(path: &Path, stop: &Path) {
    let mut current = path.parent();
    while let Some(dir) = current {
        if dir == stop || !dir.starts_with(stop) {
            break;
        }
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        current = dir.parent();
    }
}

/// Maps every Builder Sans weight onto the Source Sans Pro files that ship
/// inside the Roblox APK, the face the 2016 menus, chat and leaderboard used.
fn source_sans_family() -> String {
    let faces = [
        ("Thin", 100, "SourceSansPro-Light.ttf"),
        ("Light", 300, "SourceSansPro-Light.ttf"),
        ("Regular", 400, "SourceSansPro-Regular.ttf"),
        ("Medium", 500, "SourceSansPro-Regular.ttf"),
        ("Semi Bold", 600, "SourceSansPro-Semibold.ttf"),
        ("Bold", 700, "SourceSansPro-Bold.ttf"),
        ("Extra Bold", 800, "SourceSansPro-Bold.ttf"),
    ];
    let faces: Vec<serde_json::Value> = faces
        .iter()
        .map(|(name, weight, file)| {
            serde_json::json!({
                "name": name,
                "weight": weight,
                "style": "normal",
                "assetId": format!("rbxasset://fonts/{file}"),
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "name": "Builder Sans",
        "faces": faces,
    }))
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_layout(name: &str) -> (PathBuf, InGame) {
        let root =
            std::env::temp_dir().join(format!("rbx2016-ingame-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(root.join("sober/data/sober")).unwrap();
        std::fs::create_dir_all(root.join("sober/config/sober")).unwrap();
        let ingame = InGame {
            overlay_dir: root.join("sober/data/sober/asset_overlay"),
            sober_config: root.join("sober/config/sober/config.json"),
            user_dir: root.join("app/overlay"),
            manifest_file: root.join("app/manifest.json"),
            backup_dir: root.join("app/backup"),
            close_restore_file: root.join("app/close-on-leave-restore.json"),
        };
        (root, ingame)
    }

    #[test]
    fn cursor_style_picks_the_everyday_arrow() {
        let (root, ingame) = temp_layout("cursor");
        let read = |name: &str| {
            let bytes = std::fs::read(ingame.overlay_dir.join(CURSOR_DIR).join(name)).unwrap();
            image::load_from_memory(&bytes).unwrap().to_rgba8()
        };
        let options = ClassicOptions {
            cursor: true,
            ..ClassicOptions::default()
        };
        ingame.apply(options).unwrap();
        assert!(
            read("ArrowFarCursor.png").get_pixel(36, 44)[0] < 60,
            "black"
        );
        assert!(
            read("ArrowCursor.png").get_pixel(36, 44)[0] > 200,
            "white on hover"
        );
        ingame
            .apply(ClassicOptions {
                cursor_style: CursorStyle::White,
                ..options
            })
            .unwrap();
        assert!(read("ArrowFarCursor.png").get_pixel(36, 44)[0] > 200);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn foreign_overlay_files_are_backed_up_and_restored() {
        let (root, ingame) = temp_layout("restore");
        let family = ingame.overlay_dir.join(BUILDER_SANS_FAMILY);
        std::fs::create_dir_all(family.parent().unwrap()).unwrap();
        std::fs::write(&family, b"user font").unwrap();

        let on = ClassicOptions {
            cursor: true,
            font: true,
            ..ClassicOptions::default()
        };
        ingame.apply(on).unwrap();
        assert!(
            std::fs::read_to_string(&family)
                .unwrap()
                .contains("SourceSansPro")
        );
        assert!(
            ingame
                .overlay_dir
                .join(CURSOR_DIR)
                .join("ArrowCursor.png")
                .is_file()
        );

        ingame.apply(ClassicOptions::default()).unwrap();
        assert_eq!(std::fs::read(&family).unwrap(), b"user font");
        assert!(!ingame.overlay_dir.join(CURSOR_DIR).exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn user_files_are_mirrored() {
        let (root, ingame) = temp_layout("user");
        let source = ingame
            .user_dir
            .join("content/textures/Cursors/KeyboardMouse");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("ArrowCursor.png"), b"mine").unwrap();
        let options = ClassicOptions {
            cursor: true,
            user_files: true,
            ..ClassicOptions::default()
        };
        let report = ingame.apply(options).unwrap();
        assert_eq!(report.user_files, 1);
        let target = ingame.overlay_dir.join(CURSOR_DIR).join("ArrowCursor.png");
        assert_eq!(std::fs::read(target).unwrap(), b"mine");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn sober_config_keeps_its_comment_header() {
        let (root, ingame) = temp_layout("config");
        std::fs::write(
            &ingame.sober_config,
            "// !!! STOP !!!\n// keep me\n{\n    \"close_on_leave\": false,\n    \"fflags\": {}\n}\n",
        )
        .unwrap();
        assert!(!ingame.sober_settings().unwrap().console_ui);
        ingame.set_console_ui(true).unwrap();
        let text = std::fs::read_to_string(&ingame.sober_config).unwrap();
        assert!(text.starts_with("// !!! STOP !!!\n// keep me\n{"));
        assert!(text.contains("\"use_console_experience\": true"));
        assert!(ingame.sober_settings().unwrap().console_ui);
        std::fs::remove_dir_all(&root).ok();
    }

    fn close_on_leave(ingame: &InGame) -> Option<bool> {
        let (_, config) = read_sober_config(&ingame.sober_config).unwrap();
        config
            .get("close_on_leave")
            .and_then(serde_json::Value::as_bool)
    }

    #[test]
    fn close_on_leave_is_only_set_for_shell_launches() {
        let (root, ingame) = temp_layout("close-launch");
        std::fs::write(
            &ingame.sober_config,
            "// header\n{\n    \"close_on_leave\": false\n}\n",
        )
        .unwrap();

        ingame.apply_close_on_leave_for_launch(true).unwrap();
        assert_eq!(close_on_leave(&ingame), Some(true));
        // A second launch before the first was restored keeps the original.
        ingame.apply_close_on_leave_for_launch(true).unwrap();
        assert!(ingame.restore_close_on_leave().unwrap());
        assert_eq!(close_on_leave(&ingame), Some(false));
        assert!(!ingame.close_restore_file.exists());
        assert!(!ingame.restore_close_on_leave().unwrap());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn close_on_leave_restores_a_missing_key() {
        let (root, ingame) = temp_layout("close-missing");
        std::fs::write(&ingame.sober_config, "{\n    \"fflags\": {}\n}\n").unwrap();

        // Sober's default already closes on leave: nothing to change.
        ingame.apply_close_on_leave_for_launch(true).unwrap();
        assert!(!ingame.close_restore_file.exists());

        ingame.apply_close_on_leave_for_launch(false).unwrap();
        assert_eq!(close_on_leave(&ingame), Some(false));
        assert!(ingame.restore_close_on_leave().unwrap());
        assert_eq!(close_on_leave(&ingame), None);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn close_on_leave_keeps_a_change_made_in_sober() {
        let (root, ingame) = temp_layout("close-changed");
        std::fs::write(&ingame.sober_config, "{\n    \"fflags\": {}\n}\n").unwrap();

        ingame.apply_close_on_leave_for_launch(false).unwrap();
        // The user turns it on in Sober's settings while the game runs.
        ingame.set_sober_flag("close_on_leave", true).unwrap();
        assert!(!ingame.restore_close_on_leave().unwrap());
        assert_eq!(close_on_leave(&ingame), Some(true));
        assert!(!ingame.close_restore_file.exists());
        std::fs::remove_dir_all(&root).ok();
    }
}
