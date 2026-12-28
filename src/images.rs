use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, SystemTime};

use egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use reqwest::Client;
use tokio::runtime::Handle;

const USER_AGENT: &str = if cfg!(windows) {
    "rbx2016/0.1 (Windows; local fan build)"
} else {
    "rbx2016/0.1 (Linux; Wayland; local fan build)"
};

/// GPU memory kept for thumbnails before the least recently drawn ones are
/// dropped. A full games page needs well under half of this.
const TEXTURE_BUDGET_BYTES: usize = 320 * 1024 * 1024;
/// Textures drawn within this many frames are never evicted.
const KEEP_RECENT_FRAMES: u64 = 120;
/// Disk cache limits, enforced once per start in the background.
const DISK_BUDGET_BYTES: u64 = 256 * 1024 * 1024;
const DISK_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

struct Entry {
    texture: TextureHandle,
    bytes: usize,
    last_used: Cell<u64>,
}

pub struct ImageCache {
    entries: HashMap<String, Entry>,
    texture_bytes: usize,
    frame: u64,
    wanted: RefCell<HashSet<String>>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    tx: Sender<ImageEvent>,
    rx: Receiver<ImageEvent>,
    runtime: Handle,
    client: Client,
    dir: PathBuf,
}

enum ImageEvent {
    Loaded { url: String, image: ColorImage },
    Failed { url: String, error: String },
}

impl ImageCache {
    pub fn new(runtime: Handle, dir: PathBuf) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .build()
            .unwrap_or_default();
        let prune_dir = dir.clone();
        runtime.spawn_blocking(move || prune_disk_cache(&prune_dir));
        Self {
            entries: HashMap::new(),
            texture_bytes: 0,
            frame: 0,
            wanted: RefCell::new(HashSet::new()),
            pending: HashSet::new(),
            failed: HashSet::new(),
            tx,
            rx,
            runtime,
            client,
            dir,
        }
    }

    pub fn ensure(&mut self, url: &str) {
        if url.is_empty()
            || self.entries.contains_key(url)
            || self.pending.contains(url)
            || self.failed.contains(url)
        {
            return;
        }
        self.pending.insert(url.to_owned());

        let url = url.to_owned();
        let tx = self.tx.clone();
        let client = self.client.clone();
        let dir = self.dir.clone();
        self.runtime.spawn(async move {
            let path = dir.join(format!("{:016x}.img", fnv1a(url.as_bytes())));
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => {
                    // Mark as recently used for the disk pruning order.
                    let _ = std::fs::File::options()
                        .write(true)
                        .open(&path)
                        .and_then(|file| file.set_modified(SystemTime::now()));
                    bytes
                }
                Err(_) => match download(&client, &url).await {
                    Ok(bytes) => {
                        if let Some(parent) = path.parent()
                            && let Err(error) = std::fs::create_dir_all(parent)
                        {
                            log::warn!("Could not create thumbnail cache: {error}");
                        }
                        if let Err(error) = std::fs::write(&path, &bytes) {
                            log::warn!("Could not write thumbnail cache: {error}");
                        }
                        bytes
                    }
                    Err(error) => {
                        let _ = tx.send(ImageEvent::Failed { url, error });
                        return;
                    }
                },
            };

            match tokio::task::spawn_blocking(move || decode(&bytes)).await {
                Ok(Ok(image)) => {
                    let _ = tx.send(ImageEvent::Loaded { url, image });
                }
                Ok(Err(error)) => {
                    let _ = std::fs::remove_file(&path);
                    let _ = tx.send(ImageEvent::Failed { url, error });
                }
                Err(error) => {
                    let _ = tx.send(ImageEvent::Failed {
                        url,
                        error: error.to_string(),
                    });
                }
            }
        });
    }

    pub fn poll(&mut self, ctx: &Context) {
        self.frame += 1;
        let wanted = std::mem::take(self.wanted.get_mut());
        for url in wanted {
            self.ensure(&url);
        }
        while let Ok(event) = self.rx.try_recv() {
            match event {
                ImageEvent::Loaded { url, image } => {
                    self.pending.remove(&url);
                    let bytes = image.pixels.len() * 4;
                    let texture =
                        ctx.load_texture(format!("thumbnail:{url}"), image, TextureOptions::LINEAR);
                    let entry = Entry {
                        texture,
                        bytes,
                        last_used: Cell::new(self.frame),
                    };
                    self.texture_bytes += bytes;
                    if let Some(old) = self.entries.insert(url, entry) {
                        self.texture_bytes -= old.bytes;
                    }
                    ctx.request_repaint();
                }
                ImageEvent::Failed { url, error } => {
                    self.pending.remove(&url);
                    self.failed.insert(url.clone());
                    log::warn!("Thumbnail failed ({}): {error}", short_url(&url));
                }
            }
        }
        self.evict();
    }

    pub fn get(&self, url: &str) -> Option<&TextureHandle> {
        let Some(entry) = self.entries.get(url) else {
            // Requested again next poll, which covers evicted textures at
            // call sites that never call ensure() themselves.
            let mut wanted = self.wanted.borrow_mut();
            if !url.is_empty() && !wanted.contains(url) {
                wanted.insert(url.to_owned());
            }
            return None;
        };
        entry.last_used.set(self.frame);
        Some(&entry.texture)
    }

    /// Drop the least recently drawn textures once over budget. Anything
    /// drawn in the last couple of seconds stays, so nothing on screen
    /// flickers; a dropped thumbnail reloads from the disk cache.
    fn evict(&mut self) {
        if self.texture_bytes <= TEXTURE_BUDGET_BYTES {
            return;
        }
        let mut stale: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter(|(_, entry)| self.frame - entry.last_used.get() > KEEP_RECENT_FRAMES)
            .map(|(url, entry)| (entry.last_used.get(), url.clone()))
            .collect();
        stale.sort_unstable();
        for (_, url) in stale {
            if self.texture_bytes <= TEXTURE_BUDGET_BYTES * 3 / 4 {
                break;
            }
            if let Some(entry) = self.entries.remove(&url) {
                self.texture_bytes -= entry.bytes;
            }
        }
    }
}

/// Remove thumbnails unused for a month, then the oldest ones until the
/// folder fits the budget. Avatar renders get a new URL on every outfit
/// change, so without this the folder only grows.
fn prune_disk_cache(dir: &Path) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("img") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified = meta.modified().unwrap_or(now);
        if now.duration_since(modified).unwrap_or_default() > DISK_MAX_AGE {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        files.push((modified, meta.len(), path));
    }
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    if total <= DISK_BUDGET_BYTES {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    for (_, len, path) in files {
        if total <= DISK_BUDGET_BYTES * 3 / 4 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

async fn download(client: &Client, url: &str) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|error| error.to_string())
}

fn decode(bytes: &[u8]) -> Result<ColorImage, String> {
    let image = image::load_from_memory(bytes).map_err(|error| error.to_string())?;
    let rgba = image.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let pixels = rgba
        .pixels()
        .map(|pixel| Color32::from_rgba_unmultiplied(pixel[0], pixel[1], pixel[2], pixel[3]))
        .collect();
    Ok(ColorImage::new(size, pixels))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn short_url(url: &str) -> &str {
    url.split('/').next_back().unwrap_or(url)
}
