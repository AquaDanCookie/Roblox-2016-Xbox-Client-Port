use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use rodio::mixer::Mixer;
use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source,
};

use crate::config::{Config, Paths};

#[derive(Clone, Copy, Debug)]
pub enum Sfx {
    Navigate,
    Select,
    Back,
    Toggle,
    Launch,
    Notice,
    Slide,
    SlideOut,
}

impl Sfx {
    pub fn name(self) -> &'static str {
        match self {
            Self::Navigate => "navigate",
            Self::Select => "select",
            Self::Back => "back",
            Self::Toggle => "toggle",
            Self::Launch => "launch",
            Self::Notice => "notice",
            Self::Slide => "slide",
            Self::SlideOut => "slide_out",
        }
    }

    fn embedded(self) -> &'static [u8] {
        match self {
            Self::Navigate => include_bytes!("../assets/sounds/navigate.wav"),
            Self::Select => include_bytes!("../assets/sounds/select.wav"),
            Self::Back => include_bytes!("../assets/sounds/back.wav"),
            Self::Toggle => include_bytes!("../assets/sounds/toggle.wav"),
            Self::Launch => include_bytes!("../assets/sounds/launch.wav"),
            Self::Notice => include_bytes!("../assets/sounds/notice.wav"),
            Self::Slide => include_bytes!("../assets/sounds/launch.wav"),
            Self::SlideOut => include_bytes!("../assets/sounds/back.wav"),
        }
    }

    /// The 2016 shell mixed navigation ticks well below the confirm sounds.
    /// Keeping the source files untouched but balancing them here stops the
    /// click track from overpowering the menu music.
    fn gain(self) -> f32 {
        match self {
            Self::Navigate => 0.22,
            Self::Select => 0.42,
            Self::Back => 0.38,
            Self::Toggle => 0.40,
            Self::Launch => 0.52,
            Self::Notice => 0.28,
            Self::Slide => 0.45,
            Self::SlideOut => 0.45,
        }
    }
}

pub enum MusicStatus {
    NotInstalled,
    Loading,
    Playing,
    Muted,
    Unavailable(String),
    Disabled,
}

/// Decoded menu music ready to loop. `samples[loop_start..loop_end]` repeats
/// forever after one pass through `samples[..loop_end]`.
struct LoopTrack {
    samples: Arc<Vec<f32>>,
    loop_start: usize,
    loop_end: usize,
    channels: ChannelCount,
    sample_rate: SampleRate,
}

/// Volume target shared with the audio thread. The UI only sets where the
/// level should go and how fast; the source ramps every sample, so fades stay
/// smooth even when the window redraws a few times a second.
struct GainControl {
    target: AtomicU32,
    time_constant: AtomicU32,
}

impl GainControl {
    fn new() -> Self {
        Self {
            target: AtomicU32::new(0.0f32.to_bits()),
            time_constant: AtomicU32::new(0.05f32.to_bits()),
        }
    }

    fn set(&self, target: f32, time_constant: f32) {
        self.time_constant
            .store(time_constant.max(0.001).to_bits(), Ordering::Relaxed);
        self.target.store(target.to_bits(), Ordering::Relaxed);
    }
}

/// A gapless in-memory loop. The decoder is not involved at the loop point.
struct LoopSource {
    samples: Arc<Vec<f32>>,
    loop_start: usize,
    loop_end: usize,
    channels: ChannelCount,
    sample_rate: SampleRate,
    position: usize,
    control: Arc<GainControl>,
    gain: f32,
    coefficient: f32,
    coefficient_for: u32,
}

impl LoopSource {
    fn new(track: &LoopTrack, control: Arc<GainControl>) -> Self {
        Self {
            samples: track.samples.clone(),
            loop_start: track.loop_start,
            loop_end: track.loop_end,
            channels: track.channels,
            sample_rate: track.sample_rate,
            position: 0,
            control,
            gain: 0.0,
            coefficient: 1.0,
            coefficient_for: u32::MAX,
        }
    }

    /// One-pole step toward the shared target, once per frame so both
    /// channels get the same gain.
    fn step_gain(&mut self) {
        let bits = self.control.time_constant.load(Ordering::Relaxed);
        if bits != self.coefficient_for {
            let seconds = f32::from_bits(bits);
            self.coefficient = 1.0 - (-1.0 / (seconds * self.sample_rate.get() as f32)).exp();
            self.coefficient_for = bits;
        }
        let target = f32::from_bits(self.control.target.load(Ordering::Relaxed));
        self.gain += (target - self.gain) * self.coefficient;
    }
}

impl Iterator for LoopSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.position >= self.loop_end {
            self.position = self.loop_start;
        }
        if self.position % self.channels.get() as usize == 0 {
            self.step_gain();
        }
        let sample = *self.samples.get(self.position)?;
        self.position += 1;
        Some(sample * self.gain)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, None)
    }
}

