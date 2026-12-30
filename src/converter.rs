//! Dedicated Material You Image Converter panel with live exact output-size preview.
//! Supports pure-Rust encoding (JPG, PNG, WebP lossless, BMP, TIFF, GIF, ICO) and
//! FFmpeg 9.1 encoding (WebP lossy, HEIC, AVIF) with quality reduction, resolution resizing,
//! aspect-ratio locking, auto-fit-under-target-size, and atomic Save / Save As fallback.

use crate::config::{self, SafeWriteResult};
use crate::decoder;
use crate::models::format_bytes;
use crate::theme;
use crossbeam_channel::{unbounded, Receiver, Sender};
use egui::{CornerRadius, Pos2, Rect, Stroke, Vec2};
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConvertFormat {
    Jpg,
    Png,
    Webp,
    Heic,
    Avif,
    Bmp,
    Tiff,
    Gif,
    Ico,
}

impl ConvertFormat {
    pub const ALL: &'static [ConvertFormat] = &[
        Self::Jpg,
        Self::Png,
        Self::Webp,
        Self::Heic,
        Self::Avif,
        Self::Bmp,
        Self::Tiff,
        Self::Gif,
        Self::Ico,
    ];

    pub fn ext(self) -> &'static str {
        match self {
            Self::Jpg => "jpg",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Heic => "heic",
            Self::Avif => "avif",
            Self::Bmp => "bmp",
            Self::Tiff => "tiff",
            Self::Gif => "gif",
            Self::Ico => "ico",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Jpg => "JPG",
            Self::Png => "PNG",
            Self::Webp => "WebP",
            Self::Heic => "HEIC",
            Self::Avif => "AVIF",
            Self::Bmp => "BMP",
            Self::Tiff => "TIFF",
            Self::Gif => "GIF",
            Self::Ico => "ICO",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Jpg => "Universal lossy photo format — smallest & fastest compatibility.",
            Self::Png => "Lossless with transparency — sharp text, logos & screenshots.",
            Self::Webp => "Modern web format — smaller than JPG/PNG with transparency.",
            Self::Heic => "Apple/iOS high-efficiency format via FFmpeg (H.265).",
            Self::Avif => "Next-gen AV1 still image — tiny files at high quality.",
            Self::Bmp => "Uncompressed Windows bitmap.",
            Self::Tiff => "Lossless archival format for printing & editing.",
            Self::Gif => "256-color palette format for simple graphics.",
            Self::Ico => "Windows icon (automatically capped to 256×256).",
        }
    }

    pub fn supports_lossy_quality(self, webp_lossless: bool) -> bool {
        match self {
            Self::Jpg | Self::Heic | Self::Avif => true,
            Self::Webp => !webp_lossless,
            _ => false,
        }
    }

    pub fn supports_alpha(self) -> bool {
        !matches!(self, Self::Jpg | Self::Bmp)
    }

    pub fn needs_ffmpeg(self, webp_lossless: bool) -> bool {
        match self {
            Self::Heic | Self::Avif => true,
            Self::Webp => !webp_lossless,
            _ => false,
        }
    }

    pub fn from_ext(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "jpe" | "jfif" => Some(Self::Jpg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::Webp),
            "heic" | "heif" | "hif" => Some(Self::Heic),
            "avif" => Some(Self::Avif),
            "bmp" | "dib" => Some(Self::Bmp),
            "tif" | "tiff" => Some(Self::Tiff),
            "gif" => Some(Self::Gif),
            "ico" => Some(Self::Ico),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PngCompress {
    Fast,
    Balanced,
    Best,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResizeFilter {
    Sharp,    // Lanczos3
    Balanced, // CatmullRom
    Fast,     // Triangle
}

impl ResizeFilter {
    pub fn to_image_filter(self) -> FilterType {
        match self {
            Self::Sharp => FilterType::Lanczos3,
            Self::Balanced => FilterType::CatmullRom,
            Self::Fast => FilterType::Triangle,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sharp => "Sharp",
            Self::Balanced => "Balanced",
            Self::Fast => "Fast",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatteColor {
    White,
    Black,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConvertParams {
    pub format: ConvertFormat,
    pub quality: u8, // 10..=100
    pub webp_lossless: bool,
    pub png_compress: PngCompress,
    pub matte: MatteColor,
    pub target_w: u32,
    pub target_h: u32,
    pub keep_aspect: bool,
    pub allow_upscale: bool,
    pub resize_filter: ResizeFilter,
    pub apply_view_transform: bool,
}

pub enum ConverterOutput {
    Saved(PathBuf),
    Error(String),
    Closed,
}

struct PreviewResult {
    revision: u64,
    params: ConvertParams,
    result: Result<Vec<u8>, String>,
    duration_ms: u64,
}

struct FitResult {
    revision: u64,
    quality: u8,
    bytes: Vec<u8>,
}

pub struct ImageConverter {
    pub source_path: PathBuf,
    pub source_ext: String,
    pub orig_size_bytes: u64,
    pub orig_w: u32,
    pub orig_h: u32,

    base_img: Arc<DynamicImage>,
    rotation_steps: i32,
    flip_h: bool,
    flip_v: bool,
    has_ffmpeg: bool,

    pub params: ConvertParams,
    active_resize: ResizePreset,
    output_stem: String,
    show_live_preview: bool,

    // Async size preview state
    gen_counter: u64,
    dirty_since: Option<Instant>,
    preview_running: bool,
    cached_params: Option<ConvertParams>,
    cached_bytes: Option<Vec<u8>>,
    preview_error: Option<String>,
    preview_ms: u64,
    preview_tex: Option<egui::TextureHandle>,
    preview_tex_gen: u64,

    // Auto-fit target KB state
    fit_running: bool,
    fit_status: Option<String>,

    last_saved_path: Option<PathBuf>,
    last_status: Option<String>,
    last_status_ok: bool,

    tx: Sender<PreviewResult>,
    rx: Receiver<PreviewResult>,
    fit_tx: Sender<FitResult>,
    fit_rx: Receiver<FitResult>,
}

impl ImageConverter {
    pub fn open(
        path: PathBuf,
        ext: String,
        orig_size_bytes: u64,
        rotation_steps: i32,
        flip_h: bool,
        flip_v: bool,
        ctx: &egui::Context,
    ) -> Result<Self, String> {
        let decoded = decoder::decode_full_image(&path, &ext, 8192)?;
        let color_img = match decoded {
            decoder::DecodedFullMedia::Static(ci) => ci,
            decoder::DecodedFullMedia::Animated(mut frames) => {
                if let Some((first, _)) = frames.drain(..).next() {
                    first
                } else {
                    return Err("Empty animated image".to_string());
                }
            }
        };

        let [w, h] = color_img.resolution();
        let raw: Vec<u8> = color_img
            .pixels()
            .iter()
            .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
            .collect();
        let rgba = RgbaImage::from_raw(w as u32, h as u32, raw)
            .ok_or_else(|| "Failed to allocate image buffer".to_string())?;
        let base_img = Arc::new(DynamicImage::ImageRgba8(rgba));

        let actual_size = if orig_size_bytes > 0 {
            orig_size_bytes
        } else {
            std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
        };

        let src_fmt = ConvertFormat::from_ext(&ext);
        // Pick a smart default target format different from the source!
        let default_fmt = match src_fmt {
            Some(ConvertFormat::Jpg) => ConvertFormat::Webp,
            Some(ConvertFormat::Heic) | Some(ConvertFormat::Avif) => ConvertFormat::Jpg,
            Some(ConvertFormat::Png) => ConvertFormat::Jpg,
            Some(ConvertFormat::Webp) => ConvertFormat::Jpg,
            _ => ConvertFormat::Jpg,
        };
        let has_ffmpeg = decoder::codecs().ffmpeg.is_some();
        let default_fmt = if default_fmt.needs_ffmpeg(false) && !has_ffmpeg {
            ConvertFormat::Png
        } else {
            default_fmt
        };

        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "image".to_string());
        let output_stem = format!("{stem}_converted");

        let (eff_w, eff_h) = transformed_dims(w as u32, h as u32, rotation_steps);
        let (tx, rx) = unbounded();
        let (fit_tx, fit_rx) = unbounded();

        let params = ConvertParams {
            format: default_fmt,
            quality: 85,
            webp_lossless: false,
            png_compress: PngCompress::Balanced,
            matte: MatteColor::White,
            target_w: eff_w.max(1),
            target_h: eff_h.max(1),
            keep_aspect: true,
            allow_upscale: false,
            resize_filter: ResizeFilter::Sharp,
            apply_view_transform: rotation_steps.rem_euclid(4) != 0 || flip_h || flip_v,
        };

        let mut conv = Self {
            source_path: path,
            source_ext: ext,
            orig_size_bytes: actual_size,
            orig_w: w as u32,
            orig_h: h as u32,
            base_img,
            rotation_steps: rotation_steps.rem_euclid(4),
            flip_h,
            flip_v,
            has_ffmpeg,
            params,
            active_resize: ResizePreset::Percent(100),
            output_stem,
            show_live_preview: false,
            gen_counter: 1,
            dirty_since: Some(Instant::now() - Duration::from_secs(1)),
            preview_running: false,
            cached_params: None,
            cached_bytes: None,
            preview_error: None,
            preview_ms: 0,
            preview_tex: None,
            preview_tex_gen: 0,
            fit_running: false,
            fit_status: None,
            last_saved_path: None,
            last_status: None,
            last_status_ok: true,
            tx,
            rx,
            fit_tx,
            fit_rx,
        };
        conv.poll_bg(ctx);
        Ok(conv)
    }

    pub fn sync_transforms(&mut self, rot: i32, flip_h: bool, flip_v: bool) {
        let nr = rot.rem_euclid(4);
        if self.rotation_steps != nr || self.flip_h != flip_h || self.flip_v != flip_v {
            let old_swap = self.rotation_steps % 2 == 1;
            let new_swap = nr % 2 == 1;
            self.rotation_steps = nr;
            self.flip_h = flip_h;
            self.flip_v = flip_v;
            if old_swap != new_swap && self.params.apply_view_transform {
                std::mem::swap(&mut self.params.target_w, &mut self.params.target_h);
            }
            self.mark_dirty();
        }
    }

    pub fn effective_source_dims(&self) -> (u32, u32) {
        if self.params.apply_view_transform {
            transformed_dims(self.orig_w, self.orig_h, self.rotation_steps)
        } else {
            (self.orig_w, self.orig_h)
        }
    }

    fn effective_output_dims(&self) -> (u32, u32) {
        let (mut tw, mut th) = (self.params.target_w.max(1), self.params.target_h.max(1));
        if self.params.format == ConvertFormat::Ico && (tw > 256 || th > 256) {
            let scale = (256.0 / tw as f32).min(256.0 / th as f32);
            tw = ((tw as f32 * scale).round() as u32).clamp(1, 256);
            th = ((th as f32 * scale).round() as u32).clamp(1, 256);
        }
        (tw, th)
    }

    fn mark_dirty(&mut self) {
        self.gen_counter = self.gen_counter.wrapping_add(1);
        self.dirty_since = Some(Instant::now());
        self.fit_status = None;
    }

    fn poll_bg(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            if msg.revision == self.gen_counter {
                self.preview_running = false;
                self.preview_ms = msg.duration_ms;
                match msg.result {
                    Ok(bytes) => {
                        self.preview_error = None;
                        self.cached_params = Some(msg.params);
                        self.cached_bytes = Some(bytes);
                        if self.show_live_preview {
                            self.rebuild_preview_tex(ctx);
                        }
                    }
                    Err(e) => {
                        self.preview_error = Some(e);
                        self.cached_params = None;
                        self.cached_bytes = None;
                    }
                }
            }
        }

        while let Ok(fit) = self.fit_rx.try_recv() {
            self.fit_running = false;
            if fit.revision == self.gen_counter {
                self.params.quality = fit.quality;
                self.cached_params = Some(self.params.clone());
                self.cached_bytes = Some(fit.bytes);
                self.preview_error = None;
                self.dirty_since = None;
                self.fit_status = Some(format!("Auto-fit quality set to {}", fit.quality));
                if self.show_live_preview {
                    self.rebuild_preview_tex(ctx);
                }
            }
        }

        // Debounce preview encoding so dragging sliders stays silky smooth.
        if let Some(t) = self.dirty_since
            && !self.fit_running
            && t.elapsed() >= Duration::from_millis(200)
        {
            self.dirty_since = None;
            self.spawn_preview(ctx);
        } else if self.dirty_since.is_some() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn spawn_preview(&mut self, ctx: &egui::Context) {
        let revision = self.gen_counter;
        let params = self.params.clone();
        let src = Arc::clone(&self.base_img);
        let rot = if params.apply_view_transform {
            self.rotation_steps
        } else {
            0
        };
        let fh = params.apply_view_transform && self.flip_h;
        let fv = params.apply_view_transform && self.flip_v;
        let tx = self.tx.clone();
        let c = ctx.clone();

        self.preview_running = true;
        std::thread::Builder::new()
            .name("lipi-convert-preview".into())
            .spawn(move || {
                let start = Instant::now();
                let res = encode_converted_bytes(&src, &params, rot, fh, fv);
                let _ = tx.send(PreviewResult {
                    revision,
                    params,
                    result: res,
                    duration_ms: start.elapsed().as_millis() as u64,
                });
                c.request_repaint();
            })
            .ok();
    }

    fn spawn_fit_under(&mut self, target_bytes: usize, ctx: &egui::Context) {
        if !self.params.format.supports_lossy_quality(self.params.webp_lossless) {
            return;
        }
        self.gen_counter = self.gen_counter.wrapping_add(1);
        let revision = self.gen_counter;
        self.dirty_since = None;
        self.fit_running = true;
        self.fit_status = Some(format!("Finding best quality under {}…", format_bytes(target_bytes as u64)));

        let params = self.params.clone();
        let src = Arc::clone(&self.base_img);
        let rot = if params.apply_view_transform {
            self.rotation_steps
        } else {
            0
        };
        let fh = params.apply_view_transform && self.flip_h;
        let fv = params.apply_view_transform && self.flip_v;
        let tx = self.fit_tx.clone();
        let c = ctx.clone();

        std::thread::Builder::new()
            .name("lipi-convert-fit".into())
            .spawn(move || {
                let mut lo: u8 = 10;
                let mut hi: u8 = 96;
                let mut best: Option<(u8, Vec<u8>)> = None;
                let mut smallest: Option<(u8, Vec<u8>)> = None;

                while lo <= hi {
                    let mid = ((lo as u16 + hi as u16) / 2) as u8;
                    let mut try_p = params.clone();
                    try_p.quality = mid;
                    if let Ok(b) = encode_converted_bytes(&src, &try_p, rot, fh, fv) {
                        if smallest.as_ref().is_none_or(|(_, s)| b.len() < s.len()) {
                            smallest = Some((mid, b.clone()));
                        }
                        if b.len() <= target_bytes {
                            best = Some((mid, b));
                            if mid == 96 {
                                break;
                            }
                            lo = mid + 1;
                        } else {
                            if mid == 10 {
                                break;
                            }
                            hi = mid - 1;
                        }
                    } else {
                        break;
                    }
                }
                if let Some((q, bytes)) = best.or(smallest) {
                    let _ = tx.send(FitResult { revision, quality: q, bytes });
                    c.request_repaint();
                }
            })
            .ok();
    }

    fn rebuild_preview_tex(&mut self, ctx: &egui::Context) {
        if self.preview_tex_gen == self.gen_counter && self.preview_tex.is_some() {
            return;
        }
        let Some(ref bytes) = self.cached_bytes else {
            return;
        };
        let img = if matches!(self.params.format, ConvertFormat::Heic | ConvertFormat::Avif) {
            // Decode HEIC/AVIF preview bytes via FFmpeg temp file if user enables live preview.
            decode_preview_via_ffmpeg(bytes, self.params.format.ext())
        } else {
            image::load_from_memory(bytes).ok()
        };
        if let Some(im) = img {
            let rgba = im.to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            if let Some(ref mut tex) = self.preview_tex {
                tex.set(ci, egui::TextureOptions::LINEAR);
            } else {
                self.preview_tex =
                    Some(ctx.load_texture("convert_preview", ci, egui::TextureOptions::LINEAR));
            }
            self.preview_tex_gen = self.gen_counter;
        }
    }

    /// Optional live compressed preview texture when toggled on in the converter panel.
    pub fn live_preview_texture(&self) -> Option<&egui::TextureHandle> {
        if self.show_live_preview {
            self.preview_tex.as_ref()
        } else {
            None
        }
    }

    fn build_target_path(&self) -> PathBuf {
        let parent = self.source_path.parent().unwrap_or_else(|| Path::new("."));
        let clean_stem = self
            .output_stem
            .trim()
            .chars()
            .map(|c| {
                if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                    '_'
                } else {
                    c
                }
            })
            .collect::<String>();
        let stem = if clean_stem.is_empty() {
            "converted".to_string()
        } else {
            clean_stem
        };
        let ext = self.params.format.ext();
        let candidate = parent.join(format!("{stem}.{ext}"));
        if candidate.to_string_lossy().eq_ignore_ascii_case(&self.source_path.to_string_lossy()) {
            parent.join(format!("{stem}_copy.{ext}"))
        } else {
            candidate
        }
    }

    fn get_or_encode_bytes(&mut self) -> Result<Vec<u8>, String> {
        if self.cached_params.as_ref() == Some(&self.params)
            && let Some(ref b) = self.cached_bytes
        {
            return Ok(b.clone());
        }
        let rot = if self.params.apply_view_transform {
            self.rotation_steps
        } else {
            0
        };
        let fh = self.params.apply_view_transform && self.flip_h;
        let fv = self.params.apply_view_transform && self.flip_v;
        let bytes = encode_converted_bytes(&self.base_img, &self.params, rot, fh, fv)?;
        self.cached_params = Some(self.params.clone());
        self.cached_bytes = Some(bytes.clone());
        Ok(bytes)
    }

    fn do_save(&mut self, use_dialog: bool) -> Option<ConverterOutput> {
        let target = self.build_target_path();
        let bytes = match self.get_or_encode_bytes() {
            Ok(b) => b,
            Err(e) => {
                self.last_status = Some(e.clone());
                self.last_status_ok = false;
                return Some(ConverterOutput::Error(e));
            }
        };

        let res = if use_dialog {
            config::save_bytes_dialog(&target, &bytes, "Save Converted Image As…")
        } else {
            config::write_bytes_with_fallback(
                &target,
                &bytes,
                false,
                "Source folder is protected — Choose where to save converted image",
            )
        };

        match res {
            SafeWriteResult::Saved(saved) => {
                self.last_status = Some(format!(
                    "Saved {} ({})",
                    saved.file_name().unwrap_or_default().to_string_lossy(),
                    format_bytes(bytes.len() as u64)
                ));
                self.last_status_ok = true;
                self.last_saved_path = Some(saved.clone());
                Some(ConverterOutput::Saved(saved))
            }
            SafeWriteResult::Cancelled(msg) => {
                if !msg.is_empty() {
                    self.last_status = Some(msg.clone());
                    self.last_status_ok = false;
                    Some(ConverterOutput::Error(msg))
                } else {
                    None
                }
            }
            SafeWriteResult::Error(e) => {
                self.last_status = Some(e.clone());
                self.last_status_ok = false;
                Some(ConverterOutput::Error(e))
            }
        }
    }

    pub fn show_right_panel(&mut self, ui: &mut egui::Ui) -> Option<ConverterOutput> {
        let ctx = ui.ctx().clone();
        self.poll_bg(&ctx);
        let mut output = None;

        // Header
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Convert Image")
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::tonal_button(ui, "✕")
                    .on_hover_text("Close converter")
                    .clicked()
                {
                    output = Some(ConverterOutput::Closed);
                }
            });
        });
        ui.add_space(6.0);

        // Live Original vs Output Size Comparison Card (always visible at top!)
        let (out_w, out_h) = self.effective_output_dims();
        let (eff_sw, eff_sh) = self.effective_source_dims();
        egui::Frame::new()
            .fill(theme::BG_ELEVATED)
            .corner_radius(CornerRadius::same(14))
            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("ORIGINAL").size(10.0).color(theme::TEXT_MUTED));
                        ui.label(
                            egui::RichText::new(format_bytes(self.orig_size_bytes))
                                .size(15.0)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}×{}",
                                self.source_ext.to_ascii_uppercase(),
                                eff_sw,
                                eff_sh
                            ))
                            .size(10.5)
                            .color(theme::TEXT_SECONDARY),
                        );
                    });

                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("→").size(18.0).color(theme::ACCENT));
                    ui.add_space(8.0);

                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("OUTPUT PREVIEW").size(10.0).color(theme::ACCENT));
                        if self.preview_running || self.fit_running || self.dirty_since.is_some() {
                            ui.label(
                                egui::RichText::new("Calculating…")
                                    .size(14.5)
                                    .strong()
                                    .color(theme::TEXT_SECONDARY),
                            );
                        } else if let Some(ref b) = self.cached_bytes {
                            ui.label(
                                egui::RichText::new(format_bytes(b.len() as u64))
                                    .size(15.0)
                                    .strong()
                                    .color(if b.len() as u64 <= self.orig_size_bytes {
                                        theme::SUCCESS_GREEN
                                    } else {
                                        theme::WARNING_AMBER
                                    }),
                            );
                        } else if self.preview_error.is_some() {
                            ui.label(
                                egui::RichText::new("Error")
                                    .size(14.5)
                                    .strong()
                                    .color(theme::DANGER_RED),
                            );
                        } else {
                            ui.label(egui::RichText::new("—").size(14.5).color(theme::TEXT_MUTED));
                        }
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}×{}",
                                self.params.format.label(),
                                out_w,
                                out_h
                            ))
                            .size(10.5)
                            .color(theme::TEXT_SECONDARY),
                        );
                    });
                });

                // Savings ratio progress bar & delta summary
                if let Some(ref b) = self.cached_bytes
                    && self.orig_size_bytes > 0
                {
                    ui.add_space(8.0);
                    let est = b.len() as f64;
                    let orig = self.orig_size_bytes as f64;
                    let ratio = (est / orig).clamp(0.0, 2.0) as f32;
                    let pct = ((est - orig) / orig) * 100.0;
                    let bar_w = ui.available_width();
                    let (bar_r, _) = ui.allocate_exact_size(Vec2::new(bar_w, 6.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar_r, CornerRadius::same(3), theme::BG_CHIP);
                    let fill_w = (bar_w * ratio.min(1.0)).max(3.0);
                    let fill_rect = Rect::from_min_size(bar_r.min, Vec2::new(fill_w, 6.0));
                    let fill_col = if est <= orig {
                        theme::SUCCESS_GREEN
                    } else {
                        theme::WARNING_AMBER
                    };
                    ui.painter().rect_filled(fill_rect, CornerRadius::same(3), fill_col);
                    ui.add_space(4.0);
                    let summary = if est <= orig {
                        let saved = self.orig_size_bytes.saturating_sub(b.len() as u64);
                        format!("{pct:.1}% smaller · saves {} ({} ms)", format_bytes(saved), self.preview_ms)
                    } else {
                        let added = (b.len() as u64).saturating_sub(self.orig_size_bytes);
                        format!("+{pct:.1}% larger · +{} ({} ms)", format_bytes(added), self.preview_ms)
                    };
                    ui.label(egui::RichText::new(summary).size(11.0).color(fill_col));
                } else if let Some(ref err) = self.preview_error {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(err).size(11.0).color(theme::DANGER_RED));
                }
            });

        ui.add_space(8.0);
        let footer_h = if self.last_saved_path.is_some() { 86.0 } else { 62.0 };
        let scroll_h = (ui.available_height() - footer_h).max(120.0);

        egui::ScrollArea::vertical()
            .id_salt("converter_scroll")
            .max_height(scroll_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 1. Output Format
                section_label(ui, "OUTPUT FORMAT");
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                ui.horizontal_wrapped(|ui| {
                    for &fmt in ConvertFormat::ALL {
                        let disabled = fmt.needs_ffmpeg(false) && !self.has_ffmpeg;
                        let selected = self.params.format == fmt;
                        ui.add_enabled_ui(!disabled, |ui| {
                            let lbl = if disabled {
                                format!("{}*", fmt.label())
                            } else {
                                fmt.label().to_string()
                            };
                            if theme::chip_button(ui, selected, &lbl)
                                .on_hover_text(if disabled {
                                    "Requires bundled FFmpeg codec"
                                } else {
                                    fmt.description()
                                })
                                .clicked()
                            {
                                self.params.format = fmt;
                                if fmt == ConvertFormat::Ico {
                                    let (iw, ih) = clamp_fit(self.params.target_w, self.params.target_h, 256);
                                    self.params.target_w = iw;
                                    self.params.target_h = ih;
                                }
                                self.mark_dirty();
                            }
                        });
                    }
                });
                ui.label(
                    egui::RichText::new(self.params.format.description())
                        .size(11.0)
                        .color(theme::TEXT_MUTED),
                );
                ui.add_space(10.0);

                // 2. Quality & Compression
                section_label(ui, "QUALITY & COMPRESSION");
                if self.params.format == ConvertFormat::Webp {
                    if ui
                        .checkbox(&mut self.params.webp_lossless, "Lossless WebP (exact pixels)")
                        .changed()
                    {
                        if !self.params.webp_lossless && !self.has_ffmpeg {
                            self.params.webp_lossless = true;
                        } else {
                            self.mark_dirty();
                        }
                    }
                }
                if self.params.format.supports_lossy_quality(self.params.webp_lossless) {
                    let mut q = self.params.quality as i32;
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Quality").size(12.5).color(theme::TEXT_PRIMARY));
                        let s = ui.add(egui::Slider::new(&mut q, 10..=100).suffix("%"));
                        if s.changed() {
                            self.params.quality = q as u8;
                            self.mark_dirty();
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (lbl, qv) in [("Small", 55u8), ("Balanced", 78), ("High", 88), ("Max", 96)] {
                            if theme::chip_button(ui, self.params.quality == qv, lbl).clicked() {
                                self.params.quality = qv;
                                self.mark_dirty();
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("Auto-fit under target size:")
                            .size(11.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (lbl, bytes) in [
                            ("100 KB", 100 * 1024usize),
                            ("250 KB", 250 * 1024),
                            ("500 KB", 500 * 1024),
                            ("1 MB", 1024 * 1024),
                            ("2 MB", 2 * 1024 * 1024),
                        ] {
                            if ui
                                .add_enabled(!self.fit_running, egui::Button::new(egui::RichText::new(lbl).size(11.5).color(theme::TEXT_PRIMARY))
                                    .fill(theme::BG_CHIP)
                                    .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                                    .corner_radius(CornerRadius::same(12)))
                                .clicked()
                            {
                                self.spawn_fit_under(bytes, &ctx);
                            }
                        }
                    });
                    if let Some(ref fs) = self.fit_status {
                        ui.label(egui::RichText::new(fs).size(11.0).color(theme::ACCENT));
                    }
                } else if self.params.format == ConvertFormat::Png {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Compression:").size(12.0).color(theme::TEXT_SECONDARY));
                        for (c, lbl) in [
                            (PngCompress::Fast, "Fast"),
                            (PngCompress::Balanced, "Balanced"),
                            (PngCompress::Best, "Smallest"),
                        ] {
                            if theme::chip_button(ui, self.params.png_compress == c, lbl).clicked() {
                                self.params.png_compress = c;
                                self.mark_dirty();
                            }
                        }
                    });
                } else {
                    ui.label(
                        egui::RichText::new("This format uses fixed lossless/palette encoding. Reduce resolution below to shrink file size.")
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                }

                if !self.params.format.supports_alpha() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Alpha matte:").size(12.0).color(theme::TEXT_SECONDARY));
                        if theme::chip_button(ui, self.params.matte == MatteColor::White, "White").clicked() {
                            self.params.matte = MatteColor::White;
                            self.mark_dirty();
                        }
                        if theme::chip_button(ui, self.params.matte == MatteColor::Black, "Black").clicked() {
                            self.params.matte = MatteColor::Black;
                            self.mark_dirty();
                        }
                    });
                }

                ui.add_space(10.0);

                // 3. Resolution & Resize
                section_label(ui, "RESOLUTION / RESIZE");
                let (sw, sh) = self.effective_source_dims();
                let aspect = sw.max(1) as f64 / sh.max(1) as f64;
                ui.horizontal_wrapped(|ui| {
                    let presets: &[(&str, ResizePreset)] = &[
                        ("Orig", ResizePreset::Percent(100)),
                        ("75%", ResizePreset::Percent(75)),
                        ("50%", ResizePreset::Percent(50)),
                        ("25%", ResizePreset::Percent(25)),
                        ("4K", ResizePreset::MaxEdge(3840)),
                        ("2K", ResizePreset::MaxEdge(2560)),
                        ("1080p", ResizePreset::MaxEdge(1920)),
                        ("720p", ResizePreset::MaxEdge(1280)),
                        ("480p", ResizePreset::MaxEdge(854)),
                    ];
                    for &(lbl, pr) in presets {
                        let active = self.active_resize == pr;
                        if theme::chip_button(ui, active, lbl).clicked() {
                            let (pw, ph) = pr.dims(sw, sh, self.params.allow_upscale);
                            self.active_resize = pr;
                            self.params.target_w = pw;
                            self.params.target_h = ph;
                            self.mark_dirty();
                        }
                    }
                });
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("W").size(12.0).color(theme::TEXT_MUTED));
                    let mut w_val = self.params.target_w as i32;
                    let max_dim = if self.params.format == ConvertFormat::Ico { 256 } else { 12000 };
                    let w_resp = ui.add(
                        egui::DragValue::new(&mut w_val)
                            .range(1..=max_dim)
                            .speed(4.0)
                            .suffix(" px"),
                    );
                    if w_resp.changed() {
                        self.active_resize = ResizePreset::Custom;
                        self.params.target_w = w_val.clamp(1, max_dim) as u32;
                        if self.params.keep_aspect {
                            self.params.target_h = ((self.params.target_w as f64 / aspect).round() as u32)
                                .clamp(1, max_dim as u32);
                        }
                        self.mark_dirty();
                    }

                    ui.label(egui::RichText::new("× H").size(12.0).color(theme::TEXT_MUTED));
                    let mut h_val = self.params.target_h as i32;
                    let h_resp = ui.add(
                        egui::DragValue::new(&mut h_val)
                            .range(1..=max_dim)
                            .speed(4.0)
                            .suffix(" px"),
                    );
                    if h_resp.changed() {
                        self.active_resize = ResizePreset::Custom;
                        self.params.target_h = h_val.clamp(1, max_dim) as u32;
                        if self.params.keep_aspect {
                            self.params.target_w = ((self.params.target_h as f64 * aspect).round() as u32)
                                .clamp(1, max_dim as u32);
                        }
                        self.mark_dirty();
                    }
                });

                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.params.keep_aspect, "Lock aspect");
                    if ui.checkbox(&mut self.params.allow_upscale, "Allow upscale").changed() {
                        self.mark_dirty();
                    }
                });

                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Resampling:").size(12.0).color(theme::TEXT_SECONDARY));
                    for rf in [ResizeFilter::Sharp, ResizeFilter::Balanced, ResizeFilter::Fast] {
                        if theme::chip_button(ui, self.params.resize_filter == rf, rf.label()).clicked() {
                            self.params.resize_filter = rf;
                            self.mark_dirty();
                        }
                    }
                });

                ui.add_space(10.0);

                // 4. Options & Output Filename
                section_label(ui, "OPTIONS");
                if self.rotation_steps != 0 || self.flip_h || self.flip_v {
                    if ui
                        .checkbox(&mut self.params.apply_view_transform, "Include current rotate/flip")
                        .changed()
                    {
                        let (nsw, nsh) = self.effective_source_dims();
                        self.params.target_w = nsw;
                        self.params.target_h = nsh;
                        self.mark_dirty();
                    }
                }
                if ui
                    .checkbox(&mut self.show_live_preview, "Preview converted result on canvas")
                    .changed()
                    && self.show_live_preview
                {
                    self.rebuild_preview_tex(&ctx);
                }

                ui.add_space(6.0);
                ui.label(egui::RichText::new("Output filename").size(11.5).color(theme::TEXT_SECONDARY));
                ui.horizontal(|ui| {
                    let edit_w = (ui.available_width() - 56.0).max(120.0);
                    ui.add_sized(
                        [edit_w, 28.0],
                        egui::TextEdit::singleline(&mut self.output_stem)
                            .hint_text("output_name"),
                    );
                    ui.label(
                        egui::RichText::new(format!(".{}", self.params.format.ext()))
                            .monospace()
                            .size(12.5)
                            .color(theme::ACCENT),
                    );
                });
            });

        // Pinned Save Footer
        ui.separator();
        ui.horizontal(|ui| {
            if theme::tonal_button(ui, "Save As…")
                .on_hover_text("Pick destination folder and filename")
                .clicked()
            {
                output = self.do_save(true);
            }
            if let Some(ref lp) = self.last_saved_path
                && theme::tonal_button(ui, "Explorer")
                    .on_hover_text("Show converted file in Explorer")
                    .clicked()
            {
                #[cfg(windows)]
                let _ = Command::new("explorer.exe")
                    .args(["/select,", &lp.to_string_lossy()])
                    .spawn();
            }
            let save_lbl = format!(
                "Convert & Save (.{})",
                self.params.format.ext().to_ascii_uppercase()
            );
            if theme::primary_button(ui, &save_lbl, ui.available_width().max(120.0)).clicked() {
                output = self.do_save(false);
            }
        });
        if let Some(ref st) = self.last_status {
            let col = if self.last_status_ok {
                theme::SUCCESS_GREEN
            } else {
                theme::WARNING_AMBER
            };
            ui.label(egui::RichText::new(st).size(11.0).color(col));
        }
        if let Some(ref lp) = self.last_saved_path {
            ui.label(
                egui::RichText::new(lp.to_string_lossy())
                    .monospace()
                    .size(10.0)
                    .color(theme::TEXT_MUTED),
            );
        }

        // Keep unused Pos2 import warning-free
        let _ = Pos2::ZERO;

        output
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizePreset {
    Percent(u32),
    MaxEdge(u32),
    Custom,
}

