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
        let mut child = media_command("ffmpeg")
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
    let mut clock = Instant::now();
    let mut shown: u32 = 0;
    while !shared.stop.load(Ordering::Relaxed) {
        if shared.paused.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            clock = Instant::now();
            shown = 0;
            continue;
        }
        // ffmpeg writes opaque RGBA, which is already Color32's memory
        // layout, so frames are read straight into the image with no
        // per-pixel conversion.
        let mut pixels = vec![Color32::BLACK; width * height];
        if stdout
            .read_exact(bytemuck::cast_slice_mut(&mut pixels))
            .is_err()
        {
            if !shared.stop.load(Ordering::Relaxed) {
                shared.ended.store(true, Ordering::Relaxed);
            }
            return;
        }
        let luma = average_luma(&pixels);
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

/// Brightness of a frame from a sparse sample of its pixels, 0 to 1.
fn average_luma(pixels: &[Color32]) -> f32 {
    let (sum, count) = pixels
        .iter()
        .step_by(97)
        .fold((0.0f32, 0u32), |(sum, count), pixel| {
            let value =
                0.2126 * pixel.r() as f32 + 0.7152 * pixel.g() as f32 + 0.0722 * pixel.b() as f32;
            (sum + value, count + 1)
        });
    if count == 0 {
        0.0
    } else {
        (sum / count as f32 / 255.0).clamp(0.0, 1.0)
    }
}

fn media_command(name: &str) -> Command {
    #[cfg(windows)]
    if let Some(program) = crate::requirements::media_program(name) {
        return crate::util::console_command(program);
    }
    crate::util::console_command(name)
}

fn probe_height(path: &Path) -> Option<usize> {
    let output = media_command("ffprobe")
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
    media_command("ffmpeg")
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}
