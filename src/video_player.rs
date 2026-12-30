use crate::decoder;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const AUDIO_SAMPLE_RATE: u32 = 48_000;
const AUDIO_CHANNELS: usize = 2;
const AUDIO_RING_MAX_SAMPLES: usize = AUDIO_SAMPLE_RATE as usize * AUDIO_CHANNELS / 2; // 0.5s buffer (~192 KB)

#[derive(Debug, Clone)]
pub struct VideoSnapshot {
    pub playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub speed: f32,
    pub volume: f32,
    pub muted: bool,
    pub looping: bool,
    pub has_audio: bool,
    pub fps: f32,
    pub ended: bool,
    pub error: Option<String>,
}

enum PlayerCmd {
    Play,
    Pause,
    Seek(f64),
    SetSpeed(f32),
    SetVolume(f32),
    SetMuted(bool),
    SetLoop(bool),
    Stop,
}

struct SharedState {
    playing: AtomicBool,
    muted: AtomicBool,
    looping: AtomicBool,
    volume_bits: AtomicU32,
    speed_bits: AtomicU32,
    pos_ms: AtomicU64,
    duration_ms: AtomicU64,
    ended: AtomicBool,
    has_audio: AtomicBool,
    width: AtomicU32,
    height: AtomicU32,
    fps_bits: AtomicU32,
    error: Mutex<Option<String>>,
}

impl SharedState {
    fn new(volume: f32, looping: bool) -> Self {
        Self {
            playing: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            looping: AtomicBool::new(looping),
            volume_bits: AtomicU32::new(volume.clamp(0.0, 1.0).to_bits()),
            speed_bits: AtomicU32::new(1.0f32.to_bits()),
            pos_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            ended: AtomicBool::new(false),
            has_audio: AtomicBool::new(false),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            fps_bits: AtomicU32::new(30.0f32.to_bits()),
            error: Mutex::new(None),
        }
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    fn speed(&self) -> f32 {
        f32::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }

    fn fps(&self) -> f32 {
        f32::from_bits(self.fps_bits.load(Ordering::Relaxed)).max(1.0)
    }

    fn snapshot(&self) -> VideoSnapshot {
        VideoSnapshot {
            playing: self.playing.load(Ordering::Relaxed),
            position_secs: self.pos_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            duration_secs: self.duration_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            speed: self.speed(),
            volume: self.volume(),
            muted: self.muted.load(Ordering::Relaxed),
            looping: self.looping.load(Ordering::Relaxed),
            has_audio: self.has_audio.load(Ordering::Relaxed),
            fps: self.fps(),
            ended: self.ended.load(Ordering::Relaxed),
            error: self.error.lock().clone(),
        }
    }
}

pub struct VideoPlayer {
    cmd_tx: Sender<PlayerCmd>,
    frame_rx: Receiver<egui::ColorImage>,
    state: Arc<SharedState>,
    current_texture: Option<egui::TextureHandle>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl VideoPlayer {
    pub fn open(
        path: PathBuf,
        volume: f32,
        looping: bool,
        autoplay: bool,
        egui_ctx: egui::Context,
    ) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<PlayerCmd>();
        let (frame_tx, frame_rx) = bounded::<egui::ColorImage>(2);
        let state = Arc::new(SharedState::new(volume, looping));
        let st_clone = Arc::clone(&state);
        let p_clone = path.clone();

        let thread = std::thread::Builder::new()
            .name("lipi-video".into())
            .spawn(move || {
                player_controller(p_clone, autoplay, cmd_rx, frame_tx, st_clone, egui_ctx);
            })
            .expect("failed to spawn video controller thread");

        Self {
            cmd_tx,
            frame_rx,
            state,
            current_texture: None,
            thread: Some(thread),
        }
    }

    /// Pull the newest decoded frame into the GPU texture (always single reused texture!).
    pub fn poll_frame(&mut self, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        let mut latest = None;
        while let Ok(img) = self.frame_rx.try_recv() {
            latest = Some(img);
        }
        if let Some(img) = latest {
            if let Some(tex) = &mut self.current_texture {
                tex.set(img, egui::TextureOptions::LINEAR);
            } else {
                self.current_texture =
                    Some(ctx.load_texture("video_frame", img, egui::TextureOptions::LINEAR));
            }
        }
        self.current_texture.as_ref()
    }