impl Source for LoopSource {
    // This source never ends, so it has no finite span. Returning a span here
    // makes rodio split the stream into blocks and rebuild the resampler at
    // every boundary.
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

pub struct Music {
    _device: Option<MixerDeviceSink>,
    player: Option<Player>,
    pending: Option<Receiver<Result<LoopTrack, String>>>,
    sfx_mixer: Option<Mixer>,
    active_sfx: Vec<(Instant, Player)>,
    sfx_cache: HashMap<&'static str, Option<SfxClip>>,
    path: Option<PathBuf>,
    status: MusicStatus,
    muted: bool,
    level: f32,
    launching: bool,
    ducked: bool,
    focus_muted: bool,
    game_running: bool,
    control: Arc<GainControl>,
    /// Last target handed to the audio thread and the state it came from.
    sent: Option<(f32, GainState)>,
}

/// The inputs that decide the music level, kept to pick a fade speed when
/// one of them changes.
#[derive(Clone, Copy, PartialEq)]
struct GainState {
    level_bits: u32,
    silent: bool,
    ducked: bool,
    focus_muted: bool,
}

/// A decoded sound effect with its tail faded, ready to play many times.
#[derive(Clone)]
struct SfxClip {
    samples: Arc<Vec<f32>>,
    channels: ChannelCount,
    sample_rate: SampleRate,
}

impl Music {
    pub fn new(paths: &Paths, config: &Config, no_audio: bool) -> Self {
        let mut music = Self::without_audio(paths.music_file(), MusicStatus::Disabled);
        music.muted = config.muted;
        music.level = effective_volume(config);
        if no_audio {
            return music;
        }

        let mut device = match DeviceSinkBuilder::open_default_sink() {
            Ok(device) => device,
            Err(error) => {
                music.status = MusicStatus::Unavailable(error.to_string());
                return music;
            }
        };
        device.log_on_drop(false);
        music.sfx_mixer = Some(device.mixer().clone());
        music._device = Some(device);

        let Some(path) = music.path.clone() else {
            music.status = MusicStatus::NotInstalled;
            return music;
        };

        // Decoding a few minutes of audio takes long enough to stall the first
        // frames, so it runs off the UI thread and update() picks it up.
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(decode_loop_track(&path));
        });
        music.pending = Some(rx);
        music.status = MusicStatus::Loading;
        music
    }

    fn without_audio(path: Option<PathBuf>, status: MusicStatus) -> Self {
        Self {
            _device: None,
            player: None,
            pending: None,
            sfx_mixer: None,
            active_sfx: Vec::new(),
            sfx_cache: HashMap::new(),
            path,
            status,
            muted: false,
            level: 0.0,
            launching: false,
            ducked: false,
            focus_muted: false,
            game_running: false,
            control: Arc::new(GainControl::new()),
            sent: None,
        }
    }

    pub fn reload(&mut self, paths: &Paths, config: &Config) {
        let game_running = self.game_running;
        let focus_muted = self.focus_muted;
        let no_audio = matches!(self.status, MusicStatus::Disabled);
        // Release the old player and device before opening new ones so two
        // copies of the theme never play at once.
        *self = Self::without_audio(None, MusicStatus::Disabled);
        *self = Self::new(paths, config, no_audio);
        self.game_running = game_running;
        self.focus_muted = focus_muted;
    }

    fn start_playback(&mut self, track: LoopTrack) {
        let Some(device) = &self._device else {
            return;
        };
        // The source starts silent and ramps to the first target it reads.
        self.control.set(0.0, 0.05);
        self.sent = None;
        let (player, queue) = Player::new();
        player.append(LoopSource::new(&track, self.control.clone()));
        device.mixer().add(queue);
        self.player = Some(player);
        self.status = if self.muted {
            MusicStatus::Muted
        } else {
            MusicStatus::Playing
        };
        self.apply_volume();
    }

    fn poll_pending(&mut self) {
        let Some(pending) = &self.pending else {
            return;
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("music decoder stopped".to_owned()),
        };
        self.pending = None;
        match result {
            Ok(track) => self.start_playback(track),
            Err(error) => {
                log::warn!("menu music unavailable: {error}");
                self.status = MusicStatus::Unavailable(error);
            }
        }
    }

    pub fn set_levels(&mut self, config: &Config) {
        self.level = effective_volume(config);
        self.muted = config.muted;
        if matches!(self.status, MusicStatus::Playing | MusicStatus::Muted) {
            self.status = if config.muted {
                MusicStatus::Muted
            } else {
                MusicStatus::Playing
            };
        }
        self.apply_volume();
    }

    pub fn set_focus_muted(&mut self, muted: bool) {
        self.focus_muted = muted;
    }

    pub fn set_launching(&mut self, launching: bool) {
        self.launching = launching;
    }

    /// Keep the menu theme silent while a launched experience is running.
    /// The shell may still be visible behind Sober, but the game owns the
    /// audio session at that point.
    pub fn set_game_running(&mut self, running: bool) {
        self.game_running = running;
    }

    /// Lower the theme while a game's details page is open, like the 2016
    /// shell did, and bring it back up after leaving.
    pub fn set_ducked(&mut self, ducked: bool) {
        self.ducked = ducked;
    }

    pub fn update(&mut self, _dt: f32) {
        self.poll_pending();
        self.apply_volume();
    }

    pub fn play_sfx(&mut self, effect: Sfx, paths: &Paths, config: &Config) {
        if !config.ui_sounds
            || config.muted
            || self.focus_muted
            || self.game_running
            || config.master_volume <= 0.001
        {
            return;
        }
        let Some(mixer) = self.sfx_mixer.clone() else {
            return;
        };
        let volume = (config.master_volume * effect.gain()).clamp(0.0, 1.0);
        let Some(clip) = self
            .sfx_cache
            .entry(effect.name())
            .or_insert_with(|| load_sfx(effect, paths))
            .clone()
        else {
            return;
        };
        let (player, queue) = Player::new();
        player.set_volume(volume);
        player.append(rodio::buffer::SamplesBuffer::new(
            clip.channels,
            clip.sample_rate,
            clip.samples.as_ref().clone(),
        ));
        mixer.add(queue);
        self.active_sfx.push((Instant::now(), player));
        self.cleanup_sfx();
    }

    fn cleanup_sfx(&mut self) {
        self.active_sfx.retain(|(started, player)| {
            !player.empty() && started.elapsed() < Duration::from_secs(5)
        });
    }

    /// Hand the current target to the audio thread, choosing how quickly to
    /// get there from whichever input changed.
    fn apply_volume(&mut self) {
        if self.player.is_none() {
            return;
        }
        let silent = self.game_running || self.launching;
        let state = GainState {
            level_bits: self.level.to_bits(),
            silent,
            ducked: self.ducked,
            focus_muted: self.focus_muted,
        };
        let mut target = self.level;
        if silent || self.focus_muted {
            target = 0.0;
        } else if self.ducked {
            target *= DUCK_LEVEL;
        }
        let target = target.clamp(0.0, 1.0);
        let time_constant = match self.sent {
            Some((_, previous)) if previous == state => return,
            None => FADE_IN_SECONDS,
            Some((_, previous)) => {
                if previous.focus_muted != state.focus_muted {
                    FOCUS_SECONDS
                } else if previous.silent != state.silent {
                    if silent {
                        FADE_OUT_SECONDS
                    } else {
                        FADE_IN_SECONDS
                    }
                } else if previous.ducked != state.ducked {
                    if self.ducked {
                        DUCK_DOWN_SECONDS
                    } else {
                        DUCK_UP_SECONDS
                    }
                } else {
                    LEVEL_SECONDS
                }
            }
        };
        self.control.set(target, time_constant);
        self.sent = Some((target, state));
    }

    pub fn status_text(&self) -> String {
        if self.game_running {
            return "Menu music paused while the game runs".to_owned();
        }
        match &self.status {
            MusicStatus::NotInstalled => "Menu music not installed".to_owned(),
            MusicStatus::Loading => "Loading menu music".to_owned(),
            MusicStatus::Playing => "Playing menu music".to_owned(),
            MusicStatus::Muted => "Menu music muted".to_owned(),
            MusicStatus::Unavailable(error) => format!("Audio unavailable: {error}"),
            MusicStatus::Disabled => "Audio disabled for this run".to_owned(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
}

/// Level of the theme while ducked, about -8 dB.
const DUCK_LEVEL: f32 = 0.4;
// One-pole time constants for the gain ramp; a fade is ~99% done after
// about four of them.
const FADE_IN_SECONDS: f32 = 0.4;
const FADE_OUT_SECONDS: f32 = 0.2;
const DUCK_DOWN_SECONDS: f32 = 0.15;
const DUCK_UP_SECONDS: f32 = 0.28;
const FOCUS_SECONDS: f32 = 0.07;
const LEVEL_SECONDS: f32 = 0.03;

/// Several of the 2016 effect files are trimmed while still ringing, which
/// sounds like the effect is cut off. Fade the last stretch to silence.
const SFX_TAIL_SECONDS: f32 = 0.09;

fn load_sfx(effect: Sfx, paths: &Paths) -> Option<SfxClip> {
    fn decode<R: std::io::Read + std::io::Seek + Send + Sync + 'static>(
        decoder: Decoder<R>,
    ) -> (ChannelCount, SampleRate, Vec<f32>) {
        (decoder.channels(), decoder.sample_rate(), decoder.collect())
    }
    let from_file = paths.sfx_file(effect.name()).and_then(|path| {
        let file = File::open(&path).ok()?;
        let decoder = Decoder::new(BufReader::new(file)).ok()?;
        log::debug!("sfx {:?} from {}", effect, path.display());
        Some(decode(decoder))
    });
    let (channels, sample_rate, mut samples) = match from_file {
        Some(decoded) => decoded,
        None => decode(Decoder::new(Cursor::new(effect.embedded())).ok()?),
    };
    fade_tail(
        &mut samples,
        channels.get() as usize,
        (SFX_TAIL_SECONDS * sample_rate.get() as f32) as usize,
    );
    Some(SfxClip {
        samples: Arc::new(samples),
        channels,
        sample_rate,
    })
}

/// Fade the final `frames` frames out on a raised cosine, unless the clip is
/// already silent there.
fn fade_tail(samples: &mut [f32], channels: usize, frames: usize) {
    let channels = channels.max(1);
    let total = samples.len() / channels;
    let frames = frames.min(total / 3);
    if frames == 0 {
        return;
    }
    let start = total - frames;
    let tail_peak = samples[start * channels..]
        .iter()
        .fold(0.0f32, |peak, value| peak.max(value.abs()));
    if tail_peak < 0.003 {
        return;
    }
    for frame in 0..frames {
        let t = (frame as f32 + 1.0) / frames as f32;
        let gain = 0.5 * (1.0 + (t * std::f32::consts::PI).cos());
        for channel in 0..channels {
            samples[(start + frame) * channels + channel] *= gain;
        }
    }
}

fn decode_loop_track(path: &Path) -> Result<LoopTrack, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let decoder = Decoder::new(BufReader::new(file)).map_err(|error| error.to_string())?;
    let channels = decoder.channels();
    let sample_rate = decoder.sample_rate();
    let mut samples: Vec<f32> = decoder.collect();
    trim_edge_silence(&mut samples, channels.get() as usize);
    if samples.is_empty() {
        return Err("decoded menu music contains no samples".to_owned());
    }
    // Before loop detection: the filter is causal, so repeated audio stays
    // identical after it and the seam stays clean.
    reduce_hiss(
        &mut samples,
        channels.get() as usize,
        sample_rate.get() as f32,
    );
    let (play_start, loop_start, loop_end) = prepare_loop(
        &mut samples,
        channels.get() as usize,
        sample_rate.get() as usize,
    );
    let ch = channels.get() as usize;
    let rate = sample_rate.get() as f32;
    log::info!(
        "menu music: plays from {:.3}s, loops {:.3}s..{:.3}s",
        play_start as f32 / ch as f32 / rate,
        loop_start as f32 / ch as f32 / rate,
        loop_end as f32 / ch as f32 / rate,
    );
    // Only the played range stays in memory.
    samples.truncate(loop_end);
    samples.drain(..play_start);
    samples.shrink_to_fit();
    let loop_start = loop_start - play_start;
    let loop_end = loop_end - play_start;
    let gain = normalize_loudness(&mut samples, loop_start..loop_end);
    log::info!("menu music: loudness gain {:+.1} dB", 20.0 * gain.log10());
    Ok(LoopTrack {
        samples: Arc::new(samples),
        loop_start,
        loop_end,
        channels,
        sample_rate,
    })
}

