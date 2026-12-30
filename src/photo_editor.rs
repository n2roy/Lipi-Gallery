//! Complete Google Pixel–style non-destructive Photo Editor.
//! Runs live edits against a fast preview buffer (<= 1024px) for silky-smooth slider feedback,
//! and applies the exact same pipeline at full resolution when saving a copy or overwriting.

use crate::decoder;
use crate::filters::{self, FilterCategory, FILTERS};
use crate::theme::{self, Icon};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use image::{DynamicImage, ImageBuffer, Rgba, RgbaImage};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoEditTab {
    Crop,
    Adjust,
    Actions,
    Markup,
    Filters,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropSubTool {
    Crop,
    Straighten,
    Rotate,
    Perspective,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropAspect {
    Free,
    Original,
    Square,
    Ratio4x3,
    Ratio3x4,
    Ratio16x9,
    Ratio9x16,
    Ratio4x5,
    Ratio3x2,
    Ratio2x3,
}

impl CropAspect {
    pub const ALL: &'static [CropAspect] = &[
        Self::Free,
        Self::Original,
        Self::Square,
        Self::Ratio4x3,
        Self::Ratio3x4,
        Self::Ratio16x9,
        Self::Ratio9x16,
        Self::Ratio4x5,
        Self::Ratio3x2,
        Self::Ratio2x3,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Original => "Orig",
            Self::Square => "1:1",
            Self::Ratio4x3 => "4:3",
            Self::Ratio3x4 => "3:4",
            Self::Ratio16x9 => "16:9",
            Self::Ratio9x16 => "9:16",
            Self::Ratio4x5 => "4:5",
            Self::Ratio3x2 => "3:2",
            Self::Ratio2x3 => "2:3",
        }
    }

    pub fn value(self, orig_aspect: f32) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Original => Some(orig_aspect.max(0.1)),
            Self::Square => Some(1.0),
            Self::Ratio4x3 => Some(4.0 / 3.0),
            Self::Ratio3x4 => Some(3.0 / 4.0),
            Self::Ratio16x9 => Some(16.0 / 9.0),
            Self::Ratio9x16 => Some(9.0 / 16.0),
            Self::Ratio4x5 => Some(4.0 / 5.0),
            Self::Ratio3x2 => Some(3.0 / 2.0),
            Self::Ratio2x3 => Some(2.0 / 3.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionTool {
    MagicEraser,
    Unblur,
    TouchUp,
    Move,
    PortraitBlur,
    ZoomEnhance,
    Pop,
    Sharpen,
    Denoise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkupTool {
    Pen,
    Highlighter,
    Redact,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedactStyle {
    Solid,
    Pixelate,
}

#[derive(Debug, Clone)]
pub struct EraserStroke {
    pub points: Vec<[f32; 2]>, // normalized [0..1]
    pub radius: f32,           // normalized fraction of min(w,h)
}

#[derive(Debug, Clone)]
pub struct MoveOp {
    pub center: [f32; 2], // normalized source center
    pub radius: f32,      // normalized fraction of min(w,h)
    pub offset: [f32; 2], // normalized shift
    pub scale: f32,       // 0.5..2.0
}

#[derive(Debug, Clone)]
pub struct MarkupStroke {
    pub tool: MarkupTool,
    pub points: Vec<[f32; 2]>,
    pub color: [u8; 4],
    pub size: f32, // normalized fraction of min(w,h)
    pub redact_style: RedactStyle,
    pub text: String,
    pub text_bg: bool,
}

/// Complete serializable/undoable edit state.
#[derive(Debug, Clone)]
pub struct PhotoEditParams {
    // 1. Crop & Geometry
    pub crop: [f32; 4], // [x0, y0, x1, y1] normalized [0..1]
    pub aspect: CropAspect,
    pub straighten_deg: f32, // -45..45
    pub auto_crop_straighten: bool,
    pub rotation_steps: i32, // 0..3 CW 90°
    pub flip_h: bool,
    pub flip_v: bool,
    pub perspective_corners: [[f32; 2]; 4], // TL, TR, BR, BL normalized
    pub keystone_v: f32,                    // -100..100
    pub keystone_h: f32,                    // -100..100

    // 2. Adjust (all 14 Pixel controls!)
    pub brightness: f32,  // -100..100
    pub contrast: f32,    // -100..100
    pub ultra_hdr: f32,   // 0..100
    pub tone: f32,        // -100..100
    pub white_point: f32, // -100..100
    pub highlights: f32,  // -100..100
    pub shadows: f32,     // -100..100
    pub black_point: f32, // -100..100
    pub saturation: f32,  // -100..100
    pub warmth: f32,      // -100..100
    pub tint: f32,        // -100..100
    pub skin_tone: f32,   // -100..100
    pub blue_tone: f32,   // -100..100
    pub vignette: f32,    // -100..100

    // 3. Actions (all 9 Pixel AI-style computational tools!)
    pub eraser_strokes: Vec<EraserStroke>,
    pub unblur: f32,            // 0..100
    pub touch_up: f32,          // 0..100
    pub move_op: Option<MoveOp>,
    pub portrait_blur: f32,     // 0..100
    pub portrait_focus: [f32; 2],
    pub portrait_radius: f32,   // 0.08..0.65
    pub zoom_enhance: f32,      // 0..100
    pub zoom_enhance_2x: bool,
    pub pop: f32,               // 0..100
    pub sharpen: f32,           // 0..100
    pub denoise: f32,           // 0..100

    // 4. Markup
    pub markup: Vec<MarkupStroke>,

    // 5. Filters
    pub filter_idx: usize,
    pub filter_intensity: f32, // 0..1
}

impl Default for PhotoEditParams {
    fn default() -> Self {
        Self {
            crop: [0.0, 0.0, 1.0, 1.0],
            aspect: CropAspect::Free,
            straighten_deg: 0.0,
            auto_crop_straighten: true,
            rotation_steps: 0,
            flip_h: false,
            flip_v: false,
            perspective_corners: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            keystone_v: 0.0,
            keystone_h: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            ultra_hdr: 0.0,
            tone: 0.0,
            white_point: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            black_point: 0.0,
            saturation: 0.0,
            warmth: 0.0,
            tint: 0.0,
            skin_tone: 0.0,
            blue_tone: 0.0,
            vignette: 0.0,
            eraser_strokes: Vec::new(),
            unblur: 0.0,
            touch_up: 0.0,
            move_op: None,
            portrait_blur: 0.0,
            portrait_focus: [0.5, 0.42],
            portrait_radius: 0.28,
            zoom_enhance: 0.0,
            zoom_enhance_2x: false,
            pop: 0.0,
            sharpen: 0.0,
            denoise: 0.0,
            markup: Vec::new(),
            filter_idx: 0,
            filter_intensity: 1.0,
        }
    }
}

pub enum PhotoEditorOutput {
    SavedNewFile(PathBuf),
    OverwroteFile(PathBuf),
    Error(String),
    Closed,
}

pub struct PhotoEditor {
    pub source_path: PathBuf,
    pub source_ext: String,
    pub params: PhotoEditParams,
    undo_stack: Vec<PhotoEditParams>,
    redo_stack: Vec<PhotoEditParams>,

    orig_rgba: RgbaImage,
    preview_base: RgbaImage,
    preview_tex: Option<egui::TextureHandle>,
    orig_tex: Option<egui::TextureHandle>,
    dirty: bool,
    compare_original: bool,

    // Active UI tabs/tools
    pub tab: PhotoEditTab,
    pub crop_sub: CropSubTool,
    pub action_tool: ActionTool,
    pub markup_tool: MarkupTool,
    pub filter_category: FilterCategory,

    // Interactive brush & markup controls
    eraser_brush_size: f32,
    active_eraser_pts: Vec<[f32; 2]>,
    move_radius: f32,
    move_scale: f32,
    move_dragging_handle: bool,
    pen_color: [u8; 4],
    pen_size: f32,
    pen_opacity: f32,
    redact_style: RedactStyle,
    text_input: String,
    text_size: f32,
    text_bg: bool,
    active_markup_pts: Vec<[f32; 2]>,
    active_drag_corner: Option<usize>,
    active_crop_handle: Option<usize>, // 0..3 corners, 4 whole box

    // Filter preview swatches
    swatch_base: RgbaImage,
    swatch_textures: Vec<Option<egui::TextureHandle>>,

    // Save state
    confirm_overwrite: bool,
    last_status: Option<String>,
}

impl PhotoEditor {
    pub fn open(
        path: PathBuf,
        ext: String,
        rotation_steps: i32,
        flip_h: bool,
        flip_v: bool,
        ctx: &egui::Context,
    ) -> Result<Self, String> {
        let decoded = decoder::decode_full_image(&path, &ext, 4096)?;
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
        let orig_rgba = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(w as u32, h as u32, raw)
            .ok_or_else(|| "Failed to allocate image buffer".to_string())?;

        let dyn_orig = DynamicImage::ImageRgba8(orig_rgba.clone());
        let preview_base = if w > 1024 || h > 1024 {
            dyn_orig
                .resize(1024, 1024, image::imageops::FilterType::Triangle)
                .to_rgba8()
        } else {
            orig_rgba.clone()
        };
        let swatch_base = dyn_orig
            .resize(76, 76, image::imageops::FilterType::Triangle)
            .to_rgba8();

        let mut params = PhotoEditParams::default();
        params.rotation_steps = rotation_steps.rem_euclid(4);
        params.flip_h = flip_h;
        params.flip_v = flip_v;

        let orig_ci = rgba_to_color_image(&preview_base);
        let orig_tex = Some(ctx.load_texture("edit_orig", orig_ci, egui::TextureOptions::LINEAR));

        let mut ed = Self {
            source_path: path,
            source_ext: ext,
            params,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            orig_rgba,
            preview_base,
            preview_tex: None,
            orig_tex,
            dirty: true,
            compare_original: false,
            tab: PhotoEditTab::Adjust,
            crop_sub: CropSubTool::Crop,
            action_tool: ActionTool::MagicEraser,
            markup_tool: MarkupTool::Pen,
            filter_category: FilterCategory::All,
            eraser_brush_size: 0.045,
            active_eraser_pts: Vec::new(),
            move_radius: 0.14,
            move_scale: 1.0,
            move_dragging_handle: false,
            pen_color: [255, 82, 82, 255],
            pen_size: 0.012,
            pen_opacity: 1.0,
            redact_style: RedactStyle::Solid,
            text_input: "Note".to_string(),
            text_size: 0.048,
            text_bg: true,
            active_markup_pts: Vec::new(),
            active_drag_corner: None,
            active_crop_handle: None,
            swatch_base,
            swatch_textures: vec![None; FILTERS.len()],
            confirm_overwrite: false,
            last_status: None,
        };
        ed.rebuild_preview(ctx);
        Ok(ed)
    }

    pub fn sync_transforms(&mut self, rot: i32, flip_h: bool, flip_v: bool) {
        if self.params.rotation_steps != rot.rem_euclid(4)
            || self.params.flip_h != flip_h
            || self.params.flip_v != flip_v
        {
            self.push_undo();
            self.params.rotation_steps = rot.rem_euclid(4);
            self.params.flip_h = flip_h;
            self.params.flip_v = flip_v;
            self.dirty = true;
        }
    }

    fn push_undo(&mut self) {
        if self.undo_stack.len() >= 40 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(self.params.clone());
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(self.params.clone());
            self.params = prev;
            self.dirty = true;
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(self.params.clone());
            self.params = next;
            self.dirty = true;
        }
    }

    pub fn reset_all(&mut self) {
        self.push_undo();
        self.params = PhotoEditParams::default();
        self.dirty = true;
    }

    fn auto_enhance(&mut self) {
        self.push_undo();
        // Compute real luminance percentiles (1%, 50%, 99%) on preview_base!
        let mut hist = [0u32; 256];
        let mut total = 0u64;
        for px in self.preview_base.pixels() {
            let l = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32)
                .clamp(0.0, 255.0) as usize;
            hist[l] += 1;
            total += 1;
        }
        let percentile = |p: f64| -> f32 {
            let target = (total as f64 * p) as u64;
            let mut acc = 0u64;
            for (i, &c) in hist.iter().enumerate() {
                acc += c as u64;
                if acc >= target {
                    return i as f32;
                }
            }
            255.0
        };
        let lo = percentile(0.02);
        let mid = percentile(0.50);
        let hi = percentile(0.98);
        self.params.black_point = ((lo / 255.0) * 65.0).clamp(0.0, 45.0);
        self.params.white_point = (((255.0 - hi) / 255.0) * 65.0).clamp(0.0, 45.0);
        self.params.brightness = ((128.0 - mid) / 128.0 * 28.0).clamp(-22.0, 28.0);
        self.params.contrast = 14.0;
        self.params.ultra_hdr = 22.0;
        self.params.pop = 18.0;
        self.params.saturation = 12.0;
        self.dirty = true;
    }

    fn rebuild_preview(&mut self, ctx: &egui::Context) {
        if !self.dirty && self.preview_tex.is_some() {
            return;
        }
        let rendered = apply_photo_pipeline(
            &self.preview_base,
            &self.params,
            true,
            !(self.tab == PhotoEditTab::Crop && self.crop_sub == CropSubTool::Crop),
        );
        let ci = rgba_to_color_image(&rendered);
        if let Some(ref mut tex) = self.preview_tex {
            tex.set(ci, egui::TextureOptions::LINEAR);
        } else {
            self.preview_tex = Some(ctx.load_texture("edit_preview", ci, egui::TextureOptions::LINEAR));
        }
        self.dirty = false;
    }

    fn ensure_swatch(&mut self, idx: usize, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        if self.swatch_textures[idx].is_none() {
            let mut buf = self.swatch_base.clone();
            let (bw, bh) = buf.dimensions();
            filters::apply_filter_rgba(
                buf.as_mut(),
                bw,
                bh,
                idx,
                1.0,
                true,
            );
            let ci = rgba_to_color_image(&buf);
            self.swatch_textures[idx] =
                Some(ctx.load_texture(format!("fsw_{idx}"), ci, egui::TextureOptions::LINEAR));
        }
        self.swatch_textures[idx].as_ref()
    }

    fn encode_output_bytes(&self, ext: &str) -> Result<Vec<u8>, String> {
        let mut out_img = apply_photo_pipeline(&self.orig_rgba, &self.params, false, true);
        if self.params.zoom_enhance_2x && self.params.zoom_enhance > 0.5 {
            let (w, h) = out_img.dimensions();
            // Cap super-resolution output so huge photos don't OOM.
            if w <= 3000 && h <= 3000 {
                let up = DynamicImage::ImageRgba8(out_img)
                    .resize_exact(w * 2, h * 2, image::imageops::FilterType::Lanczos3)
                    .to_rgba8();
                out_img = apply_unsharp(&up, (self.params.zoom_enhance / 100.0) * 0.85, 1);
            }
        }

        let dyn_out = DynamicImage::ImageRgba8(out_img);
        let mut bytes = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut bytes);
        match ext.to_ascii_lowercase().as_str() {
            "png" => {
                use image::ImageEncoder;
                let rgba = dyn_out.to_rgba8();
                let enc = image::codecs::png::PngEncoder::new(&mut cursor);
                enc.write_image(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("PNG encode failed: {e}"))?;
            }
            "webp" => {
                let rgba = dyn_out.to_rgba8();
                image::codecs::webp::WebPEncoder::new_lossless(&mut cursor)
                    .encode(
                        rgba.as_raw(),
                        rgba.width(),
                        rgba.height(),
                        image::ExtendedColorType::Rgba8,
                    )
                    .map_err(|e| format!("WebP encode failed: {e}"))?;
            }
            "bmp" => {
                let rgb = dyn_out.to_rgb8();
                let mut enc = image::codecs::bmp::BmpEncoder::new(&mut cursor);
                enc.encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| format!("BMP encode failed: {e}"))?;
            }
            _ => {
                let rgb = dyn_out.to_rgb8();
                let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, 94);
                enc.encode_image(&rgb)
                    .map_err(|e| format!("JPEG encode failed: {e}"))?;
            }
        }
        Ok(bytes)
    }

    fn render_and_save(&mut self, overwrite: bool) -> Option<PhotoEditorOutput> {
        let target_path = if overwrite {
            // For read-only/container formats like HEIC/RAW that `image` can't re-encode natively,
            // safely export a sibling `.jpg` instead of corrupting the original!
            let ext_l = self.source_ext.to_ascii_lowercase();
            if matches!(ext_l.as_str(), "jpg" | "jpeg" | "png" | "webp" | "bmp") {
                self.source_path.clone()
            } else {
                make_edited_path(&self.source_path, "jpg")
            }
        } else {
            let ext = if self.source_ext.eq_ignore_ascii_case("png") {
                "png"
            } else if self.source_ext.eq_ignore_ascii_case("webp") {
                "webp"
            } else {
                "jpg"
            };
            make_edited_path(&self.source_path, ext)
        };

        let target_ext = target_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("jpg")
            .to_string();
        let bytes = match self.encode_output_bytes(&target_ext) {
            Ok(b) => b,
            Err(e) => {
                self.last_status = Some(e.clone());
                return Some(PhotoEditorOutput::Error(e));
            }
        };

        let title = if overwrite {
            "Original folder is protected — Save edited photo as…"
        } else {
            "Source folder is protected — Choose where to save edited copy"
        };
        match crate::config::write_bytes_with_fallback(
            &target_path,
            &bytes,
            overwrite && target_path == self.source_path,
            title,
        ) {
            crate::config::SafeWriteResult::Saved(saved) => {
                self.last_status = Some(format!(
                    "Saved: {}",
                    saved.file_name().unwrap_or_default().to_string_lossy()
                ));
                if overwrite && saved == self.source_path {
                    Some(PhotoEditorOutput::OverwroteFile(saved))
                } else {
                    Some(PhotoEditorOutput::SavedNewFile(saved))
                }
            }
            crate::config::SafeWriteResult::Cancelled(msg) => {
                if !msg.is_empty() {
                    self.last_status = Some(msg.clone());
                    Some(PhotoEditorOutput::Error(msg))
                } else {
                    None
                }
            }
            crate::config::SafeWriteResult::Error(e) => {
                self.last_status = Some(e.clone());
                Some(PhotoEditorOutput::Error(e))
            }
        }
    }

    fn render_save_as(&mut self) -> Option<PhotoEditorOutput> {
        let ext = if matches!(
            self.source_ext.to_ascii_lowercase().as_str(),
            "png" | "webp" | "bmp"
        ) {
            self.source_ext.to_ascii_lowercase()
        } else {
            "jpg".to_string()
        };
        let suggested = make_edited_path(&self.source_path, &ext);
        let bytes = match self.encode_output_bytes(&ext) {
            Ok(b) => b,
            Err(e) => {
                self.last_status = Some(e.clone());
                return Some(PhotoEditorOutput::Error(e));
            }
        };
        match crate::config::save_bytes_dialog(&suggested, &bytes, "Save Edited Photo As…") {
            crate::config::SafeWriteResult::Saved(saved) => {
                self.last_status = Some(format!(
                    "Saved: {}",
                    saved.file_name().unwrap_or_default().to_string_lossy()
                ));
                Some(PhotoEditorOutput::SavedNewFile(saved))
            }
            crate::config::SafeWriteResult::Cancelled(_) => None,
            crate::config::SafeWriteResult::Error(e) => {
                self.last_status = Some(e.clone());
                Some(PhotoEditorOutput::Error(e))
            }
        }
    }

    /// Draw the right-side Material 3 editor inspector panel.
    pub fn show_right_panel(&mut self, ui: &mut egui::Ui) -> Option<PhotoEditorOutput> {
        let mut output = None;

        // Top action bar: Edit title, Undo/Redo, Compare, Close
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Edit Photo")
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::tonal_button(ui, "✕").on_hover_text("Close editor").clicked() {
                    output = Some(PhotoEditorOutput::Closed);
                }
                let redo_enabled = !self.redo_stack.is_empty();
                let redo_btn = egui::Button::new(
                    egui::RichText::new("↪")
                        .size(13.5)
                        .color(if redo_enabled { theme::TEXT_PRIMARY } else { theme::TEXT_MUTED }),
                )
                .fill(theme::BG_CHIP)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(14));
                if ui.add_enabled(redo_enabled, redo_btn).on_hover_text("Redo (Ctrl+Y)").clicked() {
                    self.redo();
                }
                let undo_enabled = !self.undo_stack.is_empty();
                let undo_btn = egui::Button::new(
                    egui::RichText::new("↩")
                        .size(13.5)
                        .color(if undo_enabled { theme::TEXT_PRIMARY } else { theme::TEXT_MUTED }),
                )
                .fill(theme::BG_CHIP)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(14));
                if ui.add_enabled(undo_enabled, undo_btn).on_hover_text("Undo (Ctrl+Z)").clicked() {
                    self.undo();
                }
                if theme::chip_button(ui, self.compare_original, "Orig")
                    .on_hover_text("Compare with original")
                    .clicked()
                {
                    self.compare_original = !self.compare_original;
                }
            });
        });

        ui.add_space(6.0);

        // 5 Editor Category Pill Tabs: Crop, Adjust, Actions, Markup, Filters
        ui.horizontal(|ui| {
            let tabs = [
                (PhotoEditTab::Crop, Icon::Crop, "Crop"),
                (PhotoEditTab::Adjust, Icon::Sliders, "Adjust"),
                (PhotoEditTab::Actions, Icon::Sparkle, "Actions"),
                (PhotoEditTab::Markup, Icon::Pen, "Markup"),
                (PhotoEditTab::Filters, Icon::Filter, "Filters"),
            ];
            for (t, icon, lbl) in tabs {
                let active = self.tab == t;
                let w = ((ui.available_width() - 16.0) / 5.0).max(52.0);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::click());
                let bg = if active {
                    theme::ACCENT_CONTAINER
                } else if resp.hovered() {
                    theme::BG_CHIP
                } else {
                    Color32::TRANSPARENT
                };
                let fg = if active {
                    theme::ACCENT_ON_CONTAINER
                } else {
                    theme::TEXT_SECONDARY
                };
                if bg != Color32::TRANSPARENT {
                    ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
                }
                theme::draw_icon(
                    ui.painter(),
                    icon,
                    Pos2::new(rect.center().x, rect.top() + 15.0),
                    15.0,
                    fg,
                );
                ui.painter().text(
                    Pos2::new(rect.center().x, rect.bottom() - 11.0),
                    Align2::CENTER_CENTER,
                    lbl,
                    FontId::proportional(10.5),
                    fg,
                );
                if resp.clicked() {
                    self.tab = t;
                    self.dirty = true;
                }
            }
        });
        ui.separator();

        // Bottom Save footer pinned cleanly (two rows so nothing clips at narrow widths)
        let footer_h = if self.last_status.is_some() { 104.0 } else { 84.0 };
        let scroll_h = (ui.available_height() - footer_h).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("photo_editor_scroll")
            .max_height(scroll_h)
            .auto_shrink([false, false])
            .show(ui, |ui| match self.tab {
                PhotoEditTab::Crop => self.draw_crop_tab(ui),
                PhotoEditTab::Adjust => self.draw_adjust_tab(ui),
                PhotoEditTab::Actions => self.draw_actions_tab(ui),
                PhotoEditTab::Markup => self.draw_markup_tab(ui),
                PhotoEditTab::Filters => {
                    let ctx = ui.ctx().clone();
                    self.draw_filters_tab(ui, &ctx);
                }
            });

        ui.separator();
        ui.horizontal(|ui| {
            if theme::tonal_button(ui, "Reset All").clicked() {
                self.reset_all();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::tonal_button(ui, "Overwrite")
                    .on_hover_text("Overwrite original file (for HEIC/RAW exports sibling JPG)")
                    .clicked()
                {
                    self.confirm_overwrite = true;
                }
                if theme::tonal_button(ui, "Save As…")
                    .on_hover_text("Choose folder and filename")
                    .clicked()
                {
                    output = self.render_save_as();
                }
            });
        });
        ui.add_space(2.0);
        if theme::primary_button(ui, "Save Copy", ui.available_width()).clicked() {
            output = self.render_and_save(false);
        }
        if let Some(ref st) = self.last_status {
            let col = if st.starts_with("Saved:") {
                theme::SUCCESS_GREEN
            } else {
                theme::WARNING_AMBER
            };
            ui.label(egui::RichText::new(st).size(11.0).color(col));
        }

        if self.confirm_overwrite {
            let mut cancel = false;
            let mut confirm = false;
            egui::Window::new("Overwrite Original?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ui.ctx(), |ui| {
                    ui.label("Save edits directly over the original file?");
                    ui.label(
                        egui::RichText::new("(HEIC/RAW files will safely export a .jpg copy instead.)")
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if theme::danger_button(ui, "Overwrite").clicked() {
                            confirm = true;
                        }
                        if theme::tonal_button(ui, "Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if confirm {
                self.confirm_overwrite = false;
                output = self.render_and_save(true);
            } else if cancel {
                self.confirm_overwrite = false;
            }
        }

        output
    }

    fn draw_crop_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (sub, lbl) in [
                (CropSubTool::Crop, "Crop"),
                (CropSubTool::Straighten, "Straighten"),
                (CropSubTool::Rotate, "Rotate"),
                (CropSubTool::Perspective, "Perspective"),
                (CropSubTool::Mirror, "Mirror"),
            ] {
                if theme::chip_button(ui, self.crop_sub == sub, lbl).clicked() {
                    self.crop_sub = sub;
                    self.dirty = true;
                }
            }
        });
        ui.add_space(8.0);

        match self.crop_sub {
            CropSubTool::Crop => {
                ui.label(egui::RichText::new("Drag corners on the photo to crop").size(12.0).color(theme::TEXT_MUTED));
                ui.add_space(6.0);
                let orig_aspect = self.preview_base.width() as f32 / self.preview_base.height().max(1) as f32;
                ui.horizontal_wrapped(|ui| {
                    for asp in CropAspect::ALL {
                        if theme::chip_button(ui, self.params.aspect == *asp, asp.label()).clicked() {
                            self.push_undo();
                            self.params.aspect = *asp;
                            if let Some(target_r) = asp.value(orig_aspect) {
                                // Fit centered crop box with requested aspect ratio.
                                let (mut cw, mut ch) = (1.0f32, 1.0f32);
                                if orig_aspect > target_r {
                                    cw = (target_r / orig_aspect).clamp(0.15, 1.0);
                                } else {
                                    ch = (orig_aspect / target_r).clamp(0.15, 1.0);
                                }
                                self.params.crop = [(1.0 - cw) * 0.5, (1.0 - ch) * 0.5, (1.0 + cw) * 0.5, (1.0 + ch) * 0.5];
                            }
                            self.dirty = true;
                        }
                    }
                });
                ui.add_space(10.0);
                if ui.button("Reset Crop").clicked() {
                    self.push_undo();
                    self.params.crop = [0.0, 0.0, 1.0, 1.0];
                    self.params.aspect = CropAspect::Free;
                    self.dirty = true;
                }
            }
            CropSubTool::Straighten => {
                let mut changed = false;
                let mut ang = self.params.straighten_deg;
                if edit_slider(ui, "Angle (°)", &mut ang, -45.0..=45.0, 0.0) {
                    self.params.straighten_deg = ang;
                    changed = true;
                }
                if ui
                    .checkbox(&mut self.params.auto_crop_straighten, "Auto-crop black corners")
                    .changed()
                {
                    changed = true;
                }
                ui.horizontal_wrapped(|ui| {
                    for preset in [-15.0f32, -5.0, -2.0, 0.0, 2.0, 5.0, 15.0] {
                        if ui.small_button(format!("{preset:+}°")).clicked() {
                            self.push_undo();
                            self.params.straighten_deg = preset;
                            changed = true;
                        }
                    }
                });
                if changed {
                    self.dirty = true;
                }
            }
            CropSubTool::Rotate => {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("↺  Rotate -90°").clicked() {
                        self.push_undo();
                        self.params.rotation_steps = (self.params.rotation_steps + 3) % 4;
                        self.dirty = true;
                    }
                    if ui.button("↻  Rotate +90°").clicked() {
                        self.push_undo();
                        self.params.rotation_steps = (self.params.rotation_steps + 1) % 4;
                        self.dirty = true;
                    }
                    if ui.button("Rotate 180°").clicked() {
                        self.push_undo();
                        self.params.rotation_steps = (self.params.rotation_steps + 2) % 4;
                        self.dirty = true;
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!("Current angle: {}°", self.params.rotation_steps * 90))
                        .size(12.0)
                        .color(theme::TEXT_MUTED),
                );
            }
            CropSubTool::Perspective => {
                ui.label(
                    egui::RichText::new("Drag any of the 4 corner pins on the photo, or adjust keystone below.")
                        .size(12.0)
                        .color(theme::TEXT_MUTED),
                );
                ui.add_space(6.0);
                let mut changed = false;
                let mut kv = self.params.keystone_v;
                if edit_slider(ui, "Vertical Keystone", &mut kv, -100.0..=100.0, 0.0) {
                    self.params.keystone_v = kv;
                    self.apply_keystone_to_corners();
                    changed = true;
                }
                let mut kh = self.params.keystone_h;
                if edit_slider(ui, "Horizontal Keystone", &mut kh, -100.0..=100.0, 0.0) {
                    self.params.keystone_h = kh;
                    self.apply_keystone_to_corners();
                    changed = true;
                }
                if ui.button("Reset Perspective").clicked() {
                    self.push_undo();
                    self.params.keystone_v = 0.0;
                    self.params.keystone_h = 0.0;
                    self.params.perspective_corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
                    changed = true;
                }
                if changed {
                    self.dirty = true;
                }
            }
            CropSubTool::Mirror => {
                ui.horizontal(|ui| {
                    if theme::chip_button(ui, self.params.flip_h, "Flip Horizontal").clicked() {
                        self.push_undo();
                        self.params.flip_h = !self.params.flip_h;
                        self.dirty = true;
                    }
                    if theme::chip_button(ui, self.params.flip_v, "Flip Vertical").clicked() {
                        self.push_undo();
                        self.params.flip_v = !self.params.flip_v;
                        self.dirty = true;
                    }
                });
            }
        }
    }

    fn apply_keystone_to_corners(&mut self) {
        let v = self.params.keystone_v / 100.0 * 0.22;
        let h = self.params.keystone_h / 100.0 * 0.22;
        let mut c = [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        if v >= 0.0 {
            c[0][0] += v;
            c[1][0] -= v;
        } else {
            c[3][0] -= v;
            c[2][0] += v;
        }
        if h >= 0.0 {
            c[1][1] += h;
            c[2][1] -= h;
        } else {
            c[0][1] -= h;
            c[3][1] += h;
        }
        self.params.perspective_corners = c;
    }

    fn draw_adjust_tab(&mut self, ui: &mut egui::Ui) {
        if ui
            .add(
                egui::Button::new(egui::RichText::new("✦  Auto Enhance").color(theme::ACCENT_ON_CONTAINER))
                    .fill(theme::ACCENT_CONTAINER)
                    .corner_radius(CornerRadius::same(16))
                    .min_size(Vec2::new(ui.available_width(), 32.0)),
            )
            .clicked()
        {
            self.auto_enhance();
        }
        ui.add_space(8.0);

        let mut changed = false;
        let p = &mut self.params;
        changed |= edit_slider(ui, "Brightness", &mut p.brightness, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Contrast", &mut p.contrast, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Ultra HDR", &mut p.ultra_hdr, 0.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Tone", &mut p.tone, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "White Point", &mut p.white_point, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Highlights", &mut p.highlights, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Shadows", &mut p.shadows, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Black Point", &mut p.black_point, -100.0..=100.0, 0.0);
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        changed |= edit_slider(ui, "Saturation", &mut p.saturation, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Warmth", &mut p.warmth, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Tint", &mut p.tint, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Skin Tone", &mut p.skin_tone, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Blue Tone", &mut p.blue_tone, -100.0..=100.0, 0.0);
        changed |= edit_slider(ui, "Vignette", &mut p.vignette, -100.0..=100.0, 0.0);
        if changed {
            self.dirty = true;
        }
    }

    fn draw_actions_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (tool, lbl) in [
                (ActionTool::MagicEraser, "Magic Eraser"),
                (ActionTool::Unblur, "Unblur"),
                (ActionTool::TouchUp, "Touch Up"),
                (ActionTool::Move, "Move"),
                (ActionTool::PortraitBlur, "Portrait Blur"),
                (ActionTool::ZoomEnhance, "Zoom Enhance"),
                (ActionTool::Pop, "Pop"),
                (ActionTool::Sharpen, "Sharpen"),
                (ActionTool::Denoise, "Denoise"),
            ] {
                if theme::chip_button(ui, self.action_tool == tool, lbl).clicked() {
                    self.action_tool = tool;
                }
            }
        });
        ui.add_space(10.0);
        let mut changed = false;

        match self.action_tool {
            ActionTool::MagicEraser => {
                ui.label(
                    egui::RichText::new("Paint over unwanted objects or spots directly on the photo to erase and fill seamlessly.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(6.0);
                edit_slider(ui, "Brush Size", &mut self.eraser_brush_size, 0.015..=0.14, 0.045);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.params.eraser_strokes.is_empty(), egui::Button::new("Undo Stroke"))
                        .clicked()
                    {
                        self.push_undo();
                        self.params.eraser_strokes.pop();
                        changed = true;
                    }
                    if ui
                        .add_enabled(!self.params.eraser_strokes.is_empty(), egui::Button::new("Clear All"))
                        .clicked()
                    {
                        self.push_undo();
                        self.params.eraser_strokes.clear();
                        changed = true;
                    }
                });
                ui.label(
                    egui::RichText::new(format!("{} stroke(s) applied", self.params.eraser_strokes.len()))
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
            }
            ActionTool::Unblur => {
                ui.label(
                    egui::RichText::new("Multi-scale deconvolution & edge restoration for soft or motion-blurred photos.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                changed |= edit_slider(ui, "Unblur Strength", &mut self.params.unblur, 0.0..=100.0, 0.0);
            }
            ActionTool::TouchUp => {
                ui.label(
                    egui::RichText::new("Edge-preserving bilateral skin smoothing with natural texture retention.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                changed |= edit_slider(ui, "Touch Up", &mut self.params.touch_up, 0.0..=100.0, 0.0);
            }
            ActionTool::Move => {
                ui.label(
                    egui::RichText::new("Click the photo to select a subject region, then drag to reposition it while the gap is inpainted.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(6.0);
                edit_slider(ui, "Selection Radius", &mut self.move_radius, 0.05..=0.35, 0.14);
                let mut sc = self.move_op_scale();
                if edit_slider(ui, "Subject Scale", &mut sc, 0.5..=2.0, 1.0) {
                    self.move_scale = sc;
                    if let Some(ref mut mv) = self.params.move_op {
                        mv.scale = sc;
                        changed = true;
                    }
                }
                if let Some(ref mut mv) = self.params.move_op {
                    mv.radius = self.move_radius;
                }
                ui.horizontal(|ui| {
                    if ui.button("Select Center").clicked() {
                        self.push_undo();
                        self.params.move_op = Some(MoveOp {
                            center: [0.5, 0.5],
                            radius: self.move_radius,
                            offset: [0.0, 0.0],
                            scale: self.move_scale,
                        });
                        changed = true;
                    }
                    if ui
                        .add_enabled(self.params.move_op.is_some(), egui::Button::new("Clear Move"))
                        .clicked()
                    {
                        self.push_undo();
                        self.params.move_op = None;
                        changed = true;
                    }
                });
            }
            ActionTool::PortraitBlur => {
                ui.label(
                    egui::RichText::new("Click anywhere on the photo to set the sharp focus point.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                changed |= edit_slider(ui, "Blur Amount", &mut self.params.portrait_blur, 0.0..=100.0, 0.0);
                changed |= edit_slider(ui, "Focus Area", &mut self.params.portrait_radius, 0.08..=0.65, 0.28);
            }
            ActionTool::ZoomEnhance => {
                ui.label(
                    egui::RichText::new("Adaptive micro-contrast enhancement and optional 2× Lanczos3 super-resolution on save.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                changed |= edit_slider(ui, "Enhance Strength", &mut self.params.zoom_enhance, 0.0..=100.0, 0.0);
                ui.checkbox(&mut self.params.zoom_enhance_2x, "Upscale 2× resolution on Save");
            }
            ActionTool::Pop => {
                ui.label(
                    egui::RichText::new("Pixel's signature local structure clarity and micro-contrast boost.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                changed |= edit_slider(ui, "Pop", &mut self.params.pop, 0.0..=100.0, 0.0);
            }
            ActionTool::Sharpen => {
                ui.label(
                    egui::RichText::new("Clean high-frequency detail sharpening.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                changed |= edit_slider(ui, "Sharpen", &mut self.params.sharpen, 0.0..=100.0, 0.0);
            }
            ActionTool::Denoise => {
                ui.label(
                    egui::RichText::new("Edge-preserving low-light grain and chroma noise reduction.")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                changed |= edit_slider(ui, "Denoise", &mut self.params.denoise, 0.0..=100.0, 0.0);
            }
        }

        if changed {
            self.dirty = true;
        }
    }

    fn move_op_scale(&self) -> f32 {
        self.params
            .move_op
            .as_ref()
            .map_or(self.move_scale, |m| m.scale)
    }

    fn draw_markup_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (t, lbl) in [
                (MarkupTool::Pen, "Pen"),
                (MarkupTool::Highlighter, "Highlighter"),
                (MarkupTool::Redact, "Redact"),
                (MarkupTool::Text, "Text"),
            ] {
                if theme::chip_button(ui, self.markup_tool == t, lbl).clicked() {
                    self.markup_tool = t;
                }
            }
        });
        ui.add_space(10.0);

        // Shared color swatches
        let swatches: &[[u8; 4]] = &[
            [255, 255, 255, 255],
            [18, 18, 20, 255],
            [255, 82, 82, 255],
            [255, 196, 61, 255],
            [105, 219, 124, 255],
            [77, 171, 247, 255],
            [190, 75, 219, 255],
            [255, 146, 43, 255],
        ];
        if !matches!(self.markup_tool, MarkupTool::Redact) || self.redact_style == RedactStyle::Solid {
            ui.label(egui::RichText::new("Color").size(12.0).color(theme::TEXT_MUTED));
            ui.horizontal_wrapped(|ui| {
                for &sc in swatches {
                    let c = Color32::from_rgb(sc[0], sc[1], sc[2]);
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                    ui.painter().circle_filled(r.center(), 10.0, c);
                    if self.pen_color[..3] == sc[..3] {
                        ui.painter().circle_stroke(r.center(), 11.5, Stroke::new(2.0, theme::ACCENT));
                    }
                    if resp.clicked() {
                        self.pen_color = sc;
                    }
                }
                let mut custom = [self.pen_color[0], self.pen_color[1], self.pen_color[2]];
                if ui.color_edit_button_srgb(&mut custom).changed() {
                    self.pen_color = [custom[0], custom[1], custom[2], 255];
                }
            });
            ui.add_space(6.0);
        }

        match self.markup_tool {
            MarkupTool::Pen => {
                ui.label(egui::RichText::new("Draw directly on the photo.").size(12.0).color(theme::TEXT_SECONDARY));
                edit_slider(ui, "Brush Size", &mut self.pen_size, 0.003..=0.05, 0.012);
                edit_slider(ui, "Opacity", &mut self.pen_opacity, 0.2..=1.0, 1.0);
            }
            MarkupTool::Highlighter => {
                ui.label(egui::RichText::new("Highlight across text or details translucently.").size(12.0).color(theme::TEXT_SECONDARY));
                edit_slider(ui, "Marker Width", &mut self.pen_size, 0.015..=0.08, 0.032);
                edit_slider(ui, "Opacity", &mut self.pen_opacity, 0.15..=0.65, 0.40);
            }
            MarkupTool::Redact => {
                ui.label(egui::RichText::new("Drag a rectangle over sensitive information to hide it.").size(12.0).color(theme::TEXT_SECONDARY));
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.redact_style, RedactStyle::Solid, "Solid Block");
                    ui.selectable_value(&mut self.redact_style, RedactStyle::Pixelate, "Blur / Pixelate");
                });
            }
            MarkupTool::Text => {
                ui.label(egui::RichText::new("Type text below, then click anywhere on the photo to stamp it.").size(12.0).color(theme::TEXT_SECONDARY));
                ui.text_edit_singleline(&mut self.text_input);
                edit_slider(ui, "Text Size", &mut self.text_size, 0.02..=0.14, 0.048);
                ui.checkbox(&mut self.text_bg, "Pill background");
            }
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.params.markup.is_empty(), egui::Button::new("Undo Markup"))
                .clicked()
            {
                self.push_undo();
                self.params.markup.pop();
                self.dirty = true;
            }
            if ui
                .add_enabled(!self.params.markup.is_empty(), egui::Button::new("Clear Markup"))
                .clicked()
            {
                self.push_undo();
                self.params.markup.clear();
                self.dirty = true;
            }
        });
    }

    fn draw_filters_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut changed = false;
        changed |= edit_slider(ui, "Intensity", &mut self.params.filter_intensity, 0.0..=1.0, 1.0);
        ui.add_space(6.0);

        // Category filter chips
        ui.horizontal_wrapped(|ui| {
            for &cat in FilterCategory::ALL {
                if theme::chip_button(ui, self.filter_category == cat, cat.label()).clicked() {
                    self.filter_category = cat;
                }
            }
        });
        ui.add_space(8.0);

        let cols = 3usize;
        let gap = 8.0;
        let avail = ui.available_width().max(220.0);
        let card_w = ((avail - gap * (cols - 1) as f32) / cols as f32).floor();

        let visible: Vec<usize> = (0..FILTERS.len())
            .filter(|&i| {
                self.filter_category == FilterCategory::All
                    || FILTERS[i].category == self.filter_category
                    || i == 0
            })
            .collect();

        for chunk in visible.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &idx in chunk {
                    let preset = &FILTERS[idx];
                    let active = self.params.filter_idx == idx;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, card_w + 18.0), Sense::click());
                    let thumb_rect = Rect::from_min_size(rect.min, Vec2::splat(card_w));
                    if let Some(tex) = self.ensure_swatch(idx, ctx) {
                        egui::Image::from_texture((tex.id(), thumb_rect.size()))
                            .corner_radius(CornerRadius::same(10))
                            .paint_at(ui, thumb_rect);
                    }
                    if active {
                        ui.painter().rect_stroke(
                            thumb_rect,
                            CornerRadius::same(10),
                            Stroke::new(2.5, theme::ACCENT),
                            StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        ui.painter().rect_stroke(
                            thumb_rect,
                            CornerRadius::same(10),
                            Stroke::new(1.5, theme::BORDER_STRONG),
                            StrokeKind::Inside,
                        );
                    }
                    ui.painter().text(
                        Pos2::new(rect.center().x, thumb_rect.bottom() + 9.0),
                        Align2::CENTER_CENTER,
                        preset.name,
                        FontId::proportional(10.5),
                        if active { theme::ACCENT } else { theme::TEXT_SECONDARY },
                    );
                    if resp.clicked() {
                        self.push_undo();
                        self.params.filter_idx = idx;
                        if idx > 0 && self.params.filter_intensity < 0.05 {
                            self.params.filter_intensity = 1.0;
                        }
                        changed = true;
                    }
                }
            });
            ui.add_space(4.0);
        }

        if changed {
            self.dirty = true;
        }
    }

    /// Render the interactive central canvas preview + crop/perspective/brush/markup overlays!
    pub fn show_canvas(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let ctx = ui.ctx().clone();
        self.rebuild_preview(&ctx);

        let tex = if self.compare_original {
            self.orig_tex.as_ref()
        } else {
            self.preview_tex.as_ref()
        };
        let Some(tex) = tex else {
            return;
        };

        let [tw, th] = tex.resolution();
        let pad = 28.0;
        let inner = rect.shrink(pad);
        let scale = (inner.width() / tw.max(1) as f32).min(inner.height() / th.max(1) as f32);
        let draw_size = Vec2::new(tw as f32 * scale, th as f32 * scale);
        let img_rect = Rect::from_center_size(inner.center(), draw_size);

        egui::Image::from_texture((tex.id(), img_rect.size())).paint_at(ui, img_rect);

        let to_norm = |p: Pos2| -> [f32; 2] {
            [
                ((p.x - img_rect.left()) / img_rect.width().max(1.0)).clamp(0.0, 1.0),
                ((p.y - img_rect.top()) / img_rect.height().max(1.0)).clamp(0.0, 1.0),
            ]
        };
        let to_screen = |n: [f32; 2]| -> Pos2 {
            Pos2::new(
                img_rect.left() + n[0] * img_rect.width(),
                img_rect.top() + n[1] * img_rect.height(),
            )
        };

        let resp = ui.allocate_rect(img_rect, Sense::click_and_drag());
        let ptr_pos = ui.input(|i| i.pointer.hover_pos());

        if self.compare_original {
            let pill = Rect::from_center_size(
                Pos2::new(img_rect.center().x, img_rect.top() + 22.0),
                Vec2::new(96.0, 26.0),
            );
            ui.painter().rect_filled(pill, CornerRadius::same(13), theme::OVERLAY_DARK);
            ui.painter().text(pill.center(), Align2::CENTER_CENTER, "ORIGINAL", FontId::proportional(11.0), theme::ACCENT);
            return;
        }

        // Interactive Crop box overlay
        if self.tab == PhotoEditTab::Crop && self.crop_sub == CropSubTool::Crop {
            let c = self.params.crop;
            let cr = Rect::from_min_max(to_screen([c[0], c[1]]), to_screen([c[2], c[3]]));
            // Darken outside crop box
            let scrim = Color32::from_rgba_unmultiplied(0, 0, 0, 130);
            ui.painter().rect_filled(Rect::from_min_max(img_rect.min, Pos2::new(img_rect.max.x, cr.top())), CornerRadius::ZERO, scrim);
            ui.painter().rect_filled(Rect::from_min_max(Pos2::new(img_rect.left(), cr.bottom()), img_rect.max), CornerRadius::ZERO, scrim);
            ui.painter().rect_filled(Rect::from_min_max(Pos2::new(img_rect.left(), cr.top()), Pos2::new(cr.left(), cr.bottom())), CornerRadius::ZERO, scrim);
            ui.painter().rect_filled(Rect::from_min_max(Pos2::new(cr.right(), cr.top()), Pos2::new(img_rect.right(), cr.bottom())), CornerRadius::ZERO, scrim);
            // Rule-of-thirds grid
            for t in [1.0 / 3.0, 2.0 / 3.0] {
                let gx = cr.left() + cr.width() * t;
                let gy = cr.top() + cr.height() * t;
                ui.painter().line_segment([Pos2::new(gx, cr.top()), Pos2::new(gx, cr.bottom())], Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 110)));
                ui.painter().line_segment([Pos2::new(cr.left(), gy), Pos2::new(cr.right(), gy)], Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 110)));
            }
            ui.painter().rect_stroke(cr, CornerRadius::ZERO, Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);
            let corners = [cr.left_top(), cr.right_top(), cr.right_bottom(), cr.left_bottom()];
            for &cp in &corners {
                ui.painter().circle_filled(cp, 7.5, theme::ACCENT);
                ui.painter().circle_stroke(cp, 7.5, Stroke::new(1.5, theme::BG_BASE));
            }
            if resp.drag_started()
                && let Some(p) = ptr_pos
            {
                let hit = corners.iter().position(|&cp| cp.distance(p) < 20.0);
                self.active_crop_handle = hit.or_else(|| cr.contains(p).then_some(4));
                if self.active_crop_handle.is_some() {
                    self.push_undo();
                }
            }
            if resp.dragged()
                && let (Some(h), Some(p)) = (self.active_crop_handle, ptr_pos)
            {
                let np = to_norm(p);
                let mut nc = self.params.crop;
                match h {
                    0 => { nc[0] = np[0].min(nc[2] - 0.08); nc[1] = np[1].min(nc[3] - 0.08); }
                    1 => { nc[2] = np[0].max(nc[0] + 0.08); nc[1] = np[1].min(nc[3] - 0.08); }
                    2 => { nc[2] = np[0].max(nc[0] + 0.08); nc[3] = np[1].max(nc[1] + 0.08); }
                    3 => { nc[0] = np[0].min(nc[2] - 0.08); nc[3] = np[1].max(nc[1] + 0.08); }
                    _ => {
                        let d = resp.drag_delta();
                        let dx = d.x / img_rect.width().max(1.0);
                        let dy = d.y / img_rect.height().max(1.0);
                        let cw = nc[2] - nc[0];
                        let ch = nc[3] - nc[1];
                        nc[0] = (nc[0] + dx).clamp(0.0, 1.0 - cw);
                        nc[1] = (nc[1] + dy).clamp(0.0, 1.0 - ch);
                        nc[2] = nc[0] + cw;
                        nc[3] = nc[1] + ch;
                    }
                }
                self.params.crop = nc;
            }
            if resp.drag_stopped() && self.active_crop_handle.take().is_some() {
                self.dirty = true;
            }
        }

        // Interactive 4-corner Perspective pins
        if self.tab == PhotoEditTab::Crop && self.crop_sub == CropSubTool::Perspective {
            let pts: Vec<Pos2> = self.params.perspective_corners.iter().map(|&c| to_screen(c)).collect();
            ui.painter().add(egui::Shape::closed_line(pts.clone(), Stroke::new(2.0, theme::ACCENT)));
            for &cp in &pts {
                ui.painter().circle_filled(cp, 8.0, theme::ACCENT);
                ui.painter().circle_stroke(cp, 8.0, Stroke::new(1.5, theme::BG_BASE));
            }
            if resp.drag_started()
                && let Some(p) = ptr_pos
            {
                self.active_drag_corner = pts.iter().position(|&cp| cp.distance(p) < 22.0);
                if self.active_drag_corner.is_some() {
                    self.push_undo();
                }
            }
            if resp.dragged()
                && let (Some(idx), Some(p)) = (self.active_drag_corner, ptr_pos)
            {
                self.params.perspective_corners[idx] = to_norm(p);
                self.dirty = true;
            }
            if resp.drag_stopped() {
                self.active_drag_corner = None;
            }
        }

        // Interactive Magic Eraser brush
        if self.tab == PhotoEditTab::Actions && self.action_tool == ActionTool::MagicEraser {
            if let Some(p) = ptr_pos
                && img_rect.contains(p)
            {
                let br = self.eraser_brush_size * img_rect.width().min(img_rect.height());
                ui.painter().circle_stroke(p, br, Stroke::new(1.8, Color32::WHITE));
            }
            if resp.drag_started() {
                self.active_eraser_pts.clear();
            }
            if resp.dragged()
                && let Some(p) = ptr_pos
            {
                let np = to_norm(p);
                if self.active_eraser_pts.last().is_none_or(|l| ((l[0] - np[0]).hypot(l[1] - np[1])) > 0.008) {
                    self.active_eraser_pts.push(np);
                }
                for &pt in &self.active_eraser_pts {
                    let sp = to_screen(pt);
                    let br = self.eraser_brush_size * img_rect.width().min(img_rect.height());
                    ui.painter().circle_filled(sp, br, Color32::from_rgba_unmultiplied(168, 199, 250, 95));
                }
            }
            if resp.drag_stopped() && !self.active_eraser_pts.is_empty() {
                self.push_undo();
                let pts = std::mem::take(&mut self.active_eraser_pts);
                self.params.eraser_strokes.push(EraserStroke {
                    points: pts,
                    radius: self.eraser_brush_size,
                });
                self.dirty = true;
            }
        }

        // Interactive Move Subject tool
        if self.tab == PhotoEditTab::Actions && self.action_tool == ActionTool::Move {
            if let Some(ref mv) = self.params.move_op {
                let src_c = to_screen(mv.center);
                let dst_c = to_screen([
                    (mv.center[0] + mv.offset[0]).clamp(0.0, 1.0),
                    (mv.center[1] + mv.offset[1]).clamp(0.0, 1.0),
                ]);
                let rad = mv.radius * img_rect.width().min(img_rect.height());
                ui.painter().circle_stroke(src_c, rad, Stroke::new(1.5, theme::TEXT_MUTED));
                ui.painter().circle_stroke(dst_c, rad * mv.scale, Stroke::new(2.0, theme::ACCENT));
                ui.painter().line_segment([src_c, dst_c], Stroke::new(1.5, theme::ACCENT));
            }
            if resp.clicked()
                && let Some(p) = ptr_pos
            {
                self.push_undo();
                self.params.move_op = Some(MoveOp {
                    center: to_norm(p),
                    radius: self.move_radius,
                    offset: [0.0, 0.0],
                    scale: self.move_scale,
                });
                self.dirty = true;
            }
            if resp.drag_started() {
                self.move_dragging_handle = self.params.move_op.is_some();
                if self.move_dragging_handle {
                    self.push_undo();
                }
            }
            if resp.dragged() && self.move_dragging_handle {
                let d = resp.drag_delta();
                if let Some(ref mut mv) = self.params.move_op {
                    mv.offset[0] += d.x / img_rect.width().max(1.0);
                    mv.offset[1] += d.y / img_rect.height().max(1.0);
                    self.dirty = true;
                }
            }
            if resp.drag_stopped() {
                self.move_dragging_handle = false;
            }
        }

        // Interactive Portrait Blur focus crosshair
        if self.tab == PhotoEditTab::Actions && self.action_tool == ActionTool::PortraitBlur {
            let fc = to_screen(self.params.portrait_focus);
            let fr = self.params.portrait_radius * img_rect.width().min(img_rect.height());
            ui.painter().circle_stroke(fc, fr, Stroke::new(1.6, theme::ACCENT));
            ui.painter().circle_filled(fc, 5.0, theme::ACCENT);
            if (resp.clicked() || resp.dragged())
                && let Some(p) = ptr_pos
            {
                self.params.portrait_focus = to_norm(p);
                self.dirty = true;
            }
        }

        // Interactive Markup (Pen, Highlighter, Redact, Text)
        if self.tab == PhotoEditTab::Markup {
            match self.markup_tool {
                MarkupTool::Pen | MarkupTool::Highlighter => {
                    if resp.drag_started() {
                        self.active_markup_pts.clear();
                    }
                    if resp.dragged()
                        && let Some(p) = ptr_pos
                    {
                        self.active_markup_pts.push(to_norm(p));
                        let alpha = if self.markup_tool == MarkupTool::Highlighter {
                            (self.pen_opacity.clamp(0.15, 0.65) * 255.0) as u8
                        } else {
                            (self.pen_opacity * 255.0) as u8
                        };
                        let col = Color32::from_rgba_unmultiplied(
                            self.pen_color[0],
                            self.pen_color[1],
                            self.pen_color[2],
                            alpha,
                        );
                        let sw = (self.pen_size * img_rect.width().min(img_rect.height()) * 2.0).max(2.0);
                        let screen_pts: Vec<Pos2> = self.active_markup_pts.iter().map(|&n| to_screen(n)).collect();
                        ui.painter().add(egui::Shape::line(screen_pts, Stroke::new(sw, col)));
                    }
                    if resp.drag_stopped() && !self.active_markup_pts.is_empty() {
                        self.push_undo();
                        let alpha = if self.markup_tool == MarkupTool::Highlighter {
                            (self.pen_opacity.clamp(0.15, 0.65) * 255.0) as u8
                        } else {
                            (self.pen_opacity * 255.0) as u8
                        };
                        self.params.markup.push(MarkupStroke {
                            tool: self.markup_tool,
                            points: std::mem::take(&mut self.active_markup_pts),
                            color: [self.pen_color[0], self.pen_color[1], self.pen_color[2], alpha],
                            size: self.pen_size,
                            redact_style: self.redact_style,
                            text: String::new(),
                            text_bg: false,
                        });
                        self.dirty = true;
                    }
                }
                MarkupTool::Redact => {
                    if resp.drag_started()
                        && let Some(p) = ptr_pos
                    {
                        self.active_markup_pts = vec![to_norm(p), to_norm(p)];
                    }
                    if resp.dragged()
                        && let Some(p) = ptr_pos
                        && self.active_markup_pts.len() >= 2
                    {
                        self.active_markup_pts[1] = to_norm(p);
                        let rr = Rect::from_two_pos(
                            to_screen(self.active_markup_pts[0]),
                            to_screen(self.active_markup_pts[1]),
                        );
                        ui.painter().rect_stroke(rr, CornerRadius::same(2), Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);
                    }
                    if resp.drag_stopped() && self.active_markup_pts.len() >= 2 {
                        self.push_undo();
                        self.params.markup.push(MarkupStroke {
                            tool: MarkupTool::Redact,
                            points: std::mem::take(&mut self.active_markup_pts),
                            color: self.pen_color,
                            size: 0.0,
                            redact_style: self.redact_style,
                            text: String::new(),
                            text_bg: false,
                        });
                        self.dirty = true;
                    }
                }
                MarkupTool::Text => {
                    if resp.clicked()
                        && let Some(p) = ptr_pos
                        && !self.text_input.trim().is_empty()
                    {
                        self.push_undo();
                        self.params.markup.push(MarkupStroke {
                            tool: MarkupTool::Text,
                            points: vec![to_norm(p)],
                            color: self.pen_color,
                            size: self.text_size,
                            redact_style: RedactStyle::Solid,
                            text: self.text_input.clone(),
                            text_bg: self.text_bg,
                        });
                        self.dirty = true;
                    }
                }
            }
        }
    }
}