impl ResizePreset {
    fn dims(self, src_w: u32, src_h: u32, allow_upscale: bool) -> (u32, u32) {
        match self {
            Self::Percent(pct) => {
                let s = pct as f64 / 100.0;
                (
                    ((src_w as f64 * s).round() as u32).max(1),
                    ((src_h as f64 * s).round() as u32).max(1),
                )
            }
            Self::MaxEdge(max_e) => {
                let max_src = src_w.max(src_h).max(1);
                if !allow_upscale && max_src <= max_e {
                    (src_w.max(1), src_h.max(1))
                } else {
                    clamp_fit(src_w, src_h, max_e)
                }
            }
            Self::Custom => (src_w.max(1), src_h.max(1)),
        }
    }
}

fn clamp_fit(w: u32, h: u32, max_edge: u32) -> (u32, u32) {
    let w = w.max(1);
    let h = h.max(1);
    let scale = max_edge as f64 / w.max(h) as f64;
    (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    )
}

fn transformed_dims(w: u32, h: u32, rot: i32) -> (u32, u32) {
    if rot.rem_euclid(2) == 1 {
        (h, w)
    } else {
        (w, h)
    }
}

fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(10.5)
            .strong()
            .color(theme::ACCENT),
    );
    ui.add_space(2.0);
}