    /// Drain and return the newest decoded `ColorImage` if available (used by Video Editor live filter preview).
    pub fn poll_raw_frame(&mut self) -> Option<egui::ColorImage> {
        let mut latest = None;
        while let Ok(img) = self.frame_rx.try_recv() {
            latest = Some(img);
        }
        latest
    }

    pub fn snapshot(&self) -> VideoSnapshot {
        self.state.snapshot()
    }

    pub fn toggle_play(&self) {
        let snap = self.state.snapshot();
        if snap.ended {
            let _ = self.cmd_tx.send(PlayerCmd::Seek(0.0));
            let _ = self.cmd_tx.send(PlayerCmd::Play);
        } else if snap.playing {
            let _ = self.cmd_tx.send(PlayerCmd::Pause);
        } else {
            let _ = self.cmd_tx.send(PlayerCmd::Play);
        }
    }

    pub fn set_playing(&self, playing: bool) {
        let _ = self
            .cmd_tx
            .send(if playing { PlayerCmd::Play } else { PlayerCmd::Pause });
    }

    pub fn seek(&self, secs: f64) {
        let _ = self.cmd_tx.send(PlayerCmd::Seek(secs.max(0.0)));
    }

    pub fn skip(&self, delta_secs: f64) {
        let snap = self.state.snapshot();
        let target = (snap.position_secs + delta_secs).clamp(0.0, snap.duration_secs.max(0.0));
        self.seek(target);
    }

    pub fn step_frame(&self, dir: i32) {
        let snap = self.state.snapshot();
        let frame_dur = 1.0 / snap.fps.max(1.0) as f64;
        self.set_playing(false);
        self.seek((snap.position_secs + frame_dur * dir as f64).clamp(0.0, snap.duration_secs));
    }

    pub fn set_speed(&self, speed: f32) {
        let _ = self.cmd_tx.send(PlayerCmd::SetSpeed(speed.clamp(0.25, 2.0)));
    }

    pub fn set_volume(&self, volume: f32) {
        let _ = self.cmd_tx.send(PlayerCmd::SetVolume(volume.clamp(0.0, 1.0)));
    }

    pub fn set_muted(&self, muted: bool) {
        let _ = self.cmd_tx.send(PlayerCmd::SetMuted(muted));
    }