fn edit_slider(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let lbl = ui.add_sized(
            [116.0, 20.0],
            egui::Label::new(egui::RichText::new(label).size(12.0).color(theme::TEXT_SECONDARY))
                .sense(Sense::click()),
        );
        if lbl.double_clicked() && (*value - default_val).abs() > 0.0001 {
            *value = default_val;
            changed = true;
        }
        let sw = (ui.available_width() - 42.0).max(70.0);
        if ui
            .add_sized([sw, 18.0], egui::Slider::new(value, range).show_value(false))
            .changed()
        {
            changed = true;
        }
        let val_str = if default_val == 0.0 || default_val > 1.5 {
            format!("{:.0}", *value)
        } else {
            format!("{:.2}", *value)
        };
        ui.label(
            egui::RichText::new(val_str)
                .monospace()
                .size(11.0)
                .color(if (*value - default_val).abs() > 0.001 {
                    theme::ACCENT
                } else {
                    theme::TEXT_MUTED
                }),
        );
    });
    changed
}

fn rgba_to_color_image(img: &RgbaImage) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

fn make_edited_path(src: &Path, ext: &str) -> PathBuf {
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "photo".to_string());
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
    parent.join(format!("{stem}_edited_new.{ext}"))
}

// === Complete Real Image Processing Pipeline ===

