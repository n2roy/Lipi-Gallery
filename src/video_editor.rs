//! Complete Pixel / CapCut–grade inbuilt Video Editor with real FFmpeg export.
//! - Right-side inspector: Crop, Speed & Curve, Audio, Color, 73 Filters (`.cube` 3D LUT!),
//!   Effects (Text overlay, Stabilize, Letterbox, Grain, Fades, Mirror), and Export.
//! - Bottom timeline bar: filmstrip thumbnails, Trim In/Out handles, Split/Cut segments,
//!   audio track strip, playhead scrubber, and compact transport controls.

use crate::decoder;
use crate::filters::{self, FilterCategory, FILTERS};
use crate::models::{format_duration_ms, MediaItem};
use crate::photo_editor::CropAspect;
use crate::theme::{self, Icon};
use crate::video_player::VideoPlayer;
use crossbeam_channel::{unbounded, Receiver};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoEditTab {
    Crop,
    Speed,
    Audio,
    Color,
    Filters,
    Effects,
    Export,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioMixMode {
    Replace,
    Mix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedCurvePreset {
    Linear,
    Montage,
    Hero,
    Bullet,
    JumpCut,
    RampUp,
    RampDown,
    FlashIn,
    FlashOut,
}

impl SpeedCurvePreset {
    pub const ALL: &'static [SpeedCurvePreset] = &[
        Self::Linear,
        Self::Montage,
        Self::Hero,
        Self::Bullet,
        Self::JumpCut,
        Self::RampUp,
        Self::RampDown,
        Self::FlashIn,
        Self::FlashOut,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Montage => "Montage",
            Self::Hero => "Hero",
            Self::Bullet => "Bullet",
            Self::JumpCut => "Jump Cut",
            Self::RampUp => "Ramp Up",
            Self::RampDown => "Ramp Down",
            Self::FlashIn => "Flash In",
            Self::FlashOut => "Flash Out",
        }
    }

    /// 5 control-point speeds (`0.25x .. 4.0x`) across normalized time `[0.0, 0.25, 0.5, 0.75, 1.0]`.
    pub fn points(self) -> [f32; 5] {
        match self {
            Self::Linear => [1.0, 1.0, 1.0, 1.0, 1.0],
            Self::Montage => [1.0, 2.6, 0.6, 2.2, 1.0],
            Self::Hero => [1.0, 1.8, 0.35, 1.8, 1.0],
            Self::Bullet => [1.0, 0.45, 0.3, 0.45, 1.0],
            Self::JumpCut => [2.2, 0.5, 2.5, 0.5, 2.2],
            Self::RampUp => [0.5, 0.8, 1.3, 2.1, 3.0],
            Self::RampDown => [3.0, 2.1, 1.3, 0.8, 0.5],
            Self::FlashIn => [3.2, 1.8, 1.0, 1.0, 1.0],
            Self::FlashOut => [1.0, 1.0, 1.0, 1.8, 3.2],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodecPreset {
    H264Mp4,
    HevcMp4,
    Av1Mp4,
    WebmVp9,
    Gif,
}

impl VideoCodecPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::H264Mp4 => "MP4 (H.264)",
            Self::HevcMp4 => "MP4 (H.265 / HEVC)",
            Self::Av1Mp4 => "MP4 (AV1)",
            Self::WebmVp9 => "WebM (VP9)",
            Self::Gif => "Animated GIF",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::WebmVp9 => "webm",
            Self::Gif => "gif",
            _ => "mp4",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoResolutionPreset {
    Source,
    Uhd4K,
    Fhd1080,
    Hd720,
    Sd480,
}

impl VideoResolutionPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Uhd4K => "4K (2160p)",
            Self::Fhd1080 => "1080p",
            Self::Hd720 => "720p",
            Self::Sd480 => "480p",
        }
    }

    pub fn max_height(self) -> Option<u32> {
        match self {
            Self::Source => None,
            Self::Uhd4K => Some(2160),
            Self::Fhd1080 => Some(1080),
            Self::Hd720 => Some(720),
            Self::Sd480 => Some(480),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TimelineSegment {
    pub start: f64,
    pub end: f64,
    pub deleted: bool,
}

#[derive(Debug, Clone)]
pub struct VideoEditParams {
    // Trim & Split segments
    pub trim_in: f64,
    pub trim_out: f64,
    pub segments: Vec<TimelineSegment>,

    // Crop & Transform
    pub crop: [f32; 4],
    pub aspect: CropAspect,
    pub rotation_steps: i32,
    pub flip_h: bool,
    pub flip_v: bool,

    // Speed & Curve
    pub speed_curve_enabled: bool,
    pub constant_speed: f32,
    pub curve_points: [f32; 5], // speeds at 0%, 25%, 50%, 75%, 100%
    pub reverse_video: bool,
    pub smooth_slow_mo: bool,

    // Audio
    pub orig_volume: f32, // 0.0..2.0
    pub mute_orig: bool,
    pub audio_fade_in: f32,
    pub audio_fade_out: f32,
    pub extra_audio_path: Option<PathBuf>,
    pub audio_mix_mode: AudioMixMode,
    pub extra_audio_volume: f32,
    pub extra_audio_offset: f32,
    pub loop_extra_audio: bool,
    pub audio_denoise: bool,
    pub audio_normalize: bool,
    pub bass_db: f32,     // -12..12
    pub treble_db: f32,   // -12..12
    pub pitch_semi: f32,  // -12..12

    // Color adjustments
    pub brightness: f32,  // -100..100
    pub contrast: f32,    // -100..100
    pub saturation: f32,  // -100..100
    pub warmth: f32,      // -100..100
    pub tint: f32,        // -100..100
    pub highlights: f32,  // -100..100
    pub shadows: f32,     // -100..100
    pub sharpen: f32,     // 0..100
    pub denoise: f32,     // 0..100
    pub vignette: f32,    // -100..100
    pub hue_deg: f32,     // -180..180

    // Filters (shared 73 mobile filters!)
    pub filter_idx: usize,
    pub filter_intensity: f32,

    // Effects & Overlays
    pub text_overlay: String,
    pub text_color: [u8; 3],
    pub text_size: u32,
    pub text_pos_y: f32, // 0.05..0.95
    pub text_bg_box: bool,
    pub text_start: f32,
    pub text_end: f32, // 0 = full video
    pub video_fade_in: f32,
    pub video_fade_out: f32,
    pub letterbox: bool,
    pub film_grain: f32, // 0..100
    pub stabilize: bool,
    pub mirror_split: bool,

    // Export settings
    pub codec: VideoCodecPreset,
    pub resolution: VideoResolutionPreset,
    pub fps_out: u32, // 0 = source
    pub crf: u32,     // 16..32
}

impl VideoEditParams {
    pub(crate) fn for_duration(dur_secs: f64) -> Self {
        let d = dur_secs.max(0.1);
        Self {
            trim_in: 0.0,
            trim_out: d,
            segments: vec![TimelineSegment {
                start: 0.0,
                end: d,
                deleted: false,
            }],
            crop: [0.0, 0.0, 1.0, 1.0],
            aspect: CropAspect::Free,
            rotation_steps: 0,
            flip_h: false,
            flip_v: false,
            speed_curve_enabled: false,
            constant_speed: 1.0,
            curve_points: [1.0; 5],
            reverse_video: false,
            smooth_slow_mo: false,
            orig_volume: 1.0,
            mute_orig: false,
            audio_fade_in: 0.0,
            audio_fade_out: 0.0,
            extra_audio_path: None,
            audio_mix_mode: AudioMixMode::Replace,
            extra_audio_volume: 1.0,
            extra_audio_offset: 0.0,
            loop_extra_audio: true,
            audio_denoise: false,
            audio_normalize: false,
            bass_db: 0.0,
            treble_db: 0.0,
            pitch_semi: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            warmth: 0.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            sharpen: 0.0,
            denoise: 0.0,
            vignette: 0.0,
            hue_deg: 0.0,
            filter_idx: 0,
            filter_intensity: 1.0,
            text_overlay: String::new(),
            text_color: [255, 255, 255],
            text_size: 42,
            text_pos_y: 0.86,
            text_bg_box: true,
            text_start: 0.0,
            text_end: 0.0,
            video_fade_in: 0.0,
            video_fade_out: 0.0,
            letterbox: false,
            film_grain: 0.0,
            stabilize: false,
            mirror_split: false,
            codec: VideoCodecPreset::H264Mp4,
            resolution: VideoResolutionPreset::Source,
            fps_out: 0,
            crf: 21,
        }
    }

    pub fn has_color_or_filter(&self) -> bool {
        self.filter_idx > 0
            || self.brightness.abs() > 0.5
            || self.contrast.abs() > 0.5
            || self.saturation.abs() > 0.5
            || self.warmth.abs() > 0.5
            || self.tint.abs() > 0.5
            || self.highlights.abs() > 0.5
            || self.shadows.abs() > 0.5
            || self.vignette.abs() > 0.5
            || self.hue_deg.abs() > 0.5
    }

    fn eval_color_rgb(&self, r: f32, g: f32, b: f32) -> (f32, f32, f32) {
        let mut nr = r;
        let mut ng = g;
        let mut nb = b;

        let bri = self.brightness / 100.0;
        if bri.abs() > 0.001 {
            let gain = 2.0f32.powf(bri * 1.1);
            nr *= gain;
            ng *= gain;
            nb *= gain;
        }
        let lum = (0.299 * nr + 0.587 * ng + 0.114 * nb).clamp(0.0, 1.0);
        if self.shadows.abs() > 0.5 || self.highlights.abs() > 0.5 {
            let dl = (self.shadows / 100.0) * 0.34 * (1.0 - lum).powi(2)
                + (self.highlights / 100.0) * 0.32 * lum.powi(2);
            nr += dl;
            ng += dl;
            nb += dl;
        }
        if self.contrast.abs() > 0.5 {
            let k = 1.0 + (self.contrast / 100.0) * 0.9;
            nr = (nr - 0.5) * k + 0.5;
            ng = (ng - 0.5) * k + 0.5;
            nb = (nb - 0.5) * k + 0.5;
        }
        if self.warmth.abs() > 0.5 {
            let t = (self.warmth / 100.0) * 0.16;
            nr += t;
            nb -= t;
        }
        if self.tint.abs() > 0.5 {
            let ti = (self.tint / 100.0) * 0.14;
            ng -= ti;
            nr += ti * 0.45;
            nb += ti * 0.45;
        }
        if self.saturation.abs() > 0.5 {
            let l = 0.299 * nr + 0.587 * ng + 0.114 * nb;
            let sf = (1.0 + self.saturation / 100.0).max(0.0);
            nr = l + (nr - l) * sf;
            ng = l + (ng - l) * sf;
            nb = l + (nb - l) * sf;
        }
        if self.hue_deg.abs() > 0.5 {
            let ang = self.hue_deg.to_radians();
            let (sin_a, cos_a) = ang.sin_cos();
            let k: f32 = 1.0 / 3.0;
            let sq = k.sqrt() * sin_a;
            let r_ = nr * (cos_a + (1.0 - cos_a) * k)
                + ng * ((1.0 - cos_a) * k - sq)
                + nb * ((1.0 - cos_a) * k + sq);
            let g_ = nr * ((1.0 - cos_a) * k + sq)
                + ng * (cos_a + (1.0 - cos_a) * k)
                + nb * ((1.0 - cos_a) * k - sq);
            let b_ = nr * ((1.0 - cos_a) * k - sq)
                + ng * ((1.0 - cos_a) * k + sq)
                + nb * (cos_a + (1.0 - cos_a) * k);
            nr = r_;
            ng = g_;
            nb = b_;
        }

        nr = nr.clamp(0.0, 1.0);
        ng = ng.clamp(0.0, 1.0);
        nb = nb.clamp(0.0, 1.0);

        if self.filter_idx > 0
            && self.filter_intensity > 0.001
            && let Some(preset) = FILTERS.get(self.filter_idx)
        {
            (nr, ng, nb) = filters::eval_filter_rgb(nr, ng, nb, &preset.params, self.filter_intensity);
        }
        (nr.clamp(0.0, 1.0), ng.clamp(0.0, 1.0), nb.clamp(0.0, 1.0))
    }

    pub fn estimated_output_secs(&self) -> f64 {
        let mut total = 0.0;
        for seg in &self.segments {
            if !seg.deleted {
                let s = seg.start.max(self.trim_in);
                let e = seg.end.min(self.trim_out);
                if e > s + 0.05 {
                    total += e - s;
                }
            }
        }
        if self.speed_curve_enabled {
            let avg_sp = self.curve_points.iter().sum::<f32>() / 5.0;
            total / avg_sp.max(0.25) as f64
        } else {
            total / self.constant_speed.max(0.1) as f64
        }
    }
}

pub enum VideoEditorOutput {
    Exported(PathBuf),
    Error(String),
    Closed,
}

pub(crate) enum BgMsg {
    StripFrame(usize, egui::ColorImage),
    ExportProgress { progress: f32, text: String },
    ExportDone(Result<PathBuf, String>),
}

pub struct VideoEditor {
    pub source_path: PathBuf,
    pub duration_secs: f64,
    pub src_width: u32,
    pub src_height: u32,
    pub has_audio: bool,
    pub params: VideoEditParams,
    pub tab: VideoEditTab,
    pub filter_category: FilterCategory,

    output_path: PathBuf,
    live_preview_raw: Option<egui::ColorImage>,
    live_preview_tex: Option<egui::TextureHandle>,
    strip_frames: Vec<Option<egui::TextureHandle>>,
    swatch_base: Option<egui::ColorImage>,
    swatch_textures: Vec<Option<egui::TextureHandle>>,

    active_curve_drag: Option<usize>,
    active_crop_handle: Option<usize>,

    export_running: bool,
    export_progress: f32,
    export_status: String,
    export_cancel: Arc<AtomicBool>,
    export_started: Option<Instant>,
    last_exported_path: Option<PathBuf>,

    bg_tx: crossbeam_channel::Sender<BgMsg>,
    bg_rx: Receiver<BgMsg>,
}

impl VideoEditor {
    pub fn open(item: &MediaItem, ctx: &egui::Context) -> Self {
        let path = PathBuf::from(&item.path);
        let probe = decoder::ffprobe_media(&path).unwrap_or_default();
        let dur_secs = (probe.duration_ms.max(item.duration_ms) as f64 / 1000.0).max(0.5);
        let (bg_tx, bg_rx) = unbounded();

        let params = VideoEditParams::for_duration(dur_secs);
        let output_path = default_output_path(&path, params.codec.ext());

        let ed = Self {
            source_path: path.clone(),
            duration_secs: dur_secs,
            src_width: probe.width.max(item.width),
            src_height: probe.height.max(item.height),
            has_audio: probe.has_audio,
            params,
            tab: VideoEditTab::Speed,
            filter_category: FilterCategory::All,
            output_path,
            live_preview_raw: None,
            live_preview_tex: None,
            strip_frames: vec![None; 12],
            swatch_base: None,
            swatch_textures: vec![None; FILTERS.len()],
            active_curve_drag: None,
            active_crop_handle: None,
            export_running: false,
            export_progress: 0.0,
            export_status: String::new(),
            export_cancel: Arc::new(AtomicBool::new(false)),
            export_started: None,
            last_exported_path: None,
            bg_tx,
            bg_rx,
        };
        ed.start_filmstrip_extraction(ctx.clone());
        ed
    }

    fn start_filmstrip_extraction(&self, ctx: egui::Context) {
        let Some(ffmpeg) = decoder::codecs().ffmpeg.clone() else {
            return;
        };
        let path = self.source_path.clone();
        let dur = self.duration_secs;
        let tx = self.bg_tx.clone();
        std::thread::Builder::new()
            .name("lipi-vstrip".into())
            .spawn(move || {
                let count = 12usize;
                for i in 0..count {
                    let t = dur * (i as f64 + 0.5) / count as f64;
                    let mut cmd = Command::new(&ffmpeg);
                    cmd.args([
                        "-hide_banner",
                        "-v",
                        "error",
                        "-ss",
                        &format!("{t:.3}"),
                        "-i",
                    ])
                    .arg(&path)
                    .args([
                        "-frames:v",
                        "1",
                        "-vf",
                        "scale=120:-2",
                        "-f",
                        "image2pipe",
                        "-vcodec",
                        "mjpeg",
                        "-q:v",
                        "5",
                        "-",
                    ])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                    decoder::configure_hidden_command(&mut cmd);
                    if let Ok(out) = cmd.output()
                        && out.status.success()
                        && let Some(ci) = decoder::decode_jpeg_to_color_image(&out.stdout)
                    {
                        if tx.send(BgMsg::StripFrame(i, ci)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                }
            })
            .ok();
    }

    fn poll_bg(&mut self, ctx: &egui::Context) -> Option<VideoEditorOutput> {
        let mut out = None;
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgMsg::StripFrame(idx, ci) => {
                    if self.swatch_base.is_none() && idx == 0 {
                        self.swatch_base = Some(ci.clone());
                    }
                    if let Some(slot) = self.strip_frames.get_mut(idx) {
                        *slot = Some(ctx.load_texture(
                            format!("vs_{idx}"),
                            ci,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
                BgMsg::ExportProgress { progress, text } => {
                    self.export_progress = progress.clamp(0.0, 1.0);
                    self.export_status = text;
                    ctx.request_repaint();
                }
                BgMsg::ExportDone(res) => {
                    self.export_running = false;
                    match res {
                        Ok(path) => {
                            self.export_progress = 1.0;
                            self.export_status = format!(
                                "Done! Saved {}",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            );
                            self.last_exported_path = Some(path.clone());
                            out = Some(VideoEditorOutput::Exported(path));
                        }
                        Err(err) => {
                            self.export_status = err.clone();
                            out = Some(VideoEditorOutput::Error(err));
                        }
                    }
                }
            }
        }
        out
    }

    fn ensure_swatch(&mut self, idx: usize, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        if self.swatch_textures[idx].is_none()
            && let Some(ref base) = self.swatch_base
        {
            let [w, h] = base.resolution();
            let mut raw: Vec<u8> = base
                .pixels()
                .iter()
                .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
                .collect();
            filters::apply_filter_rgba(&mut raw, w as u32, h as u32, idx, 1.0, true);
            let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], &raw);
            self.swatch_textures[idx] =
                Some(ctx.load_texture(format!("vfsw_{idx}"), ci, egui::TextureOptions::LINEAR));
        }
        self.swatch_textures[idx].as_ref()
    }

    /// Render the video preview canvas with live color/filter grading, flip/rotate, crop overlay, and text preview!
    pub fn show_canvas(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        vp: &mut VideoPlayer,
    ) {
        let ctx = ui.ctx().clone();
        if let Some(raw_frame) = vp.poll_raw_frame() {
            self.live_preview_raw = Some(raw_frame);
            if self.swatch_base.is_none() {
                self.swatch_base = self.live_preview_raw.clone();
            }
        }

        if let Some(ref raw) = self.live_preview_raw {
            let [w, h] = raw.resolution();
            let mut bytes: Vec<u8> = raw
                .pixels()
                .iter()
                .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
                .collect();
            if self.params.has_color_or_filter() {
                for px in bytes.chunks_exact_mut(4) {
                    let (r, g, b) = self.params.eval_color_rgb(
                        px[0] as f32 / 255.0,
                        px[1] as f32 / 255.0,
                        px[2] as f32 / 255.0,
                    );
                    px[0] = (r * 255.0 + 0.5) as u8;
                    px[1] = (g * 255.0 + 0.5) as u8;
                    px[2] = (b * 255.0 + 0.5) as u8;
                }
            }
            let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], &bytes);
            if let Some(ref mut tex) = self.live_preview_tex {
                tex.set(ci, egui::TextureOptions::LINEAR);
            } else {
                self.live_preview_tex =
                    Some(ctx.load_texture("vedit_live", ci, egui::TextureOptions::LINEAR));
            }
        }

        let Some(ref tex) = self.live_preview_tex else {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Loading video frame…",
                FontId::proportional(14.0),
                theme::TEXT_SECONDARY,
            );
            return;
        };

        let [tw, th] = tex.resolution();
        let rot = self.params.rotation_steps.rem_euclid(4);
        let (eff_w, eff_h) = if rot % 2 == 1 {
            (th as f32, tw as f32)
        } else {
            (tw as f32, th as f32)
        };
        let inner = rect.shrink(24.0);
        let scale = (inner.width() / eff_w.max(1.0)).min(inner.height() / eff_h.max(1.0));
        let draw_w = tw as f32 * scale;
        let draw_h = th as f32 * scale;
        let center = inner.center();
        let display_rect = Rect::from_center_size(
            center,
            Vec2::new(eff_w * scale, eff_h * scale),
        );

        // Draw transformed (rotated + flipped) video preview mesh
        let angle = rot as f32 * std::f32::consts::FRAC_PI_2;
        let (sin_a, cos_a) = angle.sin_cos();
        let hw = draw_w * 0.5;
        let hh = draw_h * 0.5;
        let rot_pt = |x: f32, y: f32| -> Pos2 {
            Pos2::new(center.x + x * cos_a - y * sin_a, center.y + x * sin_a + y * cos_a)
        };
        let (u0, u1) = if self.params.flip_h { (1.0, 0.0) } else { (0.0, 1.0) };
        let (v0, v1) = if self.params.flip_v { (1.0, 0.0) } else { (0.0, 1.0) };
        let mut mesh = egui::Mesh::with_texture(tex.id());
        mesh.vertices.push(egui::epaint::Vertex { pos: rot_pt(-hw, -hh), uv: Pos2::new(u0, v0), color: Color32::WHITE });
        mesh.vertices.push(egui::epaint::Vertex { pos: rot_pt(hw, -hh), uv: Pos2::new(u1, v0), color: Color32::WHITE });
        mesh.vertices.push(egui::epaint::Vertex { pos: rot_pt(hw, hh), uv: Pos2::new(u1, v1), color: Color32::WHITE });
        mesh.vertices.push(egui::epaint::Vertex { pos: rot_pt(-hw, hh), uv: Pos2::new(u0, v1), color: Color32::WHITE });
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        ui.painter().add(egui::Shape::mesh(mesh));

        // Optional cinematic letterbox 2.39:1 live preview
        if self.params.letterbox {
            let bar_h = ((display_rect.height() - display_rect.width() / 2.39) * 0.5).max(0.0);
            if bar_h > 1.0 {
                ui.painter().rect_filled(
                    Rect::from_min_max(display_rect.min, Pos2::new(display_rect.max.x, display_rect.top() + bar_h)),
                    CornerRadius::ZERO,
                    Color32::BLACK,
                );
                ui.painter().rect_filled(
                    Rect::from_min_max(Pos2::new(display_rect.left(), display_rect.bottom() - bar_h), display_rect.max),
                    CornerRadius::ZERO,
                    Color32::BLACK,
                );
            }
        }

        // Optional live Text overlay preview
        if !self.params.text_overlay.trim().is_empty() {
            let pos = Pos2::new(
                display_rect.center().x,
                display_rect.top() + display_rect.height() * self.params.text_pos_y.clamp(0.05, 0.95),
            );
            let fsize = (self.params.text_size as f32 * scale).clamp(11.0, 56.0);
            if self.params.text_bg_box {
                let bg_w = (self.params.text_overlay.len() as f32 * fsize * 0.56 + 20.0).min(display_rect.width() - 12.0);
                let br = Rect::from_center_size(pos, Vec2::new(bg_w, fsize * 1.45));
                ui.painter().rect_filled(br, CornerRadius::same(8), Color32::from_rgba_unmultiplied(0, 0, 0, 165));
            }
            let tc = self.params.text_color;
            ui.painter().text(
                pos,
                Align2::CENTER_CENTER,
                &self.params.text_overlay,
                FontId::proportional(fsize),
                Color32::from_rgb(tc[0], tc[1], tc[2]),
            );
        }

        // Interactive crop box overlay when on Crop tab
        if self.tab == VideoEditTab::Crop {
            let to_screen = |n: [f32; 2]| {
                Pos2::new(
                    display_rect.left() + n[0] * display_rect.width(),
                    display_rect.top() + n[1] * display_rect.height(),
                )
            };
            let to_norm = |p: Pos2| {
                [
                    ((p.x - display_rect.left()) / display_rect.width().max(1.0)).clamp(0.0, 1.0),
                    ((p.y - display_rect.top()) / display_rect.height().max(1.0)).clamp(0.0, 1.0),
                ]
            };
            let c = self.params.crop;
            let cr = Rect::from_min_max(to_screen([c[0], c[1]]), to_screen([c[2], c[3]]));
            let scrim = Color32::from_rgba_unmultiplied(0, 0, 0, 130);
            ui.painter().rect_filled(Rect::from_min_max(display_rect.min, Pos2::new(display_rect.max.x, cr.top())), CornerRadius::ZERO, scrim);
            ui.painter().rect_filled(Rect::from_min_max(Pos2::new(display_rect.left(), cr.bottom()), display_rect.max), CornerRadius::ZERO, scrim);
            ui.painter().rect_filled(Rect::from_min_max(Pos2::new(display_rect.left(), cr.top()), Pos2::new(cr.left(), cr.bottom())), CornerRadius::ZERO, scrim);
            ui.painter().rect_filled(Rect::from_min_max(Pos2::new(cr.right(), cr.top()), Pos2::new(display_rect.right(), cr.bottom())), CornerRadius::ZERO, scrim);
            ui.painter().rect_stroke(cr, CornerRadius::ZERO, Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);
            let corners = [cr.left_top(), cr.right_top(), cr.right_bottom(), cr.left_bottom()];
            for &cp in &corners {
                ui.painter().circle_filled(cp, 7.5, theme::ACCENT);
            }
            let resp = ui.allocate_rect(display_rect, Sense::click_and_drag());
            let ptr = ui.input(|i| i.pointer.hover_pos());
            if resp.drag_started()
                && let Some(p) = ptr
            {
                self.active_crop_handle = corners.iter().position(|&cp| cp.distance(p) < 20.0);
            }
            if resp.dragged()
                && let (Some(h), Some(p)) = (self.active_crop_handle, ptr)
            {
                let np = to_norm(p);
                let mut nc = self.params.crop;
                match h {
                    0 => { nc[0] = np[0].min(nc[2] - 0.1); nc[1] = np[1].min(nc[3] - 0.1); }
                    1 => { nc[2] = np[0].max(nc[0] + 0.1); nc[1] = np[1].min(nc[3] - 0.1); }
                    2 => { nc[2] = np[0].max(nc[0] + 0.1); nc[3] = np[1].max(nc[1] + 0.1); }
                    _ => { nc[0] = np[0].min(nc[2] - 0.1); nc[3] = np[1].max(nc[1] + 0.1); }
                }
                self.params.crop = nc;
            }
            if resp.drag_stopped() {
                self.active_crop_handle = None;
            }
        }
    }

    /// Bottom Video Timeline Bar (exclusive to video edit mode!).
    pub fn show_bottom_timeline(&mut self, ui: &mut egui::Ui, vp: &VideoPlayer) {
        let snap = vp.snapshot();
        let dur = self.duration_secs.max(0.1);

        // Row 1: Compact transport + Trim/Split controls
        ui.horizontal(|ui| {
            if ui.button(if snap.playing { "Pause" } else { "Play" }).clicked() {
                vp.toggle_play();
            }
            if ui.button("-5s").clicked() {
                vp.skip(-5.0);
            }
            if ui.button("+5s").clicked() {
                vp.skip(5.0);
            }
            if ui.button("‹|").on_hover_text("Prev frame").clicked() {
                vp.step_frame(-1);
            }
            if ui.button("|›").on_hover_text("Next frame").clicked() {
                vp.step_frame(1);
            }
            ui.separator();
            if ui.button("[ Set In").on_hover_text("Set trim start at playhead").clicked() {
                self.params.trim_in = snap.position_secs.clamp(0.0, (self.params.trim_out - 0.2).max(0.0));
            }
            if ui.button("Set Out ]").on_hover_text("Set trim end at playhead").clicked() {
                self.params.trim_out = snap.position_secs.clamp((self.params.trim_in + 0.2).min(dur), dur);
            }
            if ui.button("Split").on_hover_text("Split clip into two segments at playhead").clicked() {
                let t = snap.position_secs;
                if let Some(pos) = self.params.segments.iter().position(|s| t > s.start + 0.25 && t < s.end - 0.25) {
                    let seg = self.params.segments.remove(pos);
                    self.params.segments.insert(pos, TimelineSegment { start: t, end: seg.end, deleted: seg.deleted });
                    self.params.segments.insert(pos, TimelineSegment { start: seg.start, end: t, deleted: seg.deleted });
                }
            }
            if self.params.segments.len() > 1 && ui.button("Merge All").clicked() {
                self.params.segments = vec![TimelineSegment { start: 0.0, end: dur, deleted: false }];
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{} / {}   (Out: ~{})",
                        format_duration_ms((snap.position_secs * 1000.0) as u64),
                        format_duration_ms((dur * 1000.0) as u64),
                        format_duration_ms((self.params.estimated_output_secs() * 1000.0) as u64),
                    ))
                    .monospace()
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
                );
            });
        });

        ui.add_space(6.0);

        // Row 2: Visual Filmstrip Timeline Track + Trim handles + Split segment toggles + Playhead
        let track_w = ui.available_width().max(240.0);
        let track_h = 54.0;
        let (track_rect, track_resp) = ui.allocate_exact_size(Vec2::new(track_w, track_h), Sense::click_and_drag());
        ui.painter().rect_filled(track_rect, CornerRadius::same(10), theme::BG_ELEVATED);

        // Draw filmstrip thumbnail frames
        let n = self.strip_frames.len().max(1);
        let seg_w = track_w / n as f32;
        for (i, tex_opt) in self.strip_frames.iter().enumerate() {
            let fr = Rect::from_min_size(
                Pos2::new(track_rect.left() + i as f32 * seg_w, track_rect.top() + 3.0),
                Vec2::new(seg_w, track_h - 6.0),
            );
            if let Some(tex) = tex_opt {
                egui::Image::from_texture((tex.id(), fr.size())).paint_at(ui, fr);
            }
        }

        // Shade deleted split segments (click segment header pill to toggle delete/restore!)
        let mut toggle_seg_idx = None;
        for (si, seg) in self.params.segments.iter().enumerate() {
            let x0 = track_rect.left() + (seg.start / dur) as f32 * track_w;
            let x1 = track_rect.left() + (seg.end / dur) as f32 * track_w;
            let sr = Rect::from_min_max(Pos2::new(x0, track_rect.top()), Pos2::new(x1, track_rect.bottom()));
            if seg.deleted {
                ui.painter().rect_filled(sr, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(120, 20, 20, 165));
                ui.painter().text(sr.center(), Align2::CENTER_CENTER, "CUT", FontId::proportional(11.0), Color32::WHITE);
            }
            if si > 0 {
                ui.painter().line_segment(
                    [Pos2::new(x0, track_rect.top()), Pos2::new(x0, track_rect.bottom())],
                    Stroke::new(2.0, Color32::WHITE),
                );
            }
        }
        // Shade outside Trim In / Trim Out
        let in_x = track_rect.left() + (self.params.trim_in / dur) as f32 * track_w;
        let out_x = track_rect.left() + (self.params.trim_out / dur) as f32 * track_w;
        let dim = Color32::from_rgba_unmultiplied(0, 0, 0, 170);
        ui.painter().rect_filled(Rect::from_min_max(track_rect.min, Pos2::new(in_x, track_rect.bottom())), CornerRadius::same(10), dim);
        ui.painter().rect_filled(Rect::from_min_max(Pos2::new(out_x, track_rect.top()), track_rect.max), CornerRadius::same(10), dim);
        // Active trim handles
        ui.painter().rect_filled(Rect::from_min_size(Pos2::new(in_x - 3.0, track_rect.top()), Vec2::new(6.0, track_h)), CornerRadius::same(3), theme::ACCENT);
        ui.painter().rect_filled(Rect::from_min_size(Pos2::new(out_x - 3.0, track_rect.top()), Vec2::new(6.0, track_h)), CornerRadius::same(3), theme::ACCENT);

        // Playhead line
        let ph_x = track_rect.left() + (snap.position_secs / dur).clamp(0.0, 1.0) as f32 * track_w;
        ui.painter().line_segment(
            [Pos2::new(ph_x, track_rect.top() - 4.0), Pos2::new(ph_x, track_rect.bottom() + 4.0)],
            Stroke::new(2.5, Color32::WHITE),
        );
        ui.painter().circle_filled(Pos2::new(ph_x, track_rect.top()), 4.5, Color32::WHITE);

        // Scrub playhead by clicking/dragging timeline
        if (track_resp.clicked() || track_resp.dragged())
            && let Some(p) = ui.input(|i| i.pointer.hover_pos())
        {
            let frac = ((p.x - track_rect.left()) / track_w).clamp(0.0, 1.0) as f64;
            vp.seek(frac * dur);
        }
        // Right-click a segment to cut/restore it!
        if track_resp.secondary_clicked()
            && let Some(p) = ui.input(|i| i.pointer.hover_pos())
        {
            let t = ((p.x - track_rect.left()) / track_w).clamp(0.0, 1.0) as f64 * dur;
            toggle_seg_idx = self.params.segments.iter().position(|s| t >= s.start && t <= s.end);
        }
        if let Some(si) = toggle_seg_idx {
            let active_count = self.params.segments.iter().filter(|s| !s.deleted).count();
            if self.params.segments[si].deleted || active_count > 1 {
                self.params.segments[si].deleted = !self.params.segments[si].deleted;
            }
        }

        // Row 3: Audio Track Status Bar
        ui.horizontal(|ui| {
            let orig_lbl = if !self.has_audio {
                "Original: No audio stream".to_string()
            } else if self.params.mute_orig || self.params.audio_mix_mode == AudioMixMode::Replace && self.params.extra_audio_path.is_some() {
                "Original audio: Muted".to_string()
            } else {
                format!("Original audio: {}%", (self.params.orig_volume * 100.0).round())
            };
            ui.label(egui::RichText::new(orig_lbl).size(11.0).color(theme::TEXT_MUTED));
            if let Some(ref ap) = self.params.extra_audio_path {
                ui.label(
                    egui::RichText::new(format!(
                        "  +  Track ({:?}): {}",
                        self.params.audio_mix_mode,
                        ap.file_name().unwrap_or_default().to_string_lossy()
                    ))
                    .size(11.0)
                    .color(theme::ACCENT),
                );
            }
            if self.params.segments.len() > 1 {
                ui.label(
                    egui::RichText::new("  ·  Right-click segment to Cut / Restore")
                        .size(10.5)
                        .color(theme::TEXT_MUTED),
                );
            }
        });
    }

    /// Right-Side Complete Video Editor Inspector Panel.
    pub fn show_right_panel(&mut self, ui: &mut egui::Ui) -> Option<VideoEditorOutput> {
        let ctx = ui.ctx().clone();
        let bg_out = self.poll_bg(&ctx);
        let mut out = bg_out;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Edit Video")
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::tonal_button(ui, "✕").clicked() {
                    self.export_cancel.store(true, Ordering::Relaxed);
                    out = Some(VideoEditorOutput::Closed);
                }
            });
        });
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            for (t, icon, lbl) in [
                (VideoEditTab::Crop, Icon::Crop, "Crop"),
                (VideoEditTab::Speed, Icon::Videos, "Speed"),
                (VideoEditTab::Audio, Icon::Sliders, "Audio"),
                (VideoEditTab::Color, Icon::Sliders, "Color"),
                (VideoEditTab::Filters, Icon::Filter, "Filters"),
                (VideoEditTab::Effects, Icon::Sparkle, "FX"),
                (VideoEditTab::Export, Icon::Drive, "Export"),
            ] {
                let _ = icon;
                if theme::chip_button(ui, self.tab == t, lbl).clicked() {
                    self.tab = t;
                }
            }
        });
        ui.separator();

        egui::ScrollArea::vertical()
            .id_salt("video_editor_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| match self.tab {
                VideoEditTab::Crop => self.draw_crop_tab(ui),
                VideoEditTab::Speed => self.draw_speed_tab(ui),
                VideoEditTab::Audio => self.draw_audio_tab(ui),
                VideoEditTab::Color => self.draw_color_tab(ui),
                VideoEditTab::Filters => self.draw_filters_tab(ui, &ctx),
                VideoEditTab::Effects => self.draw_effects_tab(ui),
                VideoEditTab::Export => self.draw_export_tab(ui, &ctx),
            });

        out
    }

    fn draw_crop_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Drag corners on the video preview to crop.").size(12.0).color(theme::TEXT_MUTED));
        ui.add_space(6.0);
        let orig_aspect = self.src_width.max(1) as f32 / self.src_height.max(1) as f32;
        ui.horizontal_wrapped(|ui| {
            for asp in CropAspect::ALL {
                if theme::chip_button(ui, self.params.aspect == *asp, asp.label()).clicked() {
                    self.params.aspect = *asp;
                    if let Some(target_r) = asp.value(orig_aspect) {
                        let (mut cw, mut ch) = (1.0f32, 1.0f32);
                        if orig_aspect > target_r {
                            cw = (target_r / orig_aspect).clamp(0.15, 1.0);
                        } else {
                            ch = (orig_aspect / target_r).clamp(0.15, 1.0);
                        }
                        self.params.crop = [(1.0 - cw) * 0.5, (1.0 - ch) * 0.5, (1.0 + cw) * 0.5, (1.0 + ch) * 0.5];
                    }
                }
            }
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("↺ -90°").clicked() {
                self.params.rotation_steps = (self.params.rotation_steps + 3) % 4;
            }
            if ui.button("↻ +90°").clicked() {
                self.params.rotation_steps = (self.params.rotation_steps + 1) % 4;
            }
            if ui.selectable_label(self.params.flip_h, "Flip H").clicked() {
                self.params.flip_h = !self.params.flip_h;
            }
            if ui.selectable_label(self.params.flip_v, "Flip V").clicked() {
                self.params.flip_v = !self.params.flip_v;
            }
        });
        ui.add_space(8.0);
        if ui.button("Reset Crop & Transform").clicked() {
            self.params.crop = [0.0, 0.0, 1.0, 1.0];
            self.params.aspect = CropAspect::Free;
            self.params.rotation_steps = 0;
            self.params.flip_h = false;
            self.params.flip_v = false;
        }
    }

    fn draw_speed_tab(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.params.speed_curve_enabled, "Enable Speed Curve (Speed Ramp)");
        ui.add_space(6.0);

        if !self.params.speed_curve_enabled {
            vslider(ui, "Speed", &mut self.params.constant_speed, 0.25..=8.0, "x");
            ui.horizontal_wrapped(|ui| {
                for sp in [0.25f32, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 4.0, 8.0] {
                    if ui
                        .selectable_label((self.params.constant_speed - sp).abs() < 0.01, format!("{sp}x"))
                        .clicked()
                    {
                        self.params.constant_speed = sp;
                    }
                }
            });
        } else {
            ui.label(egui::RichText::new("Drag any of the 5 dots to sculpt speed over time (0.25× – 4.0×)").size(11.5).color(theme::TEXT_MUTED));
            ui.add_space(6.0);
            // Interactive Speed Curve Graph!
            let gw = ui.available_width().max(220.0);
            let gh = 148.0;
            let (grect, gresp) = ui.allocate_exact_size(Vec2::new(gw, gh), Sense::click_and_drag());
            ui.painter().rect_filled(grect, CornerRadius::same(12), theme::BG_ELEVATED);
            // Horizontal reference line for 1.0x
            let y_for_speed = |s: f32| -> f32 {
                let norm = ((s.clamp(0.25, 4.0) - 0.25) / 3.75).clamp(0.0, 1.0);
                grect.bottom() - 14.0 - norm * (gh - 28.0)
            };
            let speed_for_y = |y: f32| -> f32 {
                let norm = ((grect.bottom() - 14.0 - y) / (gh - 28.0)).clamp(0.0, 1.0);
                0.25 + norm * 3.75
            };
            let y1x = y_for_speed(1.0);
            ui.painter().line_segment(
                [Pos2::new(grect.left() + 8.0, y1x), Pos2::new(grect.right() - 8.0, y1x)],
                Stroke::new(1.0, theme::BORDER_STRONG),
            );
            ui.painter().text(Pos2::new(grect.left() + 10.0, y1x - 8.0), Align2::LEFT_BOTTOM, "1.0×", FontId::proportional(10.0), theme::TEXT_MUTED);

            let pts: Vec<Pos2> = (0..5)
                .map(|i| {
                    let x = grect.left() + 18.0 + (i as f32 / 4.0) * (gw - 36.0);
                    Pos2::new(x, y_for_speed(self.params.curve_points[i]))
                })
                .collect();
            ui.painter().add(egui::Shape::line(pts.clone(), Stroke::new(2.5, theme::ACCENT)));
            for (i, &pt) in pts.iter().enumerate() {
                ui.painter().circle_filled(pt, 7.0, theme::ACCENT);
                ui.painter().circle_stroke(pt, 7.0, Stroke::new(1.5, theme::BG_BASE));
                ui.painter().text(
                    Pos2::new(pt.x, pt.y - 12.0),
                    Align2::CENTER_BOTTOM,
                    format!("{:.1}×", self.params.curve_points[i]),
                    FontId::proportional(9.5),
                    theme::TEXT_PRIMARY,
                );
                let _ = i;
            }
            if gresp.drag_started()
                && let Some(p) = ui.input(|i| i.pointer.hover_pos())
            {
                self.active_curve_drag = pts.iter().position(|&cp| cp.distance(p) < 22.0);
            }
            if gresp.dragged()
                && let (Some(idx), Some(p)) = (self.active_curve_drag, ui.input(|i| i.pointer.hover_pos()))
            {
                self.params.curve_points[idx] = (speed_for_y(p.y) * 20.0).round() / 20.0;
            }
            if gresp.drag_stopped() {
                self.active_curve_drag = None;
            }

            ui.add_space(6.0);
            ui.label(egui::RichText::new("Curve Presets").size(12.0).color(theme::TEXT_MUTED));
            ui.horizontal_wrapped(|ui| {
                for &pr in SpeedCurvePreset::ALL {
                    if ui.small_button(pr.label()).clicked() {
                        self.params.curve_points = pr.points();
                    }
                }
            });
        }

        ui.add_space(10.0);
        ui.separator();
        ui.checkbox(&mut self.params.reverse_video, "Reverse video playback");
        ui.checkbox(&mut self.params.smooth_slow_mo, "Smooth frame blend for slow-mo");
    }

    fn draw_audio_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Original Audio").size(13.5).strong().color(theme::ACCENT));
        ui.checkbox(&mut self.params.mute_orig, "Mute original audio");
        if !self.params.mute_orig {
            let mut pct = self.params.orig_volume * 100.0;
            if vslider(ui, "Volume", &mut pct, 0.0..=200.0, "%") {
                self.params.orig_volume = pct / 100.0;
            }
        }
        vslider(ui, "Fade In", &mut self.params.audio_fade_in, 0.0..=5.0, "s");
        vslider(ui, "Fade Out", &mut self.params.audio_fade_out, 0.0..=5.0, "s");

        ui.add_space(10.0);
        ui.separator();
        ui.label(egui::RichText::new("Change / Mix Music Track").size(13.5).strong().color(theme::ACCENT));
        ui.horizontal(|ui| {
            if ui.button("Browse Audio File…").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .add_filter("Audio", &["mp3", "wav", "m4a", "aac", "flac", "ogg", "opus"])
                    .pick_file()
            {
                self.params.extra_audio_path = Some(p);
            }
            if self.params.extra_audio_path.is_some() && ui.button("Remove").clicked() {
                self.params.extra_audio_path = None;
            }
        });
        if let Some(ref ap) = self.params.extra_audio_path {
            ui.label(
                egui::RichText::new(ap.file_name().unwrap_or_default().to_string_lossy())
                    .size(12.0)
                    .color(theme::SUCCESS_GREEN),
            );
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.params.audio_mix_mode, AudioMixMode::Replace, "Replace Original");
                ui.selectable_value(&mut self.params.audio_mix_mode, AudioMixMode::Mix, "Mix Together");
            });
            let mut mpct = self.params.extra_audio_volume * 100.0;
            if vslider(ui, "Music Vol", &mut mpct, 0.0..=200.0, "%") {
                self.params.extra_audio_volume = mpct / 100.0;
            }
            vslider(ui, "Start Offset", &mut self.params.extra_audio_offset, 0.0..=120.0, "s");
            ui.checkbox(&mut self.params.loop_extra_audio, "Loop audio if shorter than video");
        }

        ui.add_space(10.0);
        ui.separator();
        ui.label(egui::RichText::new("Audio Enhancement").size(13.5).strong().color(theme::ACCENT));
        ui.checkbox(&mut self.params.audio_denoise, "Noise reduction (afftdn)");
        ui.checkbox(&mut self.params.audio_normalize, "Normalize loudness (EBU R128)");
        vslider(ui, "Bass EQ", &mut self.params.bass_db, -12.0..=12.0, "dB");
        vslider(ui, "Treble EQ", &mut self.params.treble_db, -12.0..=12.0, "dB");
        vslider(ui, "Pitch Shift", &mut self.params.pitch_semi, -12.0..=12.0, "st");
    }

    fn draw_color_tab(&mut self, ui: &mut egui::Ui) {
        let p = &mut self.params;
        vslider(ui, "Brightness", &mut p.brightness, -100.0..=100.0, "");
        vslider(ui, "Contrast", &mut p.contrast, -100.0..=100.0, "");
        vslider(ui, "Saturation", &mut p.saturation, -100.0..=100.0, "");
        vslider(ui, "Warmth", &mut p.warmth, -100.0..=100.0, "");
        vslider(ui, "Tint", &mut p.tint, -100.0..=100.0, "");
        vslider(ui, "Highlights", &mut p.highlights, -100.0..=100.0, "");
        vslider(ui, "Shadows", &mut p.shadows, -100.0..=100.0, "");
        vslider(ui, "Hue Shift", &mut p.hue_deg, -180.0..=180.0, "°");
        vslider(ui, "Sharpen", &mut p.sharpen, 0.0..=100.0, "");
        vslider(ui, "Denoise", &mut p.denoise, 0.0..=100.0, "");
        vslider(ui, "Vignette", &mut p.vignette, -100.0..=100.0, "");
        ui.add_space(6.0);
        if ui.button("Reset Color").clicked() {
            p.brightness = 0.0;
            p.contrast = 0.0;
            p.saturation = 0.0;
            p.warmth = 0.0;
            p.tint = 0.0;
            p.highlights = 0.0;
            p.shadows = 0.0;
            p.hue_deg = 0.0;
            p.sharpen = 0.0;
            p.denoise = 0.0;
            p.vignette = 0.0;
        }
    }

    fn draw_filters_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        vslider(ui, "Intensity", &mut self.params.filter_intensity, 0.0..=1.0, "");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for &cat in FilterCategory::ALL {
                if theme::chip_button(ui, self.filter_category == cat, cat.label()).clicked() {
                    self.filter_category = cat;
                }
            }
        });
        ui.add_space(6.0);

        let visible: Vec<usize> = (0..FILTERS.len())
            .filter(|&i| self.filter_category == FilterCategory::All || FILTERS[i].category == self.filter_category || i == 0)
            .collect();

        let cols = 3usize;
        let gap = 8.0;
        let card_w = ((ui.available_width().max(220.0) - gap * (cols - 1) as f32) / cols as f32).floor();
        for chunk in visible.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &idx in chunk {
                    let active = self.params.filter_idx == idx;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, card_w * 0.65 + 18.0), Sense::click());
                    let tr = Rect::from_min_size(rect.min, Vec2::new(card_w, card_w * 0.65));
                    if let Some(tex) = self.ensure_swatch(idx, ctx) {
                        egui::Image::from_texture((tex.id(), tr.size()))
                            .corner_radius(CornerRadius::same(8))
                            .paint_at(ui, tr);
                    } else {
                        ui.painter().rect_filled(tr, CornerRadius::same(8), theme::BG_CHIP);
                    }
                    if active {
                        ui.painter().rect_stroke(tr, CornerRadius::same(8), Stroke::new(2.2, theme::ACCENT), StrokeKind::Inside);
                    }
                    ui.painter().text(
                        Pos2::new(rect.center().x, tr.bottom() + 9.0),
                        Align2::CENTER_CENTER,
                        FILTERS[idx].name,
                        FontId::proportional(10.0),
                        if active { theme::ACCENT } else { theme::TEXT_SECONDARY },
                    );
                    if resp.clicked() {
                        self.params.filter_idx = idx;
                    }
                }
            });
            ui.add_space(4.0);
        }
    }

    fn draw_effects_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Text Overlay / Watermark").size(13.5).strong().color(theme::ACCENT));
        ui.text_edit_singleline(&mut self.params.text_overlay);
        if !self.params.text_overlay.is_empty() {
            ui.horizontal(|ui| {
                ui.label("Color:");
                ui.color_edit_button_srgb(&mut self.params.text_color);
                ui.checkbox(&mut self.params.text_bg_box, "Box");
            });
            let mut sz = self.params.text_size as f32;
            if vslider(ui, "Size", &mut sz, 16.0..=120.0, "px") {
                self.params.text_size = sz as u32;
            }
            vslider(ui, "Vertical Pos", &mut self.params.text_pos_y, 0.05..=0.95, "");
            vslider(ui, "Show From", &mut self.params.text_start, 0.0..=self.duration_secs as f32, "s");
            vslider(ui, "Show Until", &mut self.params.text_end, 0.0..=self.duration_secs as f32, "s");
            ui.label(egui::RichText::new("(0 = show through entire clip)").size(10.5).color(theme::TEXT_MUTED));
        }

        ui.add_space(10.0);
        ui.separator();
        ui.label(egui::RichText::new("Cinematic Effects").size(13.5).strong().color(theme::ACCENT));
        vslider(ui, "Fade In (black)", &mut self.params.video_fade_in, 0.0..=5.0, "s");
        vslider(ui, "Fade Out (black)", &mut self.params.video_fade_out, 0.0..=5.0, "s");
        vslider(ui, "Film Grain", &mut self.params.film_grain, 0.0..=100.0, "");
        ui.checkbox(&mut self.params.letterbox, "Cinema Letterbox (2.39:1 bars)");
        ui.checkbox(&mut self.params.stabilize, "Stabilize camera shake (deshake)");
        ui.checkbox(&mut self.params.mirror_split, "Mirror split effect");
    }

    fn draw_export_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(egui::RichText::new("Export Settings").size(14.0).strong().color(theme::ACCENT));

        egui::ComboBox::from_id_salt("vid_codec_combo")
            .selected_text(self.params.codec.label())
            .show_ui(ui, |ui| {
                for c in [
                    VideoCodecPreset::H264Mp4,
                    VideoCodecPreset::HevcMp4,
                    VideoCodecPreset::Av1Mp4,
                    VideoCodecPreset::WebmVp9,
                    VideoCodecPreset::Gif,
                ] {
                    if ui.selectable_label(self.params.codec == c, c.label()).clicked() {
                        self.params.codec = c;
                        self.output_path = default_output_path(&self.source_path, c.ext());
                    }
                }
            });

        egui::ComboBox::from_id_salt("vid_res_combo")
            .selected_text(format!("Resolution: {}", self.params.resolution.label()))
            .show_ui(ui, |ui| {
                for r in [
                    VideoResolutionPreset::Source,
                    VideoResolutionPreset::Uhd4K,
                    VideoResolutionPreset::Fhd1080,
                    VideoResolutionPreset::Hd720,
                    VideoResolutionPreset::Sd480,
                ] {
                    ui.selectable_value(&mut self.params.resolution, r, r.label());
                }
            });

        egui::ComboBox::from_id_salt("vid_fps_combo")
            .selected_text(if self.params.fps_out == 0 {
                "FPS: Source".to_string()
            } else {
                format!("FPS: {}", self.params.fps_out)
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.params.fps_out, 0, "Source");
                for fps in [24, 30, 60] {
                    ui.selectable_value(&mut self.params.fps_out, fps, format!("{fps} fps"));
                }
            });

        let mut crf = self.params.crf as f32;
        if vslider(ui, "Quality (CRF)", &mut crf, 16.0..=32.0, "") {
            self.params.crf = crf.round() as u32;
        }
        ui.label(egui::RichText::new("Lower CRF = higher quality & larger file").size(10.5).color(theme::TEXT_MUTED));

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Output:").size(12.0).color(theme::TEXT_MUTED));
            if ui.button("Choose…").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .set_file_name(
                        self.output_path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                    )
                    .save_file()
            {
                self.output_path = p;
            }
        });
        ui.label(egui::RichText::new(self.output_path.to_string_lossy()).monospace().size(11.0).color(theme::TEXT_SECONDARY));

        ui.add_space(10.0);
        if self.export_running {
            ui.add(egui::ProgressBar::new(self.export_progress).show_percentage());
            ui.label(egui::RichText::new(&self.export_status).size(11.5).color(theme::ACCENT));
            if ui.button("Cancel Export").clicked() {
                self.export_cancel.store(true, Ordering::Relaxed);
                self.export_status = "Cancelling…".to_string();
            }
        } else {
            if theme::primary_button(ui, "Export Video", ui.available_width()).clicked() {
                self.start_export(ctx.clone());
            }
            if !self.export_status.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(&self.export_status)
                        .size(11.5)
                        .color(if self.last_exported_path.is_some() {
                            theme::SUCCESS_GREEN
                        } else {
                            theme::DANGER_RED
                        }),
                );
            }
            if let Some(ref lp) = self.last_exported_path
                && ui.button("Show Exported File in Explorer").clicked()
            {
                #[cfg(windows)]
                let _ = std::process::Command::new("explorer.exe")
                    .args(["/select,", &lp.to_string_lossy()])
                    .spawn();
            }
        }
    }

    fn start_export(&mut self, ctx: egui::Context) {
        let Some(ffmpeg) = decoder::codecs().ffmpeg.clone() else {
            self.export_status = "FFmpeg not found!".to_string();
            return;
        };
        let src = self.source_path.clone();
        let dst = self.output_path.clone();
        let params = self.params.clone();
        let has_audio = self.has_audio;
        let duration_secs = self.duration_secs;
        let cancel = Arc::new(AtomicBool::new(false));
        self.export_cancel = Arc::clone(&cancel);
        self.export_running = true;
        self.export_progress = 0.0;
        self.export_status = "Starting FFmpeg export…".to_string();
        self.export_started = Some(Instant::now());
        self.last_exported_path = None;
        let tx = self.bg_tx.clone();

        std::thread::Builder::new()
            .name("lipi-vexport".into())
            .spawn(move || {
                let res = run_ffmpeg_export(&ffmpeg, &src, &dst, &params, has_audio, duration_secs, &cancel, &tx, &ctx);
                let _ = tx.send(BgMsg::ExportDone(res));
                ctx.request_repaint();
            })
            .ok();
    }
}