/// Blend length when the loop point sits on repeated music (same notes on
/// both sides), only long enough to hide a sample-level click.
const MATCHED_BLEND_SECONDS: f32 = 0.03;
/// Blend length for tracks with no repeat, where the end runs into the start.
const FALLBACK_BLEND_SECONDS: f32 = 0.20;

/// Pick loop points and blend the samples just before the loop end into the
/// ones just before the loop start, so the wrap is inaudible. Returns
/// (play start, loop start, loop end) as sample indices, not frames.
fn prepare_loop(samples: &mut [f32], channels: usize, sample_rate: usize) -> (usize, usize, usize) {
    let channels = channels.max(1);
    let frames = samples.len() / channels;
    let found = find_repeat(samples, channels, sample_rate);
    if let Some(repeat) = &found
        && !repeat.sections.is_empty()
    {
        match_section_levels(samples, channels, sample_rate, &repeat.sections, repeat.end);
        // The loop restarts from the very first sample, so there is nothing
        // before it to blend with; fade the near-silent tail instead.
        let fade = (sample_rate / 100).min(repeat.end);
        fade_tail(&mut samples[..repeat.end * channels], channels, fade);
        return (
            repeat.play * channels,
            repeat.start * channels,
            repeat.end * channels,
        );
    }
    let (play, start, end, blend, matched) = match found {
        Some(repeat) => {
            let blend = ((MATCHED_BLEND_SECONDS * sample_rate as f32) as usize).min(repeat.start);
            (repeat.play, repeat.start, repeat.end, blend, true)
        }
        None => {
            let blend = ((FALLBACK_BLEND_SECONDS * sample_rate as f32) as usize).min(frames / 4);
            (0, blend, frames, blend, false)
        }
    };
    if end <= start {
        return (0, 0, frames * channels);
    }
    for frame in 0..blend {
        let t = (frame as f32 + 1.0) / blend as f32;
        // Matched audio is correlated, so a linear blend keeps the level;
        // unrelated audio needs equal power to avoid a dip in the middle.
        let (out_gain, in_gain) = if matched {
            (1.0 - t, t)
        } else {
            let phase = t * std::f32::consts::FRAC_PI_2;
            (phase.cos(), phase.sin())
        };
        for channel in 0..channels {
            let outgoing = (end - blend + frame) * channels + channel;
            let incoming = (start - blend + frame) * channels + channel;
            samples[outgoing] = samples[outgoing] * out_gain + samples[incoming] * in_gain;
        }
    }
    (play * channels, start * channels, end * channels)
}