fn flatten_alpha(img: &DynamicImage, matte: MatteColor) -> image::RgbImage {
    let bg = match matte {
        MatteColor::White => [255u8, 255, 255],
        MatteColor::Black => [0u8, 0, 0],
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    image::RgbImage::from_fn(w, h, |x, y| {
        let Rgba([r, g, b, a]) = *rgba.get_pixel(x, y);
        if a == 255 {
            image::Rgb([r, g, b])
        } else {
            let af = a as f32 / 255.0;
            let inv = 1.0 - af;
            image::Rgb([
                (r as f32 * af + bg[0] as f32 * inv).round() as u8,
                (g as f32 * af + bg[1] as f32 * inv).round() as u8,
                (b as f32 * af + bg[2] as f32 * inv).round() as u8,
            ])
        }
    })
}

/// Pure function shared by live size preview and actual Save (guarantees exact byte preview!).
pub fn encode_converted_bytes(
    src: &DynamicImage,
    p: &ConvertParams,
    rotation_steps: i32,
    flip_h: bool,
    flip_v: bool,
) -> Result<Vec<u8>, String> {
    let mut work = src.clone();
    let rot = rotation_steps.rem_euclid(4);
    if rot != 0 {
        work = match rot {
            1 => work.rotate90(),
            2 => work.rotate180(),
            3 => work.rotate270(),
            _ => work,
        };
    }
    if flip_h {
        work = work.fliph();
    }
    if flip_v {
        work = work.flipv();
    }

    let (mut tw, mut th) = (p.target_w.max(1), p.target_h.max(1));
    if p.format == ConvertFormat::Ico && (tw > 256 || th > 256) {
        let (cw, ch) = clamp_fit(tw, th, 256);
        tw = cw;
        th = ch;
    }
    if work.width() != tw || work.height() != th {
        work = work.resize_exact(tw, th, p.resize_filter.to_image_filter());
    }

    let mut out = Vec::new();
    match p.format {
        ConvertFormat::Jpg => {
            let rgb = flatten_alpha(&work, p.matte);
            let mut cur = Cursor::new(&mut out);
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cur, p.quality.clamp(10, 100));
            enc.encode_image(&rgb)
                .map_err(|e| format!("JPG encode failed: {e}"))?;
        }
        ConvertFormat::Png => {
            let rgba = work.to_rgba8();
            let comp = match p.png_compress {
                PngCompress::Fast => image::codecs::png::CompressionType::Fast,
                PngCompress::Balanced => image::codecs::png::CompressionType::Default,
                PngCompress::Best => image::codecs::png::CompressionType::Best,
            };
            let mut cur = Cursor::new(&mut out);
            let enc = image::codecs::png::PngEncoder::new_with_quality(
                &mut cur,
                comp,
                image::codecs::png::FilterType::Adaptive,
            );
            enc.write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("PNG encode failed: {e}"))?;
        }
        ConvertFormat::Webp if p.webp_lossless => {
            let rgba = work.to_rgba8();
            let mut cur = Cursor::new(&mut out);
            image::codecs::webp::WebPEncoder::new_lossless(&mut cur)
                .encode(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("WebP lossless encode failed: {e}"))?;
        }
        ConvertFormat::Bmp => {
            let rgb = flatten_alpha(&work, p.matte);
            let mut cur = Cursor::new(&mut out);
            image::codecs::bmp::BmpEncoder::new(&mut cur)
                .encode(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
                .map_err(|e| format!("BMP encode failed: {e}"))?;
        }
        ConvertFormat::Tiff => {
            let rgba = work.to_rgba8();
            let mut cur = Cursor::new(&mut out);
            image::codecs::tiff::TiffEncoder::new(&mut cur)
                .write_image(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("TIFF encode failed: {e}"))?;
        }
        ConvertFormat::Gif => {
            let rgba = work.to_rgba8();
            let mut cur = Cursor::new(&mut out);
            image::codecs::gif::GifEncoder::new(&mut cur)
                .encode(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("GIF encode failed: {e}"))?;
        }
        ConvertFormat::Ico => {
            let rgba = work.to_rgba8();
            let mut cur = Cursor::new(&mut out);
            image::codecs::ico::IcoEncoder::new(&mut cur)
                .write_image(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("ICO encode failed: {e}"))?;
        }
        ConvertFormat::Webp | ConvertFormat::Heic | ConvertFormat::Avif => {
            out = encode_via_ffmpeg(&work, p)?;
        }
    }
    Ok(out)
}

