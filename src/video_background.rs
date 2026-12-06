use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};

const FPS: u32 = 30;
/// Decoding above this costs CPU without visible gain on common screens;
/// 1440p keeps 2560x1440 displays sharp.
const MAX_HEIGHT: usize = 1440;

struct Shared {
    latest: Mutex<Option<(ColorImage, f32)>>,
    paused: AtomicBool,
    stop: AtomicBool,
    ended: AtomicBool,
}

pub struct VideoBackground {
    shared: Arc<Shared>,
    child: Child,
    texture: Option<TextureHandle>,
    path: PathBuf,
    luma: f32,
}

impl VideoBackground {
    pub fn start(path: &Path) -> Result<Self, String> {
        // Decode at the clip's own resolution (16:9 crop, capped at 1440p);
        // the GPU scales the texture, so upscaling on the CPU only costs time.
        let height = probe_height(path)
            .unwrap_or(MAX_HEIGHT)
            .clamp(144, MAX_HEIGHT)
            & !1;
        let width = (height * 16 / 9) & !1;
        let filter = format!(
            "scale={width}:{height}:force_original_aspect_ratio=increase:flags=fast_bilinear,crop={width}:{height}"
        );
        let mut child = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                // GPU decoding when the system has it (halves the CPU cost of
                // the 4K clip); ffmpeg falls back to software otherwise.
                "-hwaccel",
                "auto",
                "-stream_loop",
                "-1",
                "-i",
            ])
            .arg(path)
            .args(["-an", "-vf", &filter, "-r", &FPS.to_string()])
            .args(["-pix_fmt", "rgba", "-f", "rawvideo", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Could not start ffmpeg: {error}"))?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ffmpeg did not expose its output stream".to_owned())?;
        let shared = Arc::new(Shared {
            latest: Mutex::new(None),
            paused: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        });
        let reader_shared = shared.clone();
        std::thread::spawn(move || read_frames(stdout, width, height, &reader_shared));

        Ok(Self {
            shared,
            child,
            texture: None,
            path: path.to_path_buf(),
            luma: 0.0,
        })
    }

    pub fn poll(&mut self, ctx: &Context) -> Option<TextureHandle> {
        let latest = self
            .shared
            .latest
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some((image, luma)) = latest {
            self.luma = luma;
            match &mut self.texture {
                Some(texture) => texture.set(image, TextureOptions::LINEAR),
                None => {
                    self.texture = Some(ctx.load_texture(
                        "menu-background-video",
                        image,
                        TextureOptions::LINEAR,
                    ));
                }
            }
        }
        self.texture.clone()
    }

    /// Stop reading frames. ffmpeg blocks on the full pipe, so a paused
    /// video costs no CPU and resumes where it stopped.
    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn has_frame(&self) -> bool {
        self.texture.is_some()
    }

    pub fn luma(&self) -> f32 {
        self.luma
    }

    pub fn ended(&self) -> bool {
        self.shared.ended.load(Ordering::Relaxed)
    }
}

impl Drop for VideoBackground {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Paces playback on its own clock and keeps only the newest frame, so a UI
/// that repaints slowly drops frames instead of slowing the video down.
fn read_frames(mut stdout: impl Read, width: usize, height: usize, shared: &Shared) {
    let frame_time = Duration::from_secs(1) / FPS;
    let mut frame = vec![0u8; width * height * 4];
    let mut clock = Instant::now();
    let mut shown: u32 = 0;
    while !shared.stop.load(Ordering::Relaxed) {
        if shared.paused.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            clock = Instant::now();
            shown = 0;
            continue;
        }
        if stdout.read_exact(&mut frame).is_err() {
            if !shared.stop.load(Ordering::Relaxed) {
                shared.ended.store(true, Ordering::Relaxed);
            }
            return;
        }

        let mut sum = 0.0f32;
        let mut count = 0.0f32;
        let mut pixels = Vec::with_capacity(width * height);
        for (index, pixel) in frame.as_chunks::<4>().0.iter().enumerate() {
            if index % 64 == 0 {
                sum +=
                    0.2126 * pixel[0] as f32 + 0.7152 * pixel[1] as f32 + 0.0722 * pixel[2] as f32;
                count += 1.0;
            }
            pixels.push(Color32::from_rgb(pixel[0], pixel[1], pixel[2]));
        }
        let luma = if count > 0.0 {
            (sum / count / 255.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let Ok(mut slot) = shared.latest.lock() {
            *slot = Some((ColorImage::new([width, height], pixels), luma));
        }

        shown += 1;
        let due = clock + frame_time * shown;
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        } else if now - due > Duration::from_millis(500) {
            // Fell far behind (suspend, heavy load): restart the clock rather
            // than racing through the backlog.
            clock = now;
            shown = 0;
        }
    }
}

fn probe_height(path: &Path) -> Option<usize> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=height",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()
}

pub fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}
