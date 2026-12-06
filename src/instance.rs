use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use fs2::FileExt;

pub struct InstanceGuard {
    file: Option<File>,
}

impl InstanceGuard {
    /// Returns `None` when another shell already holds the lock. The kernel
    /// drops an advisory lock when its process exits, so a crash never leaves
    /// a stale lock behind, and helper processes such as the sign-in window
    /// never take it.
    pub fn acquire(state_dir: &Path) -> Option<Self> {
        if let Err(error) = fs::create_dir_all(state_dir) {
            log::warn!(
                "Could not create the state directory {}: {error}",
                state_dir.display()
            );
            return Some(Self { file: None });
        }

        let path = state_dir.join("instance.lock");
        let mut file = match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) => {
                log::warn!("Could not open {}: {error}", path.display());
                return Some(Self { file: None });
            }
        };

        if file.try_lock_exclusive().is_err() {
            return None;
        }

        let _ = file.set_len(0);
        let _ = file.seek(SeekFrom::Start(0));
        let _ = writeln!(file, "{}", std::process::id());
        let _ = file.sync_all();
        Some(Self { file: Some(file) })
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Some(file) = &self.file {
            let _ = file.unlock();
        }
    }
}