/// Frame positions of a detected repeat: playback begins at `play`, and
/// audio at `end` continues exactly like `start`.
#[derive(Debug)]
struct Repeat {
    play: usize,
    start: usize,
    end: usize,
    /// Starts of the sections inside the loop when it spans several of
    /// them; their levels are matched before playback.
    sections: Vec<usize>,
}

/// Menu themes are often exported as one section repeated, sometimes with the
/// first copy mastered louder and a cut-off copy of the opening at the end.
/// Looping the whole file then plays the opening twice and jumps in volume.
/// Find the last two copies at the same level and loop between them.
fn find_repeat(samples: &[f32], channels: usize, sample_rate: usize) -> Option<Repeat> {
    let decimate = (sample_rate / 1000).max(1);
    let low: Vec<f32> = samples
        .chunks(channels * decimate)
        .map(|block| block.iter().sum::<f32>() / block.len() as f32)
        .collect();
    let low_rate = sample_rate as f32 / decimate as f32;
    let env_step = 10;
    let envelope: Vec<f32> = low
        .chunks(env_step)
        .map(|block| block.iter().map(|v| v.abs()).sum::<f32>() / block.len() as f32)
        .collect();
    let env_rate = low_rate / env_step as f32;

    let head_start = (1.0 * env_rate) as usize;
    let head_len = (6.0 * env_rate) as usize;
    let min_offset = head_start + (20.0 * env_rate) as usize;
    if envelope.len() < min_offset + head_len {
        return None;
    }
    let head = &envelope[head_start..head_start + head_len];

    let scores: Vec<f32> = (min_offset..=envelope.len() - head_len)
        .map(|offset| pearson(head, &envelope[offset..offset + head_len]))
        .collect();
    // Local peaks only; rhythmic music correlates loosely at every beat.
    let candidates = (0..scores.len()).filter(|&i| {
        scores[i] >= 0.8
            && (i == 0 || scores[i] >= scores[i - 1])
            && (i + 1 == scores.len() || scores[i] > scores[i + 1])
    });

    let low_head_start = head_start * env_step;
    let low_len = head_len * env_step;
    let low_head = &low[low_head_start..low_head_start + low_len];

    // Every place the opening recurs, aligned at 1 ms and checked on the
    // waveform rather than the loudness envelope.
    let mut copies: Vec<(usize, f32)> = vec![(low_head_start, 1.0)];
    for index in candidates {
        let centre = (index + min_offset) * env_step;
        let best = (centre.saturating_sub(env_step * 2)..=centre + env_step * 2)
            .filter_map(|offset| {
                let window = low.get(offset..offset + low_len)?;
                Some((offset, pearson(low_head, window)))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((offset, r)) = best else {
            continue;
        };
        if r < 0.9 {
            continue;
        }
        match copies.last_mut() {
            Some(last) if offset - last.0 < low_rate as usize => {
                if r > last.1 {
                    *last = (offset, r);
                }
            }
            _ => copies.push((offset, r)),
        }
    }

    let min_loop = (20.0 * low_rate) as usize;
    if let Some(repeat) = whole_song(
        samples,
        channels,
        decimate,
        low.len(),
        &copies,
        low_head_start,
        min_loop,
    ) {
        return Some(repeat);
    }
    for pair in copies.windows(2).rev() {
        let (a, b) = (pair[0].0, pair[1].0);
        if b - a < min_loop {
            continue;
        }
        let first = &low[a..a + low_len];
        let second = &low[b..b + low_len];
        let level = rms(second) / rms(first).max(1.0e-6);
        if !(0.8..=1.25).contains(&level) || pearson(first, second) < 0.9 {
            continue;
        }
        let start = a * decimate;
        let end = refine_offset(samples, channels, start, b * decimate, decimate)?;
        // Begin where this copy's section begins, so the opening second
        // before the matched window is not skipped.
        let play = start.saturating_sub(low_head_start * decimate);
        let (start, end) = settle_seam(samples, channels, sample_rate, start, end);
        return Some(Repeat {
            play,
            start,
            end,
            sections: Vec::new(),
        });
    }
    None
}

/// A theme made of several equally long sections that all open the same way,
/// with the file ending part-way into another one (the bundled theme is three
/// one-minute variations plus the start of a fourth). Loop every complete
/// section in order, so the music moves on instead of replaying one minute.
/// The jump lands where the cut-off section would begin, after the last
/// section has faded out, exactly like the file's own section changes.
fn whole_song(
    samples: &[f32],
    channels: usize,
    decimate: usize,
    low_len: usize,
    copies: &[(usize, f32)],
    head: usize,
    min_section: usize,
) -> Option<Repeat> {
    if copies.len() < 3 {
        return None;
    }
    let gaps: Vec<usize> = copies
        .windows(2)
        .map(|pair| pair[1].0 - pair[0].0)
        .collect();
    let shortest = *gaps.iter().min()?;
    let longest = *gaps.iter().max()?;
    if shortest < min_section || longest as f32 > shortest as f32 * 1.05 {
        return None;
    }
    let last = copies.last()?.0;
    if low_len - last >= shortest * 3 / 4 {
        return None;
    }
    // Align every section's opening to the first one at full rate.
    let reference = copies[0].0 * decimate;
    let mut starts = vec![reference - head * decimate];
    for copy in &copies[1..] {
        let aligned = refine_offset(samples, channels, reference, copy.0 * decimate, decimate)?;
        starts.push(aligned - head * decimate);
    }
    let end = starts.pop()?;
    let start = starts[0];
    Some(Repeat {
        play: start,
        start,
        end,
        sections: starts,
    })
}

/// Bring every section to the median section level. Gain changes happen in
/// the quiet gap just before each section starts, where they cannot be heard.
fn match_section_levels(
    samples: &mut [f32],
    channels: usize,
    sample_rate: usize,
    sections: &[usize],
    end: usize,
) {
    if sections.len() < 2 {
        return;
    }
    let bounds: Vec<(usize, usize)> = sections
        .iter()
        .enumerate()
        .map(|(index, &from)| (from, sections.get(index + 1).copied().unwrap_or(end)))
        .collect();
    let levels: Vec<f32> = bounds
        .iter()
        .map(|&(from, to)| rms(&samples[from * channels..to * channels]))
        .collect();
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let target = sorted[sorted.len() / 2];
    if target <= 1.0e-5 {
        return;
    }
    let gains: Vec<f32> = levels
        .iter()
        .map(|level| (target / level.max(1.0e-5)).clamp(0.25, 4.0))
        .collect();
    let ramp = sample_rate * 6 / 100;
    let lead = sample_rate * 2 / 100;
    for (index, &(from, to)) in bounds.iter().enumerate() {
        let gain = gains[index];
        let previous = if index == 0 { gain } else { gains[index - 1] };
        let ramp_start = from.saturating_sub(ramp + lead);
        for frame in ramp_start..to {
            let applied = if frame < from.saturating_sub(lead) {
                let t = (frame - ramp_start) as f32 / ramp as f32;
                previous + (gain - previous) * t
            } else {
                gain
            };
            for channel in 0..channels {
                samples[frame * channels + channel] *= applied;
            }
        }
    }
}

/// Copies of a section only become identical once the previous section's
/// ringing notes die away. Move the seam forward to where both copies match
/// sample for sample, plus enough shared history that the blend and the hiss
/// filter see the same audio on both sides.
fn settle_seam(
    samples: &[f32],
    channels: usize,
    sample_rate: usize,
    start: usize,
    end: usize,
) -> (usize, usize) {
    let frames = samples.len() / channels;
    let window = sample_rate / 20;
    let hop = sample_rate / 50;
    let needed = 10;
    let mono = |from: usize| -> Vec<f32> {
        (from..from + window)
            .map(|frame| {
                samples[frame * channels..frame * channels + channels]
                    .iter()
                    .sum()
            })
            .collect()
    };
    // The first alignment came from the opening, where the copies still
    // differ, so it can be a few samples off; search lags around it too.
    const LAG: usize = 64;
    let best_lag = |offset: usize| -> (f32, usize) {
        let reference = mono(start + offset);
        (end + offset - LAG..=end + offset + LAG)
            .map(|candidate| (pearson(&reference, &mono(candidate)), candidate - offset))
            .fold(
                (f32::MIN, end),
                |best, item| if item.0 > best.0 { item } else { best },
            )
    };
    let mut matched = 0;
    let mut offset = 0;
    while offset <= sample_rate * 4 {
        if end + offset + LAG + window > frames || end + offset < LAG {
            return (start, end);
        }
        let (r, aligned_end) = best_lag(offset);
        if r >= 0.99 {
            matched += 1;
            if matched == needed {
                let stable = offset - (needed - 1) * hop;
                let shift = stable + sample_rate * 6 / 10;
                if aligned_end + shift + 4096 + LAG > frames {
                    return (start, end);
                }
                let refined =
                    refine_offset(samples, channels, start + shift, aligned_end + shift, LAG)
                        .unwrap_or(aligned_end + shift);
                return (start + shift, refined);
            }
        } else {
            matched = 0;
        }
        offset += hop;
    }
    (start, end)
}

/// Sample-accurate alignment around a coarse match at the full rate.
fn refine_offset(
    samples: &[f32],
    channels: usize,
    start: usize,
    coarse: usize,
    radius: usize,
) -> Option<usize> {
    let frames = samples.len() / channels;
    let window = 4096;
    let mono = |frame: usize| -> f32 {
        let base = frame * channels;
        samples[base..base + channels].iter().sum::<f32>()
    };
    let reference: Vec<f32> = (start..start + window).map(mono).collect();
    let mut best: Option<(usize, f32)> = None;
    for candidate in coarse.saturating_sub(radius)..=coarse + radius {
        if candidate + window > frames {
            break;
        }
        let other: Vec<f32> = (candidate..candidate + window).map(mono).collect();
        let r = pearson(&reference, &other);
        if best.is_none_or(|(_, value)| r > value) {
            best = Some((candidate, r));
        }
    }
    best.map(|(frame, _)| frame)
}

fn pearson(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let mean_a = a[..n].iter().sum::<f32>() / n as f32;
    let mean_b = b[..n].iter().sum::<f32>() / n as f32;
    let (mut cov, mut var_a, mut var_b) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..n {
        let da = a[i] - mean_a;
        let db = b[i] - mean_b;
        cov += da * db;
        var_a += da * da;
        var_b += db * db;
    }
    if var_a <= 0.0 || var_b <= 0.0 {
        return 0.0;
    }
    cov / (var_a.sqrt() * var_b.sqrt())
}

/// Crossover between the band left alone and the band where hiss lives.
const HISS_SPLIT_HZ: f32 = 5000.0;
/// The gate opens fully this far above the measured hiss floor.
const HISS_OPEN_RATIO: f32 = 3.0;
/// Deepest cut applied to the high band in quiet passages (about -14 dB).
const HISS_MAX_CUT: f32 = 0.2;

/// A single-band downward expander on the treble, like the hiss reducers on
/// old tape decks: when the high band falls to the recording's noise floor
/// it is turned down, and it opens again as soon as music is there.
fn reduce_hiss(samples: &mut [f32], channels: usize, sample_rate: f32) {
    let channels = channels.max(1);
    let frames = samples.len() / channels;
    if frames < sample_rate as usize {
        return;
    }

    // Butterworth low-pass biquad; the high band is what it removes, so the
    // two bands always add back to the original.
    let w = 2.0 * std::f32::consts::PI * HISS_SPLIT_HZ / sample_rate;
    let alpha = w.sin() / std::f32::consts::SQRT_2;
    let cos = w.cos();
    let a0 = 1.0 + alpha;
    let b0 = (1.0 - cos) / 2.0 / a0;
    let b1 = (1.0 - cos) / a0;
    let a1 = -2.0 * cos / a0;
    let a2 = (1.0 - alpha) / a0;
    let mut state = vec![[0.0f32; 4]; channels];
    let mut high = vec![0.0f32; samples.len()];
    for frame in 0..frames {
        for channel in 0..channels {
            let index = frame * channels + channel;
            let x = samples[index];
            let [x1, x2, y1, y2] = state[channel];
            let y = b0 * x + b1 * x1 + b0 * x2 - a1 * y1 - a2 * y2;
            state[channel] = [x, x1, y, y1];
            high[index] = x - y;
        }
    }

    let coef = |seconds: f32| 1.0 - (-1.0 / (seconds * sample_rate)).exp();
    let (env_attack, env_release) = (coef(0.002), coef(0.06));
    let mut env = 0.0f32;
    let envelope: Vec<f32> = (0..frames)
        .map(|frame| {
            let level = (0..channels)
                .map(|channel| high[frame * channels + channel].abs())
                .fold(0.0f32, f32::max);
            let rate = if level > env { env_attack } else { env_release };
            env += (level - env) * rate;
            env
        })
        .collect();

    // The quietest tenth of the track is taken as the hiss floor.
    let step = (sample_rate * 0.01) as usize;
    let mut sampled: Vec<f32> = envelope.iter().step_by(step.max(1)).copied().collect();
    let tenth = sampled.len() / 10;
    let floor = *sampled.select_nth_unstable_by(tenth, f32::total_cmp).1;
    let open = floor * HISS_OPEN_RATIO;
    if open < 1.0e-4 {
        return;
    }

    let (gain_open, gain_close) = (coef(0.003), coef(0.08));
    let mut gain = 1.0f32;
    for frame in 0..frames {
        let target = (envelope[frame] / open).powf(1.5).clamp(HISS_MAX_CUT, 1.0);
        let rate = if target > gain { gain_open } else { gain_close };
        gain += (target - gain) * rate;
        for channel in 0..channels {
            let index = frame * channels + channel;
            samples[index] -= high[index] * (1.0 - gain);
        }
    }
}

/// Loudness the looped section is brought up to (RMS, about -15 dBFS). The
/// bundled theme's first copy sits here; the copies that loop are ~7 dB lower.
const TARGET_RMS: f32 = 0.178;
const MAX_LOUDNESS_GAIN: f32 = 3.0;
/// Peaks above this are bent with a soft knee instead of clipping.
const LIMIT_KNEE: f32 = 0.85;

/// Raise quiet tracks to TARGET_RMS, measured over the looping range; never
/// lowers a loud one. Returns the linear gain applied.
fn normalize_loudness(samples: &mut [f32], measure: std::ops::Range<usize>) -> f32 {
    let measured = rms(samples.get(measure).unwrap_or(samples));
    if measured <= 1.0e-4 {
        return 1.0;
    }
    let gain = (TARGET_RMS / measured).clamp(1.0, MAX_LOUDNESS_GAIN);
    if gain <= 1.0 {
        return 1.0;
    }
    for sample in samples.iter_mut() {
        *sample = soft_limit(*sample * gain);
    }
    gain
}

fn soft_limit(value: f32) -> f32 {
    let magnitude = value.abs();
    if magnitude <= LIMIT_KNEE {
        return value;
    }
    let headroom = 1.0 - LIMIT_KNEE;
    let over = magnitude - LIMIT_KNEE;
    let bent = LIMIT_KNEE + headroom * (over / headroom).tanh();
    bent.copysign(value)
}

fn rms(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    (values.iter().map(|v| v * v).sum::<f32>() / values.len() as f32).sqrt()
}

fn trim_edge_silence(samples: &mut Vec<f32>, channels: usize) {
    let channels = channels.max(1);
    let frames = samples.len() / channels;
    let silent_frame = |samples: &[f32], frame: usize| {
        (0..channels).all(|channel| samples[frame * channels + channel].abs() <= 1.0e-6)
    };
    let mut end = frames;
    while end > 0 && silent_frame(samples, end - 1) {
        end -= 1;
    }
    let mut start = 0;
    while start < end && silent_frame(samples, start) {
        start += 1;
    }
    if start >= end {
        return;
    }
    samples.truncate(end * channels);
    samples.drain(..start * channels);
}

fn effective_volume(config: &Config) -> f32 {
    if config.muted {
        0.0
    } else {
        (config.master_volume * config.music_volume).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(samples: Vec<f32>, loop_start: usize, channels: u16) -> LoopSource {
        let loop_end = samples.len();
        let control = Arc::new(GainControl::new());
        control.set(1.0, 0.001);
        let mut source = LoopSource {
            samples: Arc::new(samples),
            loop_start,
            loop_end,
            channels: std::num::NonZero::new(channels).unwrap(),
            sample_rate: std::num::NonZero::new(48_000).unwrap(),
            position: 0,
            control,
            gain: 1.0,
            coefficient: 1.0,
            coefficient_for: u32::MAX,
        };
        source.gain = 1.0;
        source
    }

    #[test]
    fn loop_source_plays_intro_once_then_loops() {
        let mut source = source(vec![0.1, 0.2, 0.3, 0.4], 2, 1);
        let samples: Vec<f32> = (0..8).map(|_| source.next().unwrap()).collect();
        assert_eq!(samples, vec![0.1, 0.2, 0.3, 0.4, 0.3, 0.4, 0.3, 0.4]);
    }

    #[test]
    fn infinite_loop_reports_no_finite_span() {
        let source = source(vec![0.1, 0.2], 0, 1);
        assert!(source.current_span_len().is_none());
    }

    #[test]
    fn uniform_source_reads_through_the_loop_boundary() {
        let source = source(vec![0.1, 0.2, 0.3, 0.4], 0, 1);
        let mut uniform = rodio::source::UniformSourceIterator::new(
            source,
            std::num::NonZero::new(1).unwrap(),
            std::num::NonZero::new(48_000).unwrap(),
        );
        let samples: Vec<f32> = (0..12).map(|_| uniform.next().unwrap()).collect();
        assert_eq!(
            samples,
            vec![0.1, 0.2, 0.3, 0.4, 0.1, 0.2, 0.3, 0.4, 0.1, 0.2, 0.3, 0.4]
        );
    }

    /// Deterministic noise bursts with a varying envelope, so repeats are
    /// unambiguous for the detector.
    fn pattern(seconds: usize, rate: usize, seed: u32) -> Vec<f32> {
        let lcg = |state: u32| state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let mut state = seed;
        let mut level = 0.5;
        (0..seconds * rate)
            .map(|i| {
                state = lcg(state);
                let noise = (state >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                if i % (rate / 3) == 0 {
                    level = 0.2 + (lcg(state ^ 0x9e37) >> 24) as f32 / 255.0 * 0.6;
                }
                noise * level
            })
            .collect()
    }

    #[test]
    fn simple_repeat_loops_one_section_from_the_start() {
        let rate = 4000;
        let section = pattern(30, rate, 11);
        let mut track = section.clone();
        track.extend_from_slice(&section[..rate * 10]);
        let repeat = find_repeat(&track, 1, rate).expect("repeat found");
        assert_eq!(repeat.play, 0);
        assert_eq!(repeat.end - repeat.start, section.len());
    }

    #[test]
    fn sections_loop_together_at_one_level() {
        // Same layout as the bundled theme: three sections, the first one
        // louder, then the opening again, cut off.
        let rate = 4000;
        let section = pattern(30, rate, 7);
        let mut track: Vec<f32> = section.iter().map(|v| v * 2.2).collect();
        track.extend_from_slice(&section);
        track.extend_from_slice(&section);
        track.extend_from_slice(&section[..rate * 8]);
        let repeat = find_repeat(&track, 1, rate).expect("repeat found");
        assert_eq!(repeat.play, 0);
        assert_eq!(repeat.start, 0);
        assert_eq!(repeat.end, section.len() * 3);
        assert_eq!(repeat.sections.len(), 3);

        let (_, _, end) = prepare_loop(&mut track, 1, rate);
        assert_eq!(end, section.len() * 3);
        let level = |index: usize| {
            let from = index * section.len() + rate;
            rms(&track[from..from + rate * 20])
        };
        let ratio = level(0) / level(1);
        assert!((0.95..1.05).contains(&ratio), "first section ratio {ratio}");
    }

    #[test]
    fn track_without_repeat_falls_back_to_whole_file() {
        let rate = 4000;
        let mut track = pattern(40, rate, 3);
        assert!(find_repeat(&track, 1, rate).is_none());
        let (play, start, end) = prepare_loop(&mut track, 1, rate);
        assert_eq!(play, 0);
        assert_eq!(end, track.len());
        assert!(start > 0 && start < rate);
    }

    #[test]
    fn bundled_theme_loops_at_one_level() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/music/menu.mp3");
        if !Path::new(path).exists() {
            return;
        }
        let track = decode_loop_track(Path::new(path)).expect("decodes");
        let ch = track.channels.get() as usize;
        let rate = track.sample_rate.get() as f32;
        let seconds = |samples: usize| samples as f32 / ch as f32 / rate;
        let length = seconds(track.loop_end - track.loop_start);
        assert!(
            (170.0..185.0).contains(&length),
            "all three sections, got {length}"
        );
        assert_eq!(track.loop_start, 0);
        // Every minute-long section plays at the same level.
        let section = |index: usize| {
            let from = ((index as f32 * 60.0 + 5.0) * rate) as usize * ch;
            let to = from + (45.0 * rate) as usize * ch;
            rms(&track.samples[from..to])
        };
        for index in 1..3 {
            let ratio = section(index) / section(0);
            assert!(
                (0.8..1.25).contains(&ratio),
                "section {index} ratio {ratio}"
            );
        }
        let level = rms(&track.samples[..track.loop_end]);
        assert!(
            (TARGET_RMS * 0.8..TARGET_RMS * 1.2).contains(&level),
            "loop level {level}"
        );
        let peak = track.samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak < 1.0, "peak {peak}");
        // The jump back sits in the quiet gap after the last section fades,
        // like the file's own section changes.
        let tail = (0.2 * rate) as usize * ch;
        let gap = rms(&track.samples[track.loop_end - tail..track.loop_end]);
        assert!(gap < level * 0.05, "seam is not in the gap: {gap}");
    }

    #[test]
    fn quiet_tracks_are_raised_without_clipping() {
        let mut samples: Vec<f32> = (0..48_000)
            .map(|i| 0.05 * (i as f32 * 0.05).sin() + if i % 997 == 0 { 0.5 } else { 0.0 })
            .collect();
        let gain = normalize_loudness(&mut samples, 0..48_000);
        assert!(gain > 2.0);
        assert!(samples.iter().all(|v| v.abs() < 1.0));
        let mut loud = vec![0.5f32; 100];
        assert_eq!(normalize_loudness(&mut loud, 0..100), 1.0);
        assert_eq!(loud[0], 0.5);
    }

    #[test]
    fn gain_ramps_smoothly_between_targets() {
        let mut source = source(vec![0.5; 48_000], 0, 1);
        source.control.set(0.0, 0.1);
        let samples: Vec<f32> = (0..48_000).map(|_| source.next().unwrap()).collect();
        let largest_step = samples
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(largest_step < 0.001, "step {largest_step}");
        assert!(samples[47_999] < 0.01);
    }

    #[test]
    fn sfx_tail_fades_to_silence() {
        let mut samples = vec![0.5f32; 1000];
        fade_tail(&mut samples, 1, 100);
        assert!(samples[999].abs() < 1.0e-6);
        assert_eq!(samples[899], 0.5);
        let mut quiet = vec![0.001f32; 1000];
        fade_tail(&mut quiet, 1, 100);
        assert_eq!(quiet[999], 0.001);
    }

    #[test]
    fn hiss_reduction_keeps_loud_music_and_cuts_quiet_hiss() {
        let rate = 48_000.0;
        let mut state = 12345u32;
        let mut noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        };
        // Two seconds of hiss alone, then hiss under a loud bright tone.
        let mut samples: Vec<f32> = (0..96_000)
            .map(|i| {
                let tone = if i >= 48_000 {
                    0.5 * (i as f32 * 2.0 * std::f32::consts::PI * 8000.0 / rate).sin()
                } else {
                    0.0
                };
                tone + 0.01 * noise()
            })
            .collect();
        let before_quiet = rms(&samples[20_000..40_000]);
        let before_loud = rms(&samples[70_000..90_000]);
        reduce_hiss(&mut samples, 1, rate);
        assert!(rms(&samples[20_000..40_000]) < before_quiet * 0.8);
        let loud_ratio = rms(&samples[70_000..90_000]) / before_loud;
        assert!(
            (0.97..1.03).contains(&loud_ratio),
            "loud ratio {loud_ratio}"
        );
    }

    #[test]
    fn edge_silence_is_trimmed_at_frame_boundaries() {
        let mut samples = vec![0.0, 0.0, 0.1, 0.2, 0.3, 0.4, 0.0, 0.0];
        trim_edge_silence(&mut samples, 2);
        assert_eq!(samples, vec![0.1, 0.2, 0.3, 0.4]);
    }

    #[test]
    fn embedded_sfx_files_decode() {
        for effect in [
            Sfx::Navigate,
            Sfx::Select,
            Sfx::Back,
            Sfx::Toggle,
            Sfx::Launch,
            Sfx::Notice,
            Sfx::Slide,
            Sfx::SlideOut,
        ] {
            assert!(
                Decoder::new(Cursor::new(effect.embedded())).is_ok(),
                "{} should decode",
                effect.name()
            );
        }
    }
}