    pub fn set_loop(&self, looping: bool) {
        let _ = self.cmd_tx.send(PlayerCmd::SetLoop(looping));
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(PlayerCmd::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn build_atempo_filter(speed: f32) -> String {
    let mut s = speed.clamp(0.25, 2.0) as f64;
    let mut parts = Vec::new();
    while s < 0.5 - 1e-6 {
        parts.push("atempo=0.5".to_string());
        s /= 0.5;
    }
    while s > 2.0 + 1e-6 {
        parts.push("atempo=2.0".to_string());
        s /= 2.0;
    }
    parts.push(format!("atempo={s:.4}"));
    parts.join(",")
}

struct ActivePipeline {
    stop_flag: Arc<AtomicBool>,
    video_child: Option<Child>,
    audio_child: Option<Child>,
    video_thread: Option<std::thread::JoinHandle<()>>,
    audio_thread: Option<std::thread::JoinHandle<()>>,
    _audio_stream: Option<cpal::Stream>,
    eof_flag: Arc<AtomicBool>,
}

impl ActivePipeline {
    fn stop(mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(mut c) = self.video_child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(mut c) = self.audio_child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(t) = self.video_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = self.audio_thread.take() {
            let _ = t.join();
        }
        drop(self._audio_stream.take());
    }
}

fn open_audio_stream(
    ring: Arc<Mutex<VecDeque<f32>>>,
    state: Arc<SharedState>,
    stop_flag: Arc<AtomicBool>,
    played_frames: Arc<AtomicU64>,
) -> Option<cpal::Stream> {
    let host = cpal::default_host();
    let device = host.default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let sample_format = supported.sample_format();
    let out_channels = supported.channels() as usize;
    let out_rate = supported.sample_rate();
    let cfg: StreamConfig = supported.into();
    let err_fn = |_err| {};

    // Helper closure to pull a stereo frame (48 kHz) resampled lightly via nearest/ratio.
    let mut frac_pos = 0.0f64;
    let rate_ratio = AUDIO_SAMPLE_RATE as f64 / out_rate.max(1) as f64;
    let mut cur_l = 0.0f32;
    let mut cur_r = 0.0f32;

    let mut next_stereo = move |ring_ref: &Arc<Mutex<VecDeque<f32>>>,
                                st: &SharedState,
                                sf: &AtomicBool,
                                pf: &AtomicU64|
          -> (f32, f32) {
        if sf.load(Ordering::Relaxed) || !st.playing.load(Ordering::Relaxed) {
            return (0.0, 0.0);
        }
        frac_pos += rate_ratio;
        if frac_pos >= 1.0 {
            let steps = frac_pos as usize;
            frac_pos -= steps as f64;
            let mut buf = ring_ref.lock();
            for _ in 0..steps {
                if buf.len() >= 2 {
                    cur_l = buf.pop_front().unwrap_or(0.0);
                    cur_r = buf.pop_front().unwrap_or(0.0);
                    pf.fetch_add(1, Ordering::Relaxed);
                } else {
                    cur_l = 0.0;
                    cur_r = 0.0;
                    break;
                }
            }
        }
        let gain = if st.muted.load(Ordering::Relaxed) {
            0.0
        } else {
            st.volume()
        };
        (cur_l * gain, cur_r * gain)
    };

    let stream = match sample_format {
        SampleFormat::F32 => device.build_output_stream(
            cfg.clone(),
            move |data: &mut [f32], _| {
                for frame in data.chunks_mut(out_channels.max(1)) {
                    let (l, r) = next_stereo(&ring, &state, &stop_flag, &played_frames);
                    if frame.len() >= 2 {
                        frame[0] = l;
                        frame[1] = r;
                        for ch in &mut frame[2..] {
                            *ch = 0.0;
                        }
                    } else if let Some(s) = frame.first_mut() {
                        *s = 0.5 * (l + r);
                    }
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_output_stream(
            cfg.clone(),
            move |data: &mut [i16], _| {
                for frame in data.chunks_mut(out_channels.max(1)) {
                    let (l, r) = next_stereo(&ring, &state, &stop_flag, &played_frames);
                    if frame.len() >= 2 {
                        frame[0] = (l.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        frame[1] = (r.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        for ch in &mut frame[2..] {
                            *ch = 0;
                        }
                    } else if let Some(s) = frame.first_mut() {
                        *s = ((0.5 * (l + r)).clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                    }
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_output_stream(
            cfg,
            move |data: &mut [u16], _| {
                for frame in data.chunks_mut(out_channels.max(1)) {
                    let (l, r) = next_stereo(&ring, &state, &stop_flag, &played_frames);
                    let to_u16 = |v: f32| ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16;
                    if frame.len() >= 2 {
                        frame[0] = to_u16(l);
                        frame[1] = to_u16(r);
                        for ch in &mut frame[2..] {
                            *ch = 32768;
                        }
                    } else if let Some(s) = frame.first_mut() {
                        *s = to_u16(0.5 * (l + r));
                    }
                }
            },
            err_fn,
            None,
        ),
        _ => return None,
    }
    .ok()?;

    let _ = stream.play();
    Some(stream)
}

#[allow(clippy::too_many_arguments)]
fn spawn_pipeline(
    path: &Path,
    ffmpeg: &Path,
    start_secs: f64,
    out_w: u32,
    out_h: u32,
    fps: f32,
    speed: f32,
    has_audio: bool,
    frame_tx: Sender<egui::ColorImage>,
    state: Arc<SharedState>,
    egui_ctx: egui::Context,
) -> Result<ActivePipeline, String> {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let eof_flag = Arc::new(AtomicBool::new(false));
    let played_audio_frames = Arc::new(AtomicU64::new(0));
    let audio_ring = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(
        AUDIO_RING_MAX_SAMPLES,
    )));

    // Spawn video FFmpeg process outputting raw RGBA capped to display size.
    let mut vcmd = Command::new(ffmpeg);
    vcmd.args(["-hide_banner", "-v", "error"]);
    if start_secs > 0.01 {
        vcmd.args(["-ss", &format!("{start_secs:.3}")]);
    }
    vcmd.arg("-i").arg(path);
    vcmd.args([
        "-an",
        "-sn",
        "-vf",
        &format!("scale={out_w}:{out_h}"),
        "-pix_fmt",
        "rgba",
        "-f",
        "rawvideo",
        "-",
    ]);
    vcmd.stdout(Stdio::piped()).stderr(Stdio::null());
    decoder::configure_hidden_command(&mut vcmd);
    let mut vchild = vcmd
        .spawn()
        .map_err(|e| format!("Failed to start video decoder: {e}"))?;
    let mut vstdout = vchild
        .stdout
        .take()
        .ok_or_else(|| "Missing video pipe stdout".to_string())?;

    // Optional audio FFmpeg process + cpal stream.
    let mut achild_opt = None;
    let mut athread_opt = None;
    let mut astream_opt = None;

    if has_audio {
        let mut acmd = Command::new(ffmpeg);
        acmd.args(["-hide_banner", "-v", "error"]);
        if start_secs > 0.01 {
            acmd.args(["-ss", &format!("{start_secs:.3}")]);
        }
        acmd.arg("-i").arg(path);
        acmd.args(["-vn", "-sn"]);
        if (speed - 1.0).abs() > 0.01 {
            acmd.args(["-af", &build_atempo_filter(speed)]);
        }
        acmd.args([
            "-f",
            "f32le",
            "-ac",
            &AUDIO_CHANNELS.to_string(),
            "-ar",
            &AUDIO_SAMPLE_RATE.to_string(),
            "-",
        ]);
        acmd.stdout(Stdio::piped()).stderr(Stdio::null());
        decoder::configure_hidden_command(&mut acmd);

        if let Ok(mut ac) = acmd.spawn()
            && let Some(mut astdout) = ac.stdout.take()
        {
            astream_opt = open_audio_stream(
                Arc::clone(&audio_ring),
                Arc::clone(&state),
                Arc::clone(&stop_flag),
                Arc::clone(&played_audio_frames),
            );
            if astream_opt.is_some() {
                let sf = Arc::clone(&stop_flag);
                let ring = Arc::clone(&audio_ring);
                let st = Arc::clone(&state);
                athread_opt = Some(
                    std::thread::Builder::new()
                        .name("lipi-audio-pipe".into())
                        .spawn(move || {
                            let mut byte_buf = [0u8; 4096 * 4];
                            while !sf.load(Ordering::Relaxed) {
                                // Backpressure so ring buffer stays tiny (~150 KB).
                                while !sf.load(Ordering::Relaxed)
                                    && ring.lock().len() > AUDIO_RING_MAX_SAMPLES - 4096
                                {
                                    std::thread::sleep(Duration::from_millis(8));
                                }
                                if sf.load(Ordering::Relaxed) {
                                    break;
                                }
                                let n = match astdout.read(&mut byte_buf) {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => n,
                                };
                                let count = n / 4;
                                let mut buf = ring.lock();
                                for i in 0..count {
                                    let b = [
                                        byte_buf[i * 4],
                                        byte_buf[i * 4 + 1],
                                        byte_buf[i * 4 + 2],
                                        byte_buf[i * 4 + 3],
                                    ];
                                    buf.push_back(f32::from_le_bytes(b));
                                }
                                let _ = st.playing.load(Ordering::Relaxed);
                            }
                        })
                        .unwrap(),
                );
                achild_opt = Some(ac);
            } else {
                let _ = ac.kill();
                let _ = ac.wait();
            }
        }
    }

    let use_audio_clock = astream_opt.is_some();
    let sf = Arc::clone(&stop_flag);
    let eof = Arc::clone(&eof_flag);
    let st = Arc::clone(&state);
    let pframes = Arc::clone(&played_audio_frames);
    let frame_bytes = (out_w as usize) * (out_h as usize) * 4;
    let frame_dur = Duration::from_secs_f64(1.0 / (fps.max(1.0) as f64));

    let vthread = std::thread::Builder::new()
        .name("lipi-video-pipe".into())
        .spawn(move || {
            let mut raw = vec![0u8; frame_bytes];
            let mut frame_index: u64 = 0;
            let mut wall_origin = Instant::now();
            let mut paused_elapsed = Duration::ZERO;
            let mut was_playing = st.playing.load(Ordering::Relaxed);

            loop {
                if sf.load(Ordering::Relaxed) {
                    break;
                }

                if let Err(_) = vstdout.read_exact(&mut raw) {
                    eof.store(true, Ordering::Relaxed);
                    break;
                }

                // Always push the very first frame immediately (so seeking while paused updates preview!).
                let is_first = frame_index == 0;
                if !is_first {
                    loop {
                        if sf.load(Ordering::Relaxed) {
                            return;
                        }
                        let playing = st.playing.load(Ordering::Relaxed);
                        if !playing {
                            if was_playing {
                                paused_elapsed = wall_origin.elapsed();
                                was_playing = false;
                            }
                            std::thread::sleep(Duration::from_millis(18));
                            continue;
                        }
                        if !was_playing {
                            wall_origin = Instant::now() - paused_elapsed;
                            was_playing = true;
                        }

                        let target_media = frame_dur.as_secs_f64() * frame_index as f64;
                        let target_wall = target_media / speed.max(0.25) as f64;
                        let clock_secs = if use_audio_clock {
                            pframes.load(Ordering::Relaxed) as f64 / AUDIO_SAMPLE_RATE as f64
                        } else {
                            wall_origin.elapsed().as_secs_f64()
                        };

                        let lead = target_wall - clock_secs;
                        if lead > 0.004 {
                            std::thread::sleep(Duration::from_secs_f64(lead.min(0.05)));
                        } else {
                            // If audio clock fell way behind (>120ms), drop this frame to re-sync.
                            if lead < -0.12 && frame_index % 2 == 0 {
                                frame_index += 1;
                                if vstdout.read_exact(&mut raw).is_err() {
                                    eof.store(true, Ordering::Relaxed);
                                    return;
                                }
                                continue;
                            }
                            break;
                        }
                    }
                }

                let cur_media_secs = start_secs + frame_dur.as_secs_f64() * frame_index as f64;
                st.pos_ms
                    .store((cur_media_secs * 1000.0) as u64, Ordering::Relaxed);

                let color_img = egui::ColorImage::from_rgba_unmultiplied(
                    [out_w as usize, out_h as usize],
                    &raw,
                );
                // Replace stale buffered frame if UI hasn't consumed it yet.
                if frame_tx.try_send(color_img).is_err() && !sf.load(Ordering::Relaxed) {
                    // Drop frame silently to keep latency tight.
                }
                egui_ctx.request_repaint();
                frame_index += 1;
            }
        })
        .unwrap();

    Ok(ActivePipeline {
        stop_flag,
        video_child: Some(vchild),
        audio_child: achild_opt,
        video_thread: Some(vthread),
        audio_thread: athread_opt,
        _audio_stream: astream_opt,
        eof_flag,
    })
}

fn compute_output_dims(src_w: u32, src_h: u32) -> (u32, u32) {
    let max_w = 1920.0f64;
    let max_h = 1080.0f64;
    let sw = src_w.max(2) as f64;
    let sh = src_h.max(2) as f64;
    let scale = (max_w / sw).min(max_h / sh).min(1.0);
    let mut ow = ((sw * scale).round() as u32).max(2);
    let mut oh = ((sh * scale).round() as u32).max(2);
    // Keep even dimensions for FFmpeg scaling compatibility.
    if ow % 2 != 0 {
        ow -= 1;
    }
    if oh % 2 != 0 {
        oh -= 1;
    }
    (ow.max(2), oh.max(2))
}

fn player_controller(
    path: PathBuf,
    autoplay: bool,
    cmd_rx: Receiver<PlayerCmd>,
    frame_tx: Sender<egui::ColorImage>,
    state: Arc<SharedState>,
    egui_ctx: egui::Context,
) {
    let Some(ffmpeg) = decoder::codecs().ffmpeg.clone() else {
        *state.error.lock() = Some("FFmpeg codec not found. Install FFmpeg into codecs/ to play videos.".to_string());
        egui_ctx.request_repaint();
        return;
    };

    let probe = match decoder::ffprobe_media(&path) {
        Some(p) if p.width > 0 && p.height > 0 => p,
        _ => {
            *state.error.lock() = Some("Could not read video stream metadata.".to_string());
            egui_ctx.request_repaint();
            return;
        }
    };

    let (out_w, out_h) = compute_output_dims(probe.width, probe.height);
    let fps = probe.fps.unwrap_or(30.0).clamp(1.0, 120.0);
    state.width.store(probe.width, Ordering::Relaxed);
    state.height.store(probe.height, Ordering::Relaxed);
    state.duration_ms.store(probe.duration_ms, Ordering::Relaxed);
    state.has_audio.store(probe.has_audio, Ordering::Relaxed);
    state.fps_bits.store(fps.to_bits(), Ordering::Relaxed);
    state.playing.store(autoplay, Ordering::Relaxed);

    let mut active = match spawn_pipeline(
        &path,
        &ffmpeg,
        0.0,
        out_w,
        out_h,
        fps,
        state.speed(),
        probe.has_audio,
        frame_tx.clone(),
        Arc::clone(&state),
        egui_ctx.clone(),
    ) {
        Ok(p) => Some(p),
        Err(e) => {
            *state.error.lock() = Some(e);
            egui_ctx.request_repaint();
            return;
        }
    };

    loop {
        match cmd_rx.recv_timeout(Duration::from_millis(60)) {
            Ok(PlayerCmd::Stop) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                if let Some(p) = active.take() {
                    p.stop();
                }
                break;
            }
            Ok(PlayerCmd::Play) => {
                state.ended.store(false, Ordering::Relaxed);
                state.playing.store(true, Ordering::Relaxed);
                egui_ctx.request_repaint();
            }
            Ok(PlayerCmd::Pause) => {
                state.playing.store(false, Ordering::Relaxed);
                egui_ctx.request_repaint();
            }
            Ok(PlayerCmd::SetVolume(v)) => {
                state.volume_bits.store(v.to_bits(), Ordering::Relaxed);
            }
            Ok(PlayerCmd::SetMuted(m)) => {
                state.muted.store(m, Ordering::Relaxed);
            }
            Ok(PlayerCmd::SetLoop(l)) => {
                state.looping.store(l, Ordering::Relaxed);
            }
            Ok(PlayerCmd::Seek(target_secs)) => {
                state.ended.store(false, Ordering::Relaxed);
                if let Some(p) = active.take() {
                    p.stop();
                }
                let dur = probe.duration_ms as f64 / 1000.0;
                let clamped = if dur > 0.0 {
                    target_secs.clamp(0.0, (dur - 0.1).max(0.0))
                } else {
                    target_secs.max(0.0)
                };
                state
                    .pos_ms
                    .store((clamped * 1000.0) as u64, Ordering::Relaxed);
                active = spawn_pipeline(
                    &path,
                    &ffmpeg,
                    clamped,
                    out_w,
                    out_h,
                    fps,
                    state.speed(),
                    probe.has_audio,
                    frame_tx.clone(),
                    Arc::clone(&state),
                    egui_ctx.clone(),
                )
                .ok();
                egui_ctx.request_repaint();
            }
            Ok(PlayerCmd::SetSpeed(new_speed)) => {
                state.speed_bits.store(new_speed.to_bits(), Ordering::Relaxed);
                let cur_secs = state.pos_ms.load(Ordering::Relaxed) as f64 / 1000.0;
                if let Some(p) = active.take() {
                    p.stop();
                }
                active = spawn_pipeline(
                    &path,
                    &ffmpeg,
                    cur_secs,
                    out_w,
                    out_h,
                    fps,
                    new_speed,
                    probe.has_audio,
                    frame_tx.clone(),
                    Arc::clone(&state),
                    egui_ctx.clone(),
                )
                .ok();
                egui_ctx.request_repaint();
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                if let Some(ref p) = active
                    && p.eof_flag.load(Ordering::Relaxed)
                {
                    if state.looping.load(Ordering::Relaxed) {
                        if let Some(old) = active.take() {
                            old.stop();
                        }
                        state.pos_ms.store(0, Ordering::Relaxed);
                        active = spawn_pipeline(
                            &path,
                            &ffmpeg,
                            0.0,
                            out_w,
                            out_h,
                            fps,
                            state.speed(),
                            probe.has_audio,
                            frame_tx.clone(),
                            Arc::clone(&state),
                            egui_ctx.clone(),
                        )
                        .ok();
                    } else {
                        state.playing.store(false, Ordering::Relaxed);
                        state.ended.store(true, Ordering::Relaxed);
                        egui_ctx.request_repaint();
                    }
                }
            }
        }
    }
}