fn encode_via_ffmpeg(img: &DynamicImage, p: &ConvertParams) -> Result<Vec<u8>, String> {
    let ffmpeg = decoder::codecs()
        .ffmpeg
        .as_ref()
        .ok_or_else(|| "FFmpeg codec not found for this format".to_string())?;

    let tmp_dir = std::env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let in_png = tmp_dir.join(format!("lipi_conv_in_{pid}_{nanos}.png"));
    let out_file = tmp_dir.join(format!("lipi_conv_out_{pid}_{nanos}.{}", p.format.ext()));

    // Write lossless PNG input frame for FFmpeg so quality/alpha are preserved cleanly.
    let mut png_bytes = Vec::new();
    let rgba = img.to_rgba8();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut png_bytes,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    )
    .write_image(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
        ExtendedColorType::Rgba8,
    )
    .map_err(|e| format!("Temp PNG encode failed: {e}"))?;
    std::fs::write(&in_png, &png_bytes).map_err(|e| format!("Temp write failed: {e}"))?;

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-hide_banner", "-v", "error"]).arg("-i").arg(&in_png);

    let q = p.quality.clamp(10, 100);
    match p.format {
        ConvertFormat::Webp => {
            cmd.args([
                "-c:v",
                "libwebp",
                "-q:v",
                &q.to_string(),
                "-compression_level",
                "4",
            ]);
        }
        ConvertFormat::Heic => {
            // libx265 CRF: 0 (lossless) .. 51 (worst). Map quality 100..10 -> CRF 14..42.
            let crf = (42.0 - ((q as f32 - 10.0) / 90.0) * 28.0).round() as i32;
            cmd.args([
                "-vf",
                "scale=trunc(iw/2)*2:trunc(ih/2)*2",
                "-frames:v",
                "1",
                "-c:v",
                "libx265",
                "-crf",
                &crf.to_string(),
                "-preset",
                "veryfast",
                "-pix_fmt",
                "yuv420p",
                "-tag:v",
                "hvc1",
                "-f",
                "mp4",
                "-brand",
                "heic",
            ]);
        }
        ConvertFormat::Avif => {
            // libaom-av1 CRF: 0..63. Map quality 100..10 -> CRF 16..48.
            let crf = (48.0 - ((q as f32 - 10.0) / 90.0) * 32.0).round() as i32;
            cmd.args([
                "-vf",
                "scale=trunc(iw/2)*2:trunc(ih/2)*2",
                "-frames:v",
                "1",
                "-c:v",
                "libaom-av1",
                "-still-picture",
                "1",
                "-crf",
                &crf.to_string(),
                "-b:v",
                "0",
                "-cpu-used",
                "8",
                "-pix_fmt",
                "yuv420p",
                "-brand",
                "avif",
            ]);
        }
        _ => unreachable!(),
    }

    cmd.arg(&out_file).stdout(Stdio::null()).stderr(Stdio::piped());
    decoder::configure_hidden_command(&mut cmd);
    let output = cmd.output().map_err(|e| format!("FFmpeg spawn failed: {e}"));
    let _ = std::fs::remove_file(&in_png);

    let output = output?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&out_file);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "FFmpeg {} encode failed: {}",
            p.format.label(),
            stderr.lines().next().unwrap_or("unknown error")
        ));
    }

    let bytes = std::fs::read(&out_file).map_err(|e| format!("Read converted output failed: {e}"));
    let _ = std::fs::remove_file(&out_file);
    bytes
}

fn decode_preview_via_ffmpeg(bytes: &[u8], ext: &str) -> Option<DynamicImage> {
    let tmp = std::env::temp_dir().join(format!(
        "lipi_conv_prev_{}_{}.{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        ext
    ));
    std::fs::write(&tmp, bytes).ok()?;
    let decoded = decoder::decode_full_image(&tmp, ext, 2048).ok()?;
    let _ = std::fs::remove_file(&tmp);
    match decoded {
        decoder::DecodedFullMedia::Static(ci) => {
            let [w, h] = ci.resolution();
            let raw: Vec<u8> = ci
                .pixels()
                .iter()
                .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
                .collect();
            RgbaImage::from_raw(w as u32, h as u32, raw).map(DynamicImage::ImageRgba8)
        }
        _ => None,
    }
}