fn vslider(ui: &mut egui::Ui, label: &str, val: &mut f32, range: std::ops::RangeInclusive<f32>, unit: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_sized([104.0, 20.0], egui::Label::new(egui::RichText::new(label).size(12.0).color(theme::TEXT_SECONDARY)));
        let sw = (ui.available_width() - 48.0).max(60.0);
        if ui.add_sized([sw, 18.0], egui::Slider::new(val, range).show_value(false)).changed() {
            changed = true;
        }
        ui.label(egui::RichText::new(format!("{:.1}{unit}", *val)).monospace().size(10.5).color(theme::TEXT_MUTED));
    });
    changed
}

fn default_output_path(src: &Path, ext: &str) -> PathBuf {
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "video".to_string());
    let candidate = parent.join(format!("{stem}_edited.{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    for i in 2..999 {
        let c = parent.join(format!("{stem}_edited_{i}.{ext}"));
        if !c.exists() {
            return c;
        }
    }
    candidate
}

fn build_atempo_chain(speed: f32) -> String {
    let mut s = speed.clamp(0.125, 8.0) as f64;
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

fn escape_ffmpeg_path(p: &Path) -> String {
    p.to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:")
        .replace('\'', "\\'")
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_ffmpeg_export(
    ffmpeg: &Path,
    src: &Path,
    dst: &Path,
    p: &VideoEditParams,
    has_audio: bool,
    duration_secs: f64,
    cancel: &AtomicBool,
    tx: &crossbeam_channel::Sender<BgMsg>,
    ctx: &egui::Context,
) -> Result<PathBuf, String> {
    // Generate pixel-identical 3D `.cube` LUT if any color adjustment or mobile filter is active!
    let mut lut_temp: Option<PathBuf> = None;
    if p.has_color_or_filter() {
        let lut_path = std::env::temp_dir().join(format!("lipi_lut_{}.cube", std::process::id()));
        filters::write_cube_lut_3d(&lut_path, 17, |r, g, b| p.eval_color_rgb(r, g, b))
            .map_err(|e| format!("Failed to write LUT: {e}"))?;
        lut_temp = Some(lut_path);
    }

    // Collect active non-deleted segments clipped to [trim_in, trim_out].
    let mut active_segs: Vec<(f64, f64)> = p
        .segments
        .iter()
        .filter(|s| !s.deleted)
        .map(|s| (s.start.max(p.trim_in), s.end.min(p.trim_out)))
        .filter(|(s, e)| *e > *s + 0.05)
        .collect();
    if active_segs.is_empty() {
        active_segs.push((p.trim_in, p.trim_out.max(p.trim_in + 0.1)));
    }
    let est_out = p.estimated_output_secs().max(0.2);

    let mut fc_parts: Vec<String> = Vec::new();
    let keep_orig_audio = has_audio && !p.mute_orig && !(p.extra_audio_path.is_some() && p.audio_mix_mode == AudioMixMode::Replace);

    // Build segment trim + optional speed curve + concat!
    let mut concat_inputs = String::new();
    let mut seg_count = 0usize;

    if p.speed_curve_enabled && active_segs.len() == 1 {
        let (ts, te) = active_segs[0];
        let span = (te - ts).max(0.2);
        // Split clip into 4 sub-ranges matching the 5 speed-curve control points.
        for k in 0..4 {
            let s0 = ts + span * (k as f64 / 4.0);
            let s1 = ts + span * ((k + 1) as f64 / 4.0);
            let sp = ((p.curve_points[k] + p.curve_points[k + 1]) * 0.5).clamp(0.25, 4.0);
            fc_parts.push(format!("[0:v]trim={s0:.3}:{s1:.3},setpts=(PTS-STARTPTS)/{sp:.4}[vs{k}]"));
            if keep_orig_audio {
                fc_parts.push(format!("[0:a]atrim={s0:.3}:{s1:.3},asetpts=PTS-STARTPTS,{}[as{k}]", build_atempo_chain(sp)));
                concat_inputs.push_str(&format!("[vs{k}][as{k}]"));
            } else {
                concat_inputs.push_str(&format!("[vs{k}]"));
            }
            seg_count += 1;
        }
    } else {
        for (i, &(s0, s1)) in active_segs.iter().enumerate() {
            let sp = p.constant_speed.clamp(0.25, 8.0);
            fc_parts.push(format!("[0:v]trim={s0:.3}:{s1:.3},setpts=(PTS-STARTPTS)/{sp:.4}[vs{i}]"));
            if keep_orig_audio {
                fc_parts.push(format!("[0:a]atrim={s0:.3}:{s1:.3},asetpts=PTS-STARTPTS,{}[as{i}]", build_atempo_chain(sp)));
                concat_inputs.push_str(&format!("[vs{i}][as{i}]"));
            } else {
                concat_inputs.push_str(&format!("[vs{i}]"));
            }
            seg_count += 1;
        }
    }

    if seg_count > 1 {
        if keep_orig_audio {
            fc_parts.push(format!("{concat_inputs}concat=n={seg_count}:v=1:a=1[vc][ac]"));
        } else {
            fc_parts.push(format!("{concat_inputs}concat=n={seg_count}:v=1:a=0[vc]"));
        }
    } else if keep_orig_audio {
        fc_parts.push("[vs0]null[vc]".to_string());
        fc_parts.push("[as0]anull[ac]".to_string());
    } else {
        fc_parts.push("[vs0]null[vc]".to_string());
    }

    // Video filter chain!
    let mut vfs: Vec<String> = Vec::new();
    match p.rotation_steps.rem_euclid(4) {
        1 => vfs.push("transpose=1".to_string()),
        2 => vfs.push("transpose=1,transpose=1".to_string()),
        3 => vfs.push("transpose=2".to_string()),
        _ => {}
    }
    if p.flip_h {
        vfs.push("hflip".to_string());
    }
    if p.flip_v {
        vfs.push("vflip".to_string());
    }
    if p.crop[0] > 0.005 || p.crop[1] > 0.005 || p.crop[2] < 0.995 || p.crop[3] < 0.995 {
        let cw = (p.crop[2] - p.crop[0]).clamp(0.1, 1.0);
        let ch = (p.crop[3] - p.crop[1]).clamp(0.1, 1.0);
        vfs.push(format!("crop=trunc(iw*{cw:.4}/2)*2:trunc(ih*{ch:.4}/2)*2:iw*{:.4}:ih*{:.4}", p.crop[0], p.crop[1]));
    }
    if p.mirror_split {
        vfs.push("crop=iw/2:ih:0:0,split[ml][mr];[mr]hflip[mrf];[ml][mrf]hstack".to_string());
    }
    if p.stabilize {
        vfs.push("deshake".to_string());
    }
    if p.reverse_video {
        vfs.push("reverse".to_string());
    }
    if p.smooth_slow_mo && p.constant_speed < 0.95 {
        vfs.push("tblend=all_mode=average".to_string());
    }
    if let Some(ref lp) = lut_temp {
        vfs.push(format!("lut3d=file='{}'", escape_ffmpeg_path(lp)));
    }
    if p.denoise > 0.5 {
        let st = (p.denoise / 100.0) * 6.0;
        vfs.push(format!("hqdn3d={st:.1}:{st:.1}:4:4"));
    }
    if p.sharpen > 0.5 {
        let amt = (p.sharpen / 100.0) * 1.5;
        vfs.push(format!("unsharp=5:5:{amt:.2}:5:5:0.0"));
    }
    if p.vignette.abs() > 0.5 {
        let ang = (p.vignette.abs() / 100.0) * 0.7;
        vfs.push(format!("vignette=angle={ang:.3}:mode={}", if p.vignette >= 0.0 { "forward" } else { "backward" }));
    }
    if p.film_grain > 0.5 {
        let gs = (p.film_grain / 100.0) * 18.0;
        vfs.push(format!("noise=alls={gs:.1}:allf=t+u"));
    }
    if p.letterbox {
        vfs.push("drawbox=x=0:y=0:w=iw:h=max(0\\,(ih-iw/2.39)/2):color=black:t=fill,drawbox=x=0:y=ih-max(0\\,(ih-iw/2.39)/2):w=iw:h=max(0\\,(ih-iw/2.39)/2):color=black:t=fill".to_string());
    }
    if !p.text_overlay.trim().is_empty() {
        let escaped_txt = p.text_overlay.replace('\\', "\\\\").replace('\'', "\\'").replace(':', "\\:");
        let col_hex = format!("0x{:02X}{:02X}{:02X}", p.text_color[0], p.text_color[1], p.text_color[2]);
        let box_s = if p.text_bg_box { ":box=1:boxcolor=black@0.6:boxborderw=8" } else { "" };
        let en = if p.text_end > p.text_start && p.text_end > 0.1 {
            format!(":enable='between(t,{:.2},{:.2})'", p.text_start, p.text_end)
        } else {
            String::new()
        };
        let win_font = [r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\arial.ttf"]
            .iter()
            .find(|fp| Path::new(fp).is_file())
            .map(|fp| format!(":fontfile='{}'", escape_ffmpeg_path(Path::new(fp))))
            .unwrap_or_default();
        vfs.push(format!(
            "drawtext=text='{escaped_txt}'{win_font}:fontsize={}:fontcolor={col_hex}:x=(w-text_w)/2:y=h*{:.3}-text_h/2{box_s}{en}",
            p.text_size, p.text_pos_y
        ));
    }
    if p.video_fade_in > 0.05 {
        vfs.push(format!("fade=t=in:st=0:d={:.2}", p.video_fade_in));
    }
    if p.video_fade_out > 0.05 && est_out > p.video_fade_out as f64 {
        vfs.push(format!("fade=t=out:st={:.2}:d={:.2}", est_out - p.video_fade_out as f64, p.video_fade_out));
    }
    if let Some(mh) = p.resolution.max_height() {
        vfs.push(format!("scale=-2:'min({mh},ih)'"));
    } else {
        vfs.push("scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string());
    }
    if p.fps_out > 0 {
        vfs.push(format!("fps={}", p.fps_out));
    }

    if p.mirror_split {
        // Mirror split uses labeled internal pads; attach cleanly directly after [vc]
        let rest: Vec<String> = vfs.into_iter().filter(|f| !f.starts_with("crop=iw/2:ih")).collect();
        fc_parts.push("[vc]crop=iw/2:ih:0:0,split[ml][mr];[mr]hflip[mrf];[ml][mrf]hstack[vm]".to_string());
        fc_parts.push(format!("[vm]{}[vout]", rest.join(",")));
    } else {
        fc_parts.push(format!("[vc]{}[vout]", vfs.join(",")));
    }

    // Audio chain (original + optional replacement/mixed music track + EQ/denoise/normalize/pitch/fades!)
    let mut extra_audio_input: Option<PathBuf> = None;
    let mut has_final_audio = false;
    if p.codec != VideoCodecPreset::Gif {
        let mut af_common: Vec<String> = Vec::new();
        if p.reverse_video {
            af_common.push("areverse".to_string());
        }
        if p.audio_denoise {
            af_common.push("afftdn".to_string());
        }
        if p.bass_db.abs() > 0.2 {
            af_common.push(format!("equalizer=f=100:t=h:w=120:g={:.1}", p.bass_db));
        }
        if p.treble_db.abs() > 0.2 {
            af_common.push(format!("equalizer=f=8000:t=h:w=2000:g={:.1}", p.treble_db));
        }
        if p.pitch_semi.abs() > 0.1 {
            let ratio = 2.0f64.powf(p.pitch_semi as f64 / 12.0);
            af_common.push(format!("asetrate=48000*{ratio:.4},aresample=48000,{}", build_atempo_chain((1.0 / ratio) as f32)));
        }
        if p.audio_normalize {
            af_common.push("loudnorm".to_string());
        }
        if p.audio_fade_in > 0.05 {
            af_common.push(format!("afade=t=in:st=0:d={:.2}", p.audio_fade_in));
        }
        if p.audio_fade_out > 0.05 && est_out > p.audio_fade_out as f64 {
            af_common.push(format!("afade=t=out:st={:.2}:d={:.2}", est_out - p.audio_fade_out as f64, p.audio_fade_out));
        }

        if let Some(ref extra_p) = p.extra_audio_path {
            extra_audio_input = Some(extra_p.clone());
            let mus_filter = format!(
                "[1:a]atrim=start={:.2},asetpts=PTS-STARTPTS,volume={:.3},atrim=0:{:.3}[amus]",
                p.extra_audio_offset, p.extra_audio_volume, est_out
            );
            fc_parts.push(mus_filter);
            if keep_orig_audio && p.audio_mix_mode == AudioMixMode::Mix {
                fc_parts.push(format!("[ac]volume={:.3}[aorig]", p.orig_volume));
                if af_common.is_empty() {
                    fc_parts.push("[aorig][amus]amix=inputs=2:duration=shortest:normalize=0[aout]".to_string());
                } else {
                    fc_parts.push(format!("[aorig][amus]amix=inputs=2:duration=shortest:normalize=0,{}[aout]", af_common.join(",")));
                }
            } else if af_common.is_empty() {
                fc_parts.push("[amus]anull[aout]".to_string());
            } else {
                fc_parts.push(format!("[amus]{}[aout]", af_common.join(",")));
            }
            has_final_audio = true;
        } else if keep_orig_audio {
            let mut chain = vec![format!("volume={:.3}", p.orig_volume)];
            chain.extend(af_common);
            fc_parts.push(format!("[ac]{}[aout]", chain.join(",")));
            has_final_audio = true;
        }
    }

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-hide_banner", "-v", "error", "-progress", "pipe:1"]);
    cmd.arg("-i").arg(src);
    if let Some(ref ep) = extra_audio_input {
        if p.loop_extra_audio {
            cmd.args(["-stream_loop", "-1"]);
        }
        cmd.arg("-i").arg(ep);
    }
    cmd.args(["-filter_complex", &fc_parts.join(";")]);
    cmd.args(["-map", "[vout]"]);
    if has_final_audio {
        cmd.args(["-map", "[aout]"]);
    }

    match p.codec {
        VideoCodecPreset::H264Mp4 => {
            cmd.args(["-c:v", "libx264", "-preset", "medium", "-crf", &p.crf.to_string(), "-pix_fmt", "yuv420p", "-movflags", "+faststart"]);
            if has_final_audio { cmd.args(["-c:a", "aac", "-b:a", "192k"]); }
        }
        VideoCodecPreset::HevcMp4 => {
            cmd.args(["-c:v", "libx265", "-preset", "medium", "-crf", &p.crf.to_string(), "-pix_fmt", "yuv420p", "-tag:v", "hvc1", "-movflags", "+faststart"]);
            if has_final_audio { cmd.args(["-c:a", "aac", "-b:a", "192k"]); }
        }
        VideoCodecPreset::Av1Mp4 => {
            cmd.args(["-c:v", "libaom-av1", "-crf", &p.crf.to_string(), "-b:v", "0", "-cpu-used", "6", "-pix_fmt", "yuv420p"]);
            if has_final_audio { cmd.args(["-c:a", "libopus", "-b:a", "128k"]); }
        }
        VideoCodecPreset::WebmVp9 => {
            cmd.args(["-c:v", "libvpx-vp9", "-crf", &p.crf.to_string(), "-b:v", "0", "-pix_fmt", "yuv420p"]);
            if has_final_audio { cmd.args(["-c:a", "libopus", "-b:a", "128k"]); }
        }
        VideoCodecPreset::Gif => {
            cmd.args(["-f", "gif"]);
        }
    }
    if p.codec != VideoCodecPreset::Gif && has_final_audio {
        cmd.arg("-shortest");
    }
    cmd.arg(dst);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    decoder::configure_hidden_command(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| format!("Failed to start FFmpeg: {e}"))?;
    let stdout = child.stdout.take();
    let total_us = (est_out.max(duration_secs.min(0.1)) * 1_000_000.0).max(100_000.0);

    if let Some(out_pipe) = stdout {
        let reader = BufReader::new(out_pipe);
        for line in reader.lines().map_while(Result::ok) {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(lt) = lut_temp { let _ = std::fs::remove_file(lt); }
                let _ = std::fs::remove_file(dst);
                return Err("Export cancelled".to_string());
            }
            if let Some(us_s) = line.strip_prefix("out_time_us=")
                && let Ok(us) = us_s.trim().parse::<f64>()
            {
                let frac = (us / total_us).clamp(0.0, 0.99) as f32;
                let _ = tx.send(BgMsg::ExportProgress {
                    progress: frac,
                    text: format!("Exporting… {}%", (frac * 100.0).round()),
                });
                ctx.request_repaint();
            }
        }
    }

    let status = child.wait_with_output().map_err(|e| format!("Wait failed: {e}"))?;
    if let Some(lt) = lut_temp {
        let _ = std::fs::remove_file(lt);
    }
    if !status.status.success() {
        let err = String::from_utf8_lossy(&status.stderr);
        return Err(format!("Export failed: {}", err.lines().rev().take(3).collect::<Vec<_>>().join(" ")));
    }
    Ok(dst.to_path_buf())
}