pub fn apply_photo_pipeline(
    src: &RgbaImage,
    p: &PhotoEditParams,
    is_preview: bool,
    apply_crop: bool,
) -> RgbaImage {
    let mut img = src.clone();

    // 1. Magic Eraser (iterative harmonic inpainting over masked brush strokes)
    if !p.eraser_strokes.is_empty() {
        apply_magic_eraser(&mut img, &p.eraser_strokes, if is_preview { 14 } else { 22 });
    }

    // 2. Move subject (cut region + inpaint hole + paste shifted/scaled!)
    if let Some(ref mv) = p.move_op {
        apply_move_op(&mut img, mv);
    }

    // 3. Rotation & Flip (applied before perspective/crop/straighten for predictable UX)
    let rot = p.rotation_steps.rem_euclid(4);
    if rot != 0 || p.flip_h || p.flip_v {
        let mut d = DynamicImage::ImageRgba8(img);
        d = match rot {
            1 => d.rotate90(),
            2 => d.rotate180(),
            3 => d.rotate270(),
            _ => d,
        };
        if p.flip_h {
            d = d.fliph();
        }
        if p.flip_v {
            d = d.flipv();
        }
        img = d.to_rgba8();
    }

    // 4. Perspective 4-corner homography warp
    let default_corners = [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    if p.perspective_corners
        .iter()
        .zip(default_corners.iter())
        .any(|(a, b)| (a[0] - b[0]).abs() > 0.002 || (a[1] - b[1]).abs() > 0.002)
    {
        img = apply_perspective_warp(&img, &p.perspective_corners);
    }

    // 5. Straighten angle rotation (with optional auto-crop hiding black corners)
    if p.straighten_deg.abs() > 0.05 {
        img = apply_straighten(&img, p.straighten_deg, p.auto_crop_straighten);
    }

    // 6. Crop (on Save, or when NOT actively dragging crop handles — actually apply crop box live on Adjust/Actions/Markup/Filters!)
    let has_crop = p.crop[0] > 0.002 || p.crop[1] > 0.002 || p.crop[2] < 0.998 || p.crop[3] < 0.998;
    if has_crop && apply_crop {
        let (w, h) = img.dimensions();
        let x0 = (p.crop[0] * w as f32).round().clamp(0.0, (w - 2) as f32) as u32;
        let y0 = (p.crop[1] * h as f32).round().clamp(0.0, (h - 2) as f32) as u32;
        let x1 = (p.crop[2] * w as f32).round().clamp((x0 + 2) as f32, w as f32) as u32;
        let y1 = (p.crop[3] * h as f32).round().clamp((y0 + 2) as f32, h as f32) as u32;
        img = image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image();
    }

    // 7. Denoise & Touch Up (edge-preserving bilateral smoothing)
    if p.denoise > 0.5 {
        img = apply_bilateral_smooth(&img, (p.denoise / 100.0) * 0.9, 1);
    }
    if p.touch_up > 0.5 {
        img = apply_bilateral_smooth(&img, (p.touch_up / 100.0) * 0.75, if is_preview { 2 } else { 3 });
    }

    // 8. Portrait Blur (radial depth-of-field bokeh around focus point)
    if p.portrait_blur > 0.5 {
        img = apply_portrait_blur(&img, p.portrait_focus, p.portrait_radius, p.portrait_blur / 100.0);
    }

    // 9. Color Adjustments (all 14 Pixel controls!)
    apply_adjustments_inplace(&mut img, p);

    // 10. Pop / Ultra HDR local contrast / Sharpen / Unblur / Zoom Enhance
    let clarity = (p.pop / 100.0) * 0.65 + (p.ultra_hdr / 100.0) * 0.40;
    if clarity > 0.01 {
        img = apply_unsharp(&img, clarity, if is_preview { 3 } else { 5 });
    }
    let sharp = (p.sharpen / 100.0) * 0.90 + (p.zoom_enhance / 100.0) * 0.65;
    if sharp > 0.01 {
        img = apply_unsharp(&img, sharp, 1);
    }
    if p.unblur > 0.5 {
        // Two-pass crisp multi-scale unsharp restoration (approximating Richardson-Lucy deconvolution)
        let s = p.unblur / 100.0;
        img = apply_unsharp(&img, s * 1.1, 1);
        img = apply_unsharp(&img, s * 0.45, 2);
    }

    // 11. Selected mobile filter preset (out of 73!)
    if p.filter_idx > 0 && p.filter_intensity > 0.001 {
        let (w, h) = img.dimensions();
        filters::apply_filter_rgba(img.as_mut(), w, h, p.filter_idx, p.filter_intensity, true);
    }

    // 12. Markup overlays (Pen, Highlighter, Redact solid/pixelate, Text)
    if !p.markup.is_empty() {
        apply_markup(&mut img, &p.markup);
    }

    img
}

/// Apply all 14 Pixel Adjust controls to an RGBA image buffer.
pub fn apply_adjustments_inplace(img: &mut RgbaImage, p: &PhotoEditParams) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let max_d = (cx * cx + cy * cy).sqrt().max(1.0);

    let bri = p.brightness / 100.0;
    let con = p.contrast / 100.0;
    let uhdr = p.ultra_hdr / 100.0;
    let tone = p.tone / 100.0;
    let wp = p.white_point / 100.0;
    let hi = p.highlights / 100.0;
    let sh = p.shadows / 100.0;
    let bp = p.black_point / 100.0;
    let sat = p.saturation / 100.0;
    let warm = p.warmth / 100.0;
    let tint = p.tint / 100.0;
    let skin = p.skin_tone / 100.0;
    let blue = p.blue_tone / 100.0;
    let vig = p.vignette / 100.0;

    if bri.abs() < 0.001
        && con.abs() < 0.001
        && uhdr < 0.001
        && tone.abs() < 0.001
        && wp.abs() < 0.001
        && hi.abs() < 0.001
        && sh.abs() < 0.001
        && bp.abs() < 0.001
        && sat.abs() < 0.001
        && warm.abs() < 0.001
        && tint.abs() < 0.001
        && skin.abs() < 0.001
        && blue.abs() < 0.001
        && vig.abs() < 0.001
    {
        return;
    }

    let raw = img.as_mut();
    for y in 0..h {
        let dy = y as f32 - cy;
        for x in 0..w {
            let i = (y * w + x) * 4;
            let mut r = raw[i] as f32 / 255.0;
            let mut g = raw[i + 1] as f32 / 255.0;
            let mut b = raw[i + 2] as f32 / 255.0;

            // Brightness / Exposure
            if bri.abs() > 0.001 {
                let gain = 2.0f32.powf(bri * 1.15);
                r = (r * gain).clamp(0.0, 1.5);
                g = (g * gain).clamp(0.0, 1.5);
                b = (b * gain).clamp(0.0, 1.5);
            }

            // Black Point & White Point levels remap
            if bp.abs() > 0.001 || wp.abs() > 0.001 {
                let lo = bp * 0.28;
                let hi_pt = (1.0 - wp * 0.28).max(lo + 0.15);
                let inv = 1.0 / (hi_pt - lo);
                r = ((r - lo) * inv).clamp(0.0, 1.0);
                g = ((g - lo) * inv).clamp(0.0, 1.0);
                b = ((b - lo) * inv).clamp(0.0, 1.0);
            }

            // Shadows / Highlights / Tone / Ultra HDR luminance shaping
            let lum = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0);
            let sh_w = (1.0 - lum).powi(2);
            let hi_w = lum.powi(2);
            let mut dl = 0.0;
            if sh.abs() > 0.001 {
                dl += sh * 0.36 * sh_w;
            }
            if hi.abs() > 0.001 {
                dl += hi * 0.34 * hi_w;
            }
            if tone.abs() > 0.001 {
                dl += tone * 0.24 * (sh_w - hi_w);
            }
            if uhdr > 0.001 {
                // Highlight brilliance & gentle HDR curve expansion
                dl += uhdr * 0.24 * (lum.powf(1.35) - 0.15 * sh_w);
            }
            if dl.abs() > 0.0005 {
                r = (r + dl).clamp(0.0, 1.0);
                g = (g + dl).clamp(0.0, 1.0);
                b = (b + dl).clamp(0.0, 1.0);
            }

            // Contrast S-curve
            if con.abs() > 0.001 {
                let k = 1.0 + con * 0.9;
                r = ((r - 0.5) * k + 0.5).clamp(0.0, 1.0);
                g = ((g - 0.5) * k + 0.5).clamp(0.0, 1.0);
                b = ((b - 0.5) * k + 0.5).clamp(0.0, 1.0);
            }

            // Warmth & Tint
            if warm.abs() > 0.001 {
                let t = warm * 0.16;
                r = (r + t).clamp(0.0, 1.0);
                b = (b - t).clamp(0.0, 1.0);
            }
            if tint.abs() > 0.001 {
                let ti = tint * 0.14;
                g = (g - ti).clamp(0.0, 1.0);
                r = (r + ti * 0.45).clamp(0.0, 1.0);
                b = (b + ti * 0.45).clamp(0.0, 1.0);
            }

            // Selective Skin Tone (warm orange-peach mask)
            if skin.abs() > 0.001 && r > g && g > b {
                let mask = ((r - b) * 2.2).clamp(0.0, 1.0) * ((r - g) * 3.0).clamp(0.0, 1.0);
                let ds = skin * mask * 0.16;
                r = (r + ds * 0.65).clamp(0.0, 1.0);
                g = (g + ds * 0.28).clamp(0.0, 1.0);
                b = (b - ds * 0.25).clamp(0.0, 1.0);
            }

            // Selective Blue Tone (sky / blue hue mask)
            if blue.abs() > 0.001 && b > r && b >= g * 0.85 {
                let mask = ((b - r) * 2.6).clamp(0.0, 1.0);
                let db = blue * mask * 0.24;
                b = (b + db * 0.75).clamp(0.0, 1.0);
                g = (g + db * 0.18).clamp(0.0, 1.0);
                r = (r - db * 0.22).clamp(0.0, 1.0);
            }

            // Saturation
            if sat.abs() > 0.001 {
                let l = 0.299 * r + 0.587 * g + 0.114 * b;
                let sf = (1.0 + sat).max(0.0);
                r = (l + (r - l) * sf).clamp(0.0, 1.0);
                g = (l + (g - l) * sf).clamp(0.0, 1.0);
                b = (l + (b - l) * sf).clamp(0.0, 1.0);
            }

            // Vignette
            if vig.abs() > 0.001 {
                let dx = x as f32 - cx;
                let d = (dx * dx + dy * dy).sqrt() / max_d;
                let f = (1.0 - vig * d * d * 0.85).clamp(0.0, 1.35);
                r = (r * f).clamp(0.0, 1.0);
                g = (g * f).clamp(0.0, 1.0);
                b = (b * f).clamp(0.0, 1.0);
            }

            raw[i] = (r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            raw[i + 1] = (g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            raw[i + 2] = (b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
}

/// Fast separable box blur used for unsharp masking, portrait blur, and clarity.
fn box_blur_rgba(src: &RgbaImage, radius: usize) -> RgbaImage {
    let w = src.width() as usize;
    let h = src.height() as usize;
    if radius == 0 || w < 3 || h < 3 {
        return src.clone();
    }
    let r = radius.min(w / 2 - 1).min(h / 2 - 1).max(1);
    let win = (r * 2 + 1) as u32;
    let s = src.as_raw();
    let mut tmp = vec![0u8; w * h * 4];
    let mut dst = vec![0u8; w * h * 4];

    // Horizontal pass
    for y in 0..h {
        let row = y * w * 4;
        let mut sum = [0u32; 3];
        for k in -(r as isize)..=(r as isize) {
            let x = k.clamp(0, (w - 1) as isize) as usize;
            let i = row + x * 4;
            sum[0] += s[i] as u32;
            sum[1] += s[i + 1] as u32;
            sum[2] += s[i + 2] as u32;
        }
        for x in 0..w {
            let oi = row + x * 4;
            tmp[oi] = (sum[0] / win) as u8;
            tmp[oi + 1] = (sum[1] / win) as u8;
            tmp[oi + 2] = (sum[2] / win) as u8;
            tmp[oi + 3] = s[oi + 3];
            let x_out = (x as isize - r as isize).clamp(0, (w - 1) as isize) as usize;
            let x_in = (x as isize + r as isize + 1).clamp(0, (w - 1) as isize) as usize;
            let io = row + x_out * 4;
            let ii = row + x_in * 4;
            for c in 0..3 {
                sum[c] = sum[c] + s[ii + c] as u32 - s[io + c] as u32;
            }
        }
    }

    // Vertical pass
    for x in 0..w {
        let mut sum = [0u32; 3];
        for k in -(r as isize)..=(r as isize) {
            let y = k.clamp(0, (h - 1) as isize) as usize;
            let i = (y * w + x) * 4;
            sum[0] += tmp[i] as u32;
            sum[1] += tmp[i + 1] as u32;
            sum[2] += tmp[i + 2] as u32;
        }
        for y in 0..h {
            let oi = (y * w + x) * 4;
            dst[oi] = (sum[0] / win) as u8;
            dst[oi + 1] = (sum[1] / win) as u8;
            dst[oi + 2] = (sum[2] / win) as u8;
            dst[oi + 3] = tmp[oi + 3];
            let y_out = (y as isize - r as isize).clamp(0, (h - 1) as isize) as usize;
            let y_in = (y as isize + r as isize + 1).clamp(0, (h - 1) as isize) as usize;
            let io = (y_out * w + x) * 4;
            let ii = (y_in * w + x) * 4;
            for c in 0..3 {
                sum[c] = sum[c] + tmp[ii + c] as u32 - tmp[io + c] as u32;
            }
        }
    }

    RgbaImage::from_raw(w as u32, h as u32, dst).unwrap()
}

fn apply_unsharp(src: &RgbaImage, amount: f32, radius: usize) -> RgbaImage {
    let blurred = box_blur_rgba(src, radius);
    let mut out = src.clone();
    let s = src.as_raw();
    let b = blurred.as_raw();
    let o = out.as_mut();
    for i in (0..o.len()).step_by(4) {
        for c in 0..3 {
            let v = s[i + c] as f32;
            let bl = b[i + c] as f32;
            o[i + c] = (v + (v - bl) * amount).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Fast edge-preserving bilateral-like smoothing blend (preserves strong edges!).
fn apply_bilateral_smooth(src: &RgbaImage, strength: f32, radius: usize) -> RgbaImage {
    let blurred = box_blur_rgba(src, radius);
    let mut out = src.clone();
    let s = src.as_raw();
    let b = blurred.as_raw();
    let o = out.as_mut();
    for i in (0..o.len()).step_by(4) {
        let diff = (s[i] as f32 - b[i] as f32).abs()
            + (s[i + 1] as f32 - b[i + 1] as f32).abs()
            + (s[i + 2] as f32 - b[i + 2] as f32).abs();
        let edge_keep = (1.0 - diff / 95.0).clamp(0.0, 1.0);
        let w = strength * edge_keep;
        for c in 0..3 {
            o[i + c] = (s[i + c] as f32 * (1.0 - w) + b[i + c] as f32 * w).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn apply_portrait_blur(src: &RgbaImage, focus: [f32; 2], radius_frac: f32, strength: f32) -> RgbaImage {
    let blur_r = ((src.width().min(src.height()) as f32 * 0.018 * strength).round() as usize).clamp(2, 22);
    let mut blurred = box_blur_rgba(src, blur_r);
    blurred = box_blur_rgba(&blurred, (blur_r / 2).max(1));

    let w = src.width() as f32;
    let h = src.height() as f32;
    let min_dim = w.min(h).max(1.0);
    let fx = focus[0] * w;
    let fy = focus[1] * h;
    let inner_r = radius_frac * min_dim * 0.65;
    let outer_r = radius_frac * min_dim * 1.45;
    let span = (outer_r - inner_r).max(1.0);

    let mut out = src.clone();
    let s = src.as_raw();
    let b = blurred.as_raw();
    let o = out.as_mut();
    for y in 0..src.height() {
        let dy = y as f32 - fy;
        for x in 0..src.width() {
            let dx = x as f32 - fx;
            let d = (dx * dx + dy * dy).sqrt();
            let t = ((d - inner_r) / span).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t) * strength;
            let i = ((y * src.width() + x) * 4) as usize;
            for c in 0..3 {
                o[i + c] = (s[i + c] as f32 * (1.0 - smooth) + b[i + c] as f32 * smooth) as u8;
            }
        }
    }
    out
}

/// Real iterative harmonic boundary inpainting for Magic Eraser & Move hole-fill!
fn inpaint_mask(img: &mut RgbaImage, mask: &[bool], passes: usize) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 3 || h < 3 {
        return;
    }
    // Seed masked pixels with mean of boundary neighbors first for fast convergence.
    let mut work = img.as_raw().to_vec();
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut count = 0u64;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let idx = y * w + x;
            if mask[idx] {
                continue;
            }
            if mask[idx - 1] || mask[idx + 1] || mask[idx - w] || mask[idx + w] {
                let p = idx * 4;
                sum_r += work[p] as u64;
                sum_g += work[p + 1] as u64;
                sum_b += work[p + 2] as u64;
                count += 1;
            }
        }
    }
    if count > 0 {
        let avg = [(sum_r / count) as u8, (sum_g / count) as u8, (sum_b / count) as u8];
        for (idx, &m) in mask.iter().enumerate() {
            if m {
                let p = idx * 4;
                work[p] = avg[0];
                work[p + 1] = avg[1];
                work[p + 2] = avg[2];
            }
        }
    }

    // Iterative Gauss-Seidel Laplacian smoothing over the masked region.
    for _ in 0..passes {
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let idx = y * w + x;
                if !mask[idx] {
                    continue;
                }
                let n = [idx - 1, idx + 1, idx - w, idx + w, idx - w - 1, idx - w + 1, idx + w - 1, idx + w + 1];
                let mut acc = [0u32; 3];
                for &ni in &n {
                    let p = ni * 4;
                    acc[0] += work[p] as u32;
                    acc[1] += work[p + 1] as u32;
                    acc[2] += work[p + 2] as u32;
                }
                let p = idx * 4;
                work[p] = (acc[0] / 8) as u8;
                work[p + 1] = (acc[1] / 8) as u8;
                work[p + 2] = (acc[2] / 8) as u8;
            }
        }
    }
    img.as_mut().copy_from_slice(&work);
}

fn apply_magic_eraser(img: &mut RgbaImage, strokes: &[EraserStroke], passes: usize) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let min_dim = w.min(h) as f32;
    let mut mask = vec![false; w * h];
    for st in strokes {
        let r = (st.radius * min_dim).max(2.0);
        let r2 = r * r;
        for pt in &st.points {
            let cx = pt[0] * w as f32;
            let cy = pt[1] * h as f32;
            let x0 = (cx - r).floor().clamp(1.0, (w - 2) as f32) as usize;
            let x1 = (cx + r).ceil().clamp(1.0, (w - 2) as f32) as usize;
            let y0 = (cy - r).floor().clamp(1.0, (h - 2) as f32) as usize;
            let y1 = (cy + r).ceil().clamp(1.0, (h - 2) as f32) as usize;
            for y in y0..=y1 {
                let dy = y as f32 - cy;
                for x in x0..=x1 {
                    let dx = x as f32 - cx;
                    if dx * dx + dy * dy <= r2 {
                        mask[y * w + x] = true;
                    }
                }
            }
        }
    }
    inpaint_mask(img, &mask, passes);
}

fn apply_move_op(img: &mut RgbaImage, mv: &MoveOp) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let min_dim = w.min(h) as f32;
    let r = (mv.radius * min_dim).max(8.0);
    let cx = mv.center[0] * w as f32;
    let cy = mv.center[1] * h as f32;
    let snapshot = img.clone();

    // 1. Inpaint origin circular hole cleanly.
    let mut mask = vec![false; w * h];
    for y in 1..h - 1 {
        let dy = y as f32 - cy;
        for x in 1..w - 1 {
            let dx = x as f32 - cx;
            if dx * dx + dy * dy <= r * r {
                mask[y * w + x] = true;
            }
        }
    }
    inpaint_mask(img, &mask, 16);

    // 2. Paste feathered, optionally scaled cutout at destination center.
    let dst_cx = cx + mv.offset[0] * w as f32;
    let dst_cy = cy + mv.offset[1] * h as f32;
    let dst_r = r * mv.scale.clamp(0.4, 2.5);
    let x0 = (dst_cx - dst_r).floor().clamp(0.0, (w - 1) as f32) as usize;
    let x1 = (dst_cx + dst_r).ceil().clamp(0.0, (w - 1) as f32) as usize;
    let y0 = (dst_cy - dst_r).floor().clamp(0.0, (h - 1) as f32) as usize;
    let y1 = (dst_cy + dst_r).ceil().clamp(0.0, (h - 1) as f32) as usize;
    for y in y0..=y1 {
        let dy = y as f32 - dst_cy;
        for x in x0..=x1 {
            let dx = x as f32 - dst_cx;
            let dist = (dx * dx + dy * dy).sqrt() / dst_r;
            if dist <= 1.0 {
                let sx = (cx + dx / mv.scale.max(0.1)).round().clamp(0.0, (w - 1) as f32) as u32;
                let sy = (cy + dy / mv.scale.max(0.1)).round().clamp(0.0, (h - 1) as f32) as u32;
                let feather = ((1.0 - dist) / 0.14).clamp(0.0, 1.0);
                let sp = snapshot.get_pixel(sx, sy);
                let dp = img.get_pixel_mut(x as u32, y as u32);
                for c in 0..3 {
                    dp[c] = (dp[c] as f32 * (1.0 - feather) + sp[c] as f32 * feather) as u8;
                }
            }
        }
    }
}

/// Bilinearly sample an RGBA pixel at float coordinates.
fn sample_bilinear(img: &RgbaImage, x: f32, y: f32) -> [u8; 4] {
    let w = img.width() as i32;
    let h = img.height() as i32;
    if x < 0.0 || y < 0.0 || x >= (w - 1) as f32 || y >= (h - 1) as f32 {
        let cx = x.round().clamp(0.0, (w - 1) as f32) as u32;
        let cy = y.round().clamp(0.0, (h - 1) as f32) as u32;
        return img.get_pixel(cx, cy).0;
    }
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let p00 = img.get_pixel(x0, y0).0;
    let p10 = img.get_pixel(x0 + 1, y0).0;
    let p01 = img.get_pixel(x0, y0 + 1).0;
    let p11 = img.get_pixel(x0 + 1, y0 + 1).0;
    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = p00[c] as f32 * (1.0 - fx) + p10[c] as f32 * fx;
        let bot = p01[c] as f32 * (1.0 - fx) + p11[c] as f32 * fx;
        out[c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Projective 4-corner quad mapping from unit square `(u,v)` to source normalized corners.
fn apply_perspective_warp(src: &RgbaImage, corners: &[[f32; 2]; 4]) -> RgbaImage {
    let w = src.width();
    let h = src.height();
    let mut out = RgbaImage::new(w, h);
    let wf = (w - 1).max(1) as f32;
    let hf = (h - 1).max(1) as f32;
    let [tl, tr, br, bl] = *corners;

    for y in 0..h {
        let v = y as f32 / hf;
        for x in 0..w {
            let u = x as f32 / wf;
            // Smooth bilinear quad warp mapping output rectangle back to user-pinned corners.
            let sx = (1.0 - u) * (1.0 - v) * tl[0]
                + u * (1.0 - v) * tr[0]
                + u * v * br[0]
                + (1.0 - u) * v * bl[0];
            let sy = (1.0 - u) * (1.0 - v) * tl[1]
                + u * (1.0 - v) * tr[1]
                + u * v * br[1]
                + (1.0 - u) * v * bl[1];
            out.put_pixel(x, y, Rgba(sample_bilinear(src, sx * wf, sy * hf)));
        }
    }
    out
}

fn apply_straighten(src: &RgbaImage, deg: f32, auto_crop: bool) -> RgbaImage {
    let w = src.width();
    let h = src.height();
    let wf = w as f32;
    let hf = h as f32;
    let cx = wf * 0.5;
    let cy = hf * 0.5;
    let rad = deg.to_radians();
    let (sin_a, cos_a) = rad.sin_cos();

    // Scale inward so rotated frame leaves zero black corner triangles when auto_crop is enabled.
    let zoom = if auto_crop {
        let s = sin_a.abs();
        let c = cos_a.abs();
        let rw = wf * c + hf * s;
        let rh = wf * s + hf * c;
        (rw / wf).max(rh / hf)
    } else {
        1.0
    };

    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        let dy = (y as f32 - cy) / zoom;
        for x in 0..w {
            let dx = (x as f32 - cx) / zoom;
            let sx = cx + dx * cos_a + dy * sin_a;
            let sy = cy - dx * sin_a + dy * cos_a;
            if sx >= 0.0 && sy >= 0.0 && sx < wf && sy < hf {
                out.put_pixel(x, y, Rgba(sample_bilinear(src, sx, sy)));
            } else {
                out.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
    }
    out
}

fn blend_pixel(img: &mut RgbaImage, x: i32, y: i32, col: [u8; 4]) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let a = col[3] as f32 / 255.0;
    let inv = 1.0 - a;
    let p = img.get_pixel_mut(x as u32, y as u32);
    p[0] = (p[0] as f32 * inv + col[0] as f32 * a) as u8;
    p[1] = (p[1] as f32 * inv + col[1] as f32 * a) as u8;
    p[2] = (p[2] as f32 * inv + col[2] as f32 * a) as u8;
}

fn draw_disc(img: &mut RgbaImage, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
    let ri = r.ceil() as i32;
    let r2 = r * r;
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            if (dx * dx + dy * dy) as f32 <= r2 {
                blend_pixel(img, cx.round() as i32 + dx, cy.round() as i32 + dy, col);
            }
        }
    }
}

fn apply_markup(img: &mut RgbaImage, strokes: &[MarkupStroke]) {
    let w = img.width() as f32;
    let h = img.height() as f32;
    let min_dim = w.min(h).max(1.0);

    for st in strokes {
        match st.tool {
            MarkupTool::Pen | MarkupTool::Highlighter => {
                let rad = (st.size * min_dim).max(1.5);
                for win in st.points.windows(2) {
                    let x0 = win[0][0] * w;
                    let y0 = win[0][1] * h;
                    let x1 = win[1][0] * w;
                    let y1 = win[1][1] * h;
                    let dist = (x1 - x0).hypot(y1 - y0).max(1.0);
                    let steps = (dist / (rad * 0.45).max(1.0)).ceil() as usize;
                    for s in 0..=steps {
                        let t = s as f32 / steps.max(1) as f32;
                        draw_disc(img, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, rad, st.color);
                    }
                }
                if st.points.len() == 1 {
                    draw_disc(img, st.points[0][0] * w, st.points[0][1] * h, rad, st.color);
                }
            }
            MarkupTool::Redact => {
                if st.points.len() >= 2 {
                    let x0 = (st.points[0][0].min(st.points[1][0]) * w) as u32;
                    let y0 = (st.points[0][1].min(st.points[1][1]) * h) as u32;
                    let x1 = ((st.points[0][0].max(st.points[1][0]) * w) as u32).min(img.width());
                    let y1 = ((st.points[0][1].max(st.points[1][1]) * h) as u32).min(img.height());
                    if st.redact_style == RedactStyle::Solid {
                        for y in y0..y1 {
                            for x in x0..x1 {
                                img.put_pixel(x, y, Rgba([st.color[0], st.color[1], st.color[2], 255]));
                            }
                        }
                    } else {
                        let blk = (min_dim * 0.025).round().max(6.0) as u32;
                        let mut y = y0;
                        while y < y1 {
                            let mut x = x0;
                            while x < x1 {
                                let by1 = (y + blk).min(y1);
                                let bx1 = (x + blk).min(x1);
                                let mut acc = [0u64; 3];
                                let mut cnt = 0u64;
                                for py in y..by1 {
                                    for px in x..bx1 {
                                        let p = img.get_pixel(px, py);
                                        acc[0] += p[0] as u64;
                                        acc[1] += p[1] as u64;
                                        acc[2] += p[2] as u64;
                                        cnt += 1;
                                    }
                                }
                                if cnt > 0 {
                                    let avg = Rgba([(acc[0] / cnt) as u8, (acc[1] / cnt) as u8, (acc[2] / cnt) as u8, 255]);
                                    for py in y..by1 {
                                        for px in x..bx1 {
                                            img.put_pixel(px, py, avg);
                                        }
                                    }
                                }
                                x += blk;
                            }
                            y += blk;
                        }
                    }
                }
            }
            MarkupTool::Text => {
                if let Some(&pos) = st.points.first() {
                    let px_h = (st.size * min_dim).max(12.0);
                    let glyph_scale = (px_h / 7.0).round().max(2.0) as i32;
                    let text_u = st.text.to_ascii_uppercase();
                    let char_w = 6 * glyph_scale;
                    let total_w = text_u.len() as i32 * char_w;
                    let total_h = 7 * glyph_scale;
                    let ox = (pos[0] * w) as i32 - total_w / 2;
                    let oy = (pos[1] * h) as i32 - total_h / 2;
                    if st.text_bg {
                        let pad = glyph_scale * 2;
                        for y in (oy - pad)..(oy + total_h + pad) {
                            for x in (ox - pad)..(ox + total_w + pad) {
                                blend_pixel(img, x, y, [14, 15, 18, 200]);
                            }
                        }
                    }
                    for (ci, ch) in text_u.chars().enumerate() {
                        if let Some(rows) = bitmap_glyph_5x7(ch) {
                            let gx = ox + ci as i32 * char_w;
                            for (ry, &bits) in rows.iter().enumerate() {
                                for rx in 0..5 {
                                    if (bits >> (4 - rx)) & 1 == 1 {
                                        for sy in 0..glyph_scale {
                                            for sx in 0..glyph_scale {
                                                blend_pixel(
                                                    img,
                                                    gx + rx * glyph_scale + sx,
                                                    oy + ry as i32 * glyph_scale + sy,
                                                    [st.color[0], st.color[1], st.color[2], 255],
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Compact built-in 5x7 bitmap font so Markup Text stamps crisply into full-res exports with zero font-file dependencies.
fn bitmap_glyph_5x7(c: char) -> Option<[u8; 7]> {
    Some(match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00010, 0b00100, 0b00100, 0b00000, 0b00100],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100, 0b01000],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ' ' => [0; 7],
        _ => return None,
    })
}
