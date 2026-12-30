use crate::converter::{ConverterOutput, ImageConverter};
use crate::decoder::{self, DecodedFullMedia};
use crate::models::{format_bytes, format_duration_ms, format_timestamp, AppSettings, MediaItem, MediaMeta, MediaType};
use crate::photo_editor::{PhotoEditor, PhotoEditorOutput};
use crate::theme::{self, Icon};
use crate::thumbs::ThumbService;
use crate::video_editor::{VideoEditor, VideoEditorOutput};
use crate::video_player::VideoPlayer;
use crossbeam_channel::{unbounded, Receiver};
use egui::{Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum ViewerAction {
    Close,
    ToggleFavorite { id: i64 },
    OpenInExplorer { path: String },
    OpenExternal { path: String },
    CopyPath { path: String },
    CopyImage { path: String, ext: String },
    DeleteItem { id: i64, path: String },
    ToggleFullscreen,
    VolumeChanged(f32),
    LoopChanged(bool),
    MediaSaved(PathBuf),
    MediaOverwritten(PathBuf),
    Toast(String),
}

enum DecodeMsg {
    ImageReady {
        id: i64,
        result: Result<DecodedFullMedia, String>,
    },
    MetaReady {
        id: i64,
        meta: MediaMeta,
    },
}

pub struct FullscreenViewer {
    pub playlist: Vec<usize>,
    pub cursor: usize,
    pub is_standalone_cli: bool,

    current_id: Option<i64>,
    current_tex: Option<egui::TextureHandle>,
    anim_frames: Vec<(egui::TextureHandle, Duration)>,
    anim_idx: usize,
    anim_timer: Instant,
    decode_error: Option<String>,
    loading: bool,

    prefetch_cache: Option<(i64, egui::TextureHandle)>,

    zoom: f32,
    target_zoom: f32,
    zoom_anchor: Option<Pos2>,
    pan: Vec2,
    rotation_steps: i32,
    flip_h: bool,
    flip_v: bool,

    // In-built editors & converter
    photo_editor: Option<PhotoEditor>,
    video_editor: Option<VideoEditor>,
    converter: Option<ImageConverter>,
    edit_mode: bool,
    convert_open: bool,

    video_player: Option<VideoPlayer>,

    show_info: bool,
    current_meta: Option<MediaMeta>,

    last_mouse_move: Instant,
    last_mouse_pos: Option<Pos2>,
    slideshow_active: bool,
    slideshow_last_tick: Instant,
    show_filmstrip: bool,
    is_fullscreen: bool,

    decode_tx: crossbeam_channel::Sender<DecodeMsg>,
    decode_rx: Receiver<DecodeMsg>,
}

impl FullscreenViewer {
    pub fn new(show_filmstrip: bool) -> Self {
        let (decode_tx, decode_rx) = unbounded();
        Self {
            playlist: Vec::new(),
            cursor: 0,
            is_standalone_cli: false,
            current_id: None,
            current_tex: None,
            anim_frames: Vec::new(),
            anim_idx: 0,
            anim_timer: Instant::now(),
            decode_error: None,
            loading: false,
            prefetch_cache: None,
            zoom: 1.0,
            target_zoom: 1.0,
            zoom_anchor: None,
            pan: Vec2::ZERO,
            rotation_steps: 0,
            flip_h: false,
            flip_v: false,
            photo_editor: None,
            video_editor: None,
            converter: None,
            edit_mode: false,
            convert_open: false,
            video_player: None,
            show_info: false,
            current_meta: None,
            last_mouse_move: Instant::now(),
            last_mouse_pos: None,
            slideshow_active: false,
            slideshow_last_tick: Instant::now(),
            show_filmstrip,
            is_fullscreen: false,
            decode_tx,
            decode_rx,
        }
    }

    pub fn open(
        &mut self,
        playlist: Vec<usize>,
        start_cursor: usize,
        items: &[MediaItem],
        settings: &AppSettings,
        standalone_cli: bool,
        ctx: &egui::Context,
    ) {
        self.playlist = playlist;
        self.cursor = start_cursor.min(self.playlist.len().saturating_sub(1));
        self.is_standalone_cli = standalone_cli;
        self.slideshow_active = false;
        self.show_filmstrip = settings.show_filmstrip;
        self.last_mouse_move = Instant::now();
        self.load_current(items, settings, ctx);
    }

    pub fn close(&mut self) {
        self.video_player = None;
        self.photo_editor = None;
        self.video_editor = None;
        self.converter = None;
        self.edit_mode = false;
        self.convert_open = false;
        self.current_tex = None;
        self.anim_frames.clear();
        self.prefetch_cache = None;
        self.current_id = None;
        self.slideshow_active = false;
    }

    pub fn on_item_removed(
        &mut self,
        removed_id: i64,
        items: &[MediaItem],
        settings: &AppSettings,
        ctx: &egui::Context,
    ) -> bool {
        let cur_id = self.current_id;
        self.playlist.retain(|&idx| items.get(idx).is_some_and(|m| m.id != removed_id));
        if self.playlist.is_empty() {
            self.close();
            return false;
        }
        if cur_id == Some(removed_id) {
            self.cursor = self.cursor.min(self.playlist.len() - 1);
            self.load_current(items, settings, ctx);
        }
        true
    }

    fn load_current(&mut self, items: &[MediaItem], settings: &AppSettings, ctx: &egui::Context) {
        self.video_player = None;
        self.photo_editor = None;
        self.video_editor = None;
        self.converter = None;
        self.edit_mode = false;
        self.convert_open = false;
        self.current_tex = None;
        self.anim_frames.clear();
        self.anim_idx = 0;
        self.decode_error = None;
        self.current_meta = None;
        self.zoom = 1.0;
        self.target_zoom = 1.0;
        self.zoom_anchor = None;
        self.pan = Vec2::ZERO;
        self.rotation_steps = 0;
        self.flip_h = false;
        self.flip_v = false;
        self.slideshow_last_tick = Instant::now();

        let Some(&idx) = self.playlist.get(self.cursor) else {
            return;
        };
        let Some(item) = items.get(idx) else {
            return;
        };
        let id = item.id;
        self.current_id = Some(id);
        let path = PathBuf::from(&item.path);
        let ext = item.ext.to_string();
        let mtype = item.media_type;

        {
            let tx = self.decode_tx.clone();
            let p = path.clone();
            let c = ctx.clone();
            std::thread::Builder::new()
                .name("lipi-meta".into())
                .spawn(move || {
                    let meta = decoder::probe_full_metadata(&p, mtype);
                    let _ = tx.send(DecodeMsg::MetaReady { id, meta });
                    c.request_repaint();
                })
                .ok();
        }

        if mtype == MediaType::Video {
            self.loading = false;
            self.video_player = Some(VideoPlayer::open(
                path,
                settings.video_volume,
                settings.video_loop,
                settings.autoplay_videos,
                ctx.clone(),
            ));
            return;
        }

        if let Some((pid, tex)) = self.prefetch_cache.take()
            && pid == id
        {
            self.current_tex = Some(tex);
            self.loading = false;
            self.schedule_prefetch_next(items, ctx);
            return;
        }

        self.loading = true;
        let tx = self.decode_tx.clone();
        let c = ctx.clone();
        std::thread::Builder::new()
            .name("lipi-full-decode".into())
            .spawn(move || {
                let res = decoder::decode_full_image(&path, &ext, 4096);
                let _ = tx.send(DecodeMsg::ImageReady { id, result: res });
                c.request_repaint();
            })
            .ok();
    }

    fn schedule_prefetch_next(&mut self, items: &[MediaItem], ctx: &egui::Context) {
        if self.playlist.len() <= 1 {
            return;
        }
        let next_cursor = (self.cursor + 1) % self.playlist.len();
        let Some(&next_idx) = self.playlist.get(next_cursor) else {
            return;
        };
        let Some(next_item) = items.get(next_idx) else {
            return;
        };
        if next_item.media_type != MediaType::Image || next_item.ext.as_ref() == "gif" {
            return;
        }
        let nid = next_item.id;
        let np = PathBuf::from(&next_item.path);
        let next_ext = next_item.ext.to_string();
        let tx = self.decode_tx.clone();
        let c = ctx.clone();
        std::thread::Builder::new()
            .name("lipi-prefetch".into())
            .spawn(move || {
                if let Ok(DecodedFullMedia::Static(img)) = decoder::decode_full_image(&np, &next_ext, 2560) {
                    let _ = tx.send(DecodeMsg::ImageReady {
                        id: nid,
                        result: Ok(DecodedFullMedia::Static(img)),
                    });
                    c.request_repaint();
                }
            })
            .ok();
    }

    fn navigate(&mut self, delta: isize, items: &[MediaItem], settings: &AppSettings, ctx: &egui::Context) {
        if self.playlist.is_empty() {
            return;
        }
        let len = self.playlist.len() as isize;
        let next = (self.cursor as isize + delta).rem_euclid(len) as usize;
        if next != self.cursor {
            self.cursor = next;
            self.load_current(items, settings, ctx);
        }
    }

    fn poll_decode(&mut self, items: &[MediaItem], ctx: &egui::Context) {
        while let Ok(msg) = self.decode_rx.try_recv() {
            match msg {
                DecodeMsg::MetaReady { id, meta } => {
                    if self.current_id == Some(id) {
                        self.current_meta = Some(meta);
                    }
                }
                DecodeMsg::ImageReady { id, result } => {
                    if self.current_id == Some(id) {
                        self.loading = false;
                        match result {
                            Ok(DecodedFullMedia::Static(img)) => {
                                let tex = ctx.load_texture(
                                    format!("full_{id}"),
                                    img,
                                    egui::TextureOptions::LINEAR,
                                );
                                self.current_tex = Some(tex);
                                self.schedule_prefetch_next(items, ctx);
                            }
                            Ok(DecodedFullMedia::Animated(frames)) => {
                                self.anim_frames = frames
                                    .into_iter()
                                    .enumerate()
                                    .map(|(i, (img, d))| {
                                        (
                                            ctx.load_texture(
                                                format!("anim_{id}_{i}"),
                                                img,
                                                egui::TextureOptions::LINEAR,
                                            ),
                                            d,
                                        )
                                    })
                                    .collect();
                                self.anim_idx = 0;
                                self.anim_timer = Instant::now();
                            }
                            Err(e) => {
                                self.decode_error = Some(e);
                            }
                        }
                    } else if let Ok(DecodedFullMedia::Static(img)) = result {
                        let next_id = self
                            .playlist
                            .get((self.cursor + 1) % self.playlist.len().max(1))
                            .and_then(|&idx| items.get(idx))
                            .map(|m| m.id);
                        if next_id == Some(id) {
                            let tex = ctx.load_texture(
                                format!("pre_{id}"),
                                img,
                                egui::TextureOptions::LINEAR,
                            );
                            self.prefetch_cache = Some((id, tex));
                        }
                    }
                }
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        items: &[MediaItem],
        settings: &AppSettings,
        thumbs: &mut ThumbService,
    ) -> Vec<ViewerAction> {
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();
        self.poll_decode(items, &ctx);

        let Some(&item_idx) = self.playlist.get(self.cursor) else {
            return actions;
        };
        let Some(item) = items.get(item_idx).cloned() else {
            return actions;
        };

        let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
        if pointer_pos != self.last_mouse_pos {
            self.last_mouse_pos = pointer_pos;
            self.last_mouse_move = Instant::now();
        }
        let chrome_visible = self.last_mouse_move.elapsed() < Duration::from_secs(3)
            || self.show_info
            || self.edit_mode
            || self.convert_open
            || (self.video_player.as_ref().is_some_and(|vp| !vp.snapshot().playing))
            || self.decode_error.is_some();

        if !self.anim_frames.is_empty() {
            let cur_delay = self.anim_frames[self.anim_idx].1;
            if self.anim_timer.elapsed() >= cur_delay {
                self.anim_idx = (self.anim_idx + 1) % self.anim_frames.len();
                self.anim_timer = Instant::now();
            }
            ctx.request_repaint_after(cur_delay.min(Duration::from_millis(100)));
        }

        if self.slideshow_active && item.media_type == MediaType::Image {
            let interval = Duration::from_secs_f32(settings.slideshow_interval_secs.max(1.5));
            if self.slideshow_last_tick.elapsed() >= interval {
                self.navigate(1, items, settings, &ctx);
                return actions;
            }
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        let (esc, left, right, space, key_f, key_i, key_r, shift, key_m, key_j, key_l, key_comma, key_dot, key_del, key_f11, key_0, key_plus, key_minus) =
            ctx.input(|i| {
                (
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::ArrowLeft),
                    i.key_pressed(Key::ArrowRight),
                    i.key_pressed(Key::Space),
                    i.key_pressed(Key::F),
                    i.key_pressed(Key::I),
                    i.key_pressed(Key::R),
                    i.modifiers.shift,
                    i.key_pressed(Key::M),
                    i.key_pressed(Key::J),
                    i.key_pressed(Key::L),
                    i.key_pressed(Key::Comma),
                    i.key_pressed(Key::Period),
                    i.key_pressed(Key::Delete),
                    i.key_pressed(Key::F11),
                    i.key_pressed(Key::Num0),
                    i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals),
                    i.key_pressed(Key::Minus),
                )
            });

        let typing = ctx.egui_wants_keyboard_input();
        if esc {
            if self.edit_mode {
                self.edit_mode = false;
                self.photo_editor = None;
                self.video_editor = None;
            } else if self.convert_open {
                self.convert_open = false;
                self.converter = None;
            } else if self.is_fullscreen {
                self.is_fullscreen = false;
                actions.push(ViewerAction::ToggleFullscreen);
            } else {
                actions.push(ViewerAction::Close);
            }
            return actions;
        }
        // Undo/Redo shortcuts when Photo Editor is open
        if let Some(ref mut pe) = self.photo_editor {
            let (ctrl, key_z, key_y) = ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.key_pressed(Key::Z), i.key_pressed(Key::Y)));
            if ctrl && key_z {
                pe.undo();
            }
            if ctrl && key_y {
                pe.redo();
            }
        }
        if key_f11 {
            self.is_fullscreen = !self.is_fullscreen;
            actions.push(ViewerAction::ToggleFullscreen);
        }
        if !self.edit_mode && !typing && left {
            self.navigate(-1, items, settings, &ctx);
        }
        if !self.edit_mode && !typing && right {
            self.navigate(1, items, settings, &ctx);
        }
        if !self.edit_mode && !typing && key_f {
            actions.push(ViewerAction::ToggleFavorite { id: item.id });
        }
        if !self.edit_mode && !typing && key_i {
            self.show_info = !self.show_info;
            if self.show_info {
                self.convert_open = false;
                self.converter = None;
            }
            self.last_mouse_move = Instant::now();
        }
        if !self.edit_mode && !typing && ctx.input(|i| i.key_pressed(Key::C)) && item.media_type == MediaType::Image {
            self.toggle_convert(&item, &ctx, &mut actions);
        }
        if !self.edit_mode && !typing && ctx.input(|i| i.key_pressed(Key::E)) {
            self.toggle_edit(&item, &ctx, &mut actions);
        }
        if !self.edit_mode && !typing && key_r && item.media_type == MediaType::Image {
            self.rotation_steps = (self.rotation_steps + if shift { 3 } else { 1 }) % 4;
            if let Some(ref mut cv) = self.converter {
                cv.sync_transforms(self.rotation_steps, self.flip_h, self.flip_v);
            }
        }
        if !self.edit_mode && !typing && key_0 {
            self.target_zoom = 1.0;
            self.zoom_anchor = None;
            self.pan = Vec2::ZERO;
        }
        if !self.edit_mode && !typing && key_plus {
            self.target_zoom = (self.target_zoom * 1.2).clamp(0.25, 12.0);
        }
        if !self.edit_mode && !typing && key_minus {
            self.target_zoom = (self.target_zoom / 1.2).clamp(0.25, 12.0);
            if self.target_zoom <= 1.02 {
                self.pan = Vec2::ZERO;
            }
        }
        if !self.edit_mode && !typing && key_del {
            actions.push(ViewerAction::DeleteItem {
                id: item.id,
                path: item.path.clone(),
            });
        }
        if let Some(ref vp) = self.video_player {
            if !self.edit_mode || !ctx.egui_wants_keyboard_input() {
                if space {
                    vp.toggle_play();
                    self.last_mouse_move = Instant::now();
                }
                if key_m {
                    vp.set_muted(!vp.snapshot().muted);
                }
                if key_j {
                    vp.skip(-10.0);
                }
                if key_l {
                    vp.skip(10.0);
                }
                if key_comma {
                    vp.step_frame(-1);
                }
                if key_dot {
                    vp.step_frame(1);
                }
            }
        } else if !self.edit_mode && space {
            self.slideshow_active = !self.slideshow_active;
            self.slideshow_last_tick = Instant::now();
        }

        // Right-side panel: Edit Photo / Edit Video panel takes priority over Info drawer!
        if self.edit_mode {
            if let Some(ref mut pe) = self.photo_editor {
                let mut pe_out = None;
                egui::Panel::right("photo_edit_panel")
                    .resizable(true)
                    .default_size(368.0)
                    .size_range(310.0..=520.0)
                    .frame(
                        egui::Frame::new()
                            .fill(theme::BG_SURFACE)
                            .inner_margin(egui::Margin::same(16))
                            .stroke(Stroke::NONE),
                    )
                    .show(ui, |ui| {
                        pe_out = pe.show_right_panel(ui);
                    });
                if let Some(out) = pe_out {
                    match out {
                        PhotoEditorOutput::Closed => {
                            self.edit_mode = false;
                            self.photo_editor = None;
                        }
                        PhotoEditorOutput::SavedNewFile(p) => {
                            actions.push(ViewerAction::MediaSaved(p));
                        }
                        PhotoEditorOutput::OverwroteFile(p) => {
                            actions.push(ViewerAction::MediaOverwritten(p));
                        }
                        PhotoEditorOutput::Error(e) => {
                            actions.push(ViewerAction::Toast(e));
                        }
                    }
                }
            } else if let Some(ref mut ve) = self.video_editor {
                let mut ve_out = None;
                egui::Panel::right("video_edit_panel")
                    .resizable(true)
                    .default_size(368.0)
                    .size_range(310.0..=520.0)
                    .frame(
                        egui::Frame::new()
                            .fill(theme::BG_SURFACE)
                            .inner_margin(egui::Margin::same(16))
                            .stroke(Stroke::NONE),
                    )
                    .show(ui, |ui| {
                        ve_out = ve.show_right_panel(ui);
                    });
                if let Some(out) = ve_out {
                    match out {
                        VideoEditorOutput::Closed => {
                            self.edit_mode = false;
                            self.video_editor = None;
                        }
                        VideoEditorOutput::Exported(p) => {
                            actions.push(ViewerAction::MediaSaved(p));
                        }
                        VideoEditorOutput::Error(e) => {
                            actions.push(ViewerAction::Toast(e));
                        }
                    }
                }
            }
        } else if self.convert_open
            && let Some(ref mut cv) = self.converter
        {
            let mut cv_out = None;
            egui::Panel::right("viewer_convert_panel")
                .resizable(true)
                .default_size(396.0)
                .size_range(340.0..=520.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme::BG_SURFACE)
                        .inner_margin(egui::Margin::same(16))
                        .stroke(Stroke::NONE),
                )
                .show(ui, |ui| {
                    cv_out = cv.show_right_panel(ui);
                });
            if let Some(out) = cv_out {
                match out {
                    ConverterOutput::Closed => {
                        self.convert_open = false;
                        self.converter = None;
                    }
                    ConverterOutput::Saved(p) => {
                        actions.push(ViewerAction::MediaSaved(p));
                    }
                    ConverterOutput::Error(e) => {
                        actions.push(ViewerAction::Toast(e));
                    }
                }
            }
        } else if self.show_info {
            egui::Panel::right("viewer_info_drawer")
                .resizable(false)
                .exact_size(320.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme::BG_SURFACE)
                        .inner_margin(egui::Margin::same(20))
                        .stroke(Stroke::NONE),
                )
                .show(ui, |ui| {
                    self.show_info_drawer(ui, &item, &mut actions);
                });
        }

        // Bottom Video Timeline Bar (exclusive to Video Edit mode!)
        if self.edit_mode
            && let (Some(ve), Some(vp)) = (&mut self.video_editor, &self.video_player)
        {
            egui::Panel::bottom("video_edit_timeline")
                .exact_size(142.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme::BG_SURFACE)
                        .inner_margin(egui::Margin::symmetric(16, 10))
                        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE)),
                )
                .show(ui, |ui| {
                    ve.show_bottom_timeline(ui, vp);
                });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG_VIEWER))
            .show(ui, |ui| {
                let rect = ui.max_rect();

                // Interactive Photo / Video Editor canvas when Edit mode is open!
                if self.edit_mode {
                    let canvas_rect = Rect::from_min_max(
                        Pos2::new(rect.left(), rect.top() + 62.0),
                        rect.max,
                    );
                    if let Some(ref mut pe) = self.photo_editor {
                        pe.show_canvas(ui, canvas_rect);
                    } else if let (Some(ve), Some(vp)) = (&mut self.video_editor, &mut self.video_player) {
                        if vp.snapshot().playing {
                            ctx.request_repaint_after(Duration::from_millis(16));
                        }
                        ve.show_canvas(ui, canvas_rect, vp);
                    }
                } else {
                let bg_resp = ui.allocate_rect(rect, Sense::click_and_drag());

                if item.media_type == MediaType::Image {
                    // Use discrete per-frame mouse wheel events (NOT multi-frame `smooth_scroll_delta`)
                    // so a single small wheel notch zooms gently and proportionally!
                    let wheel_y: f32 = ui.input(|i| {
                        i.events
                            .iter()
                            .filter_map(|e| match e {
                                egui::Event::MouseWheel { unit, delta, .. } => Some(match unit {
                                    egui::MouseWheelUnit::Point => delta.y,
                                    egui::MouseWheelUnit::Line => delta.y * 40.0,
                                    egui::MouseWheelUnit::Page => delta.y * 120.0,
                                }),
                                _ => None,
                            })
                            .sum()
                    });
                    if wheel_y.abs() > 0.01 && ui.ui_contains_pointer() {
                        // ~10% per standard 50pt wheel notch, capped so fast flicks stay controlled.
                        let step = (wheel_y * 0.0020).clamp(-0.35, 0.35);
                        self.target_zoom = (self.target_zoom * step.exp()).clamp(0.25, 12.0);
                        self.zoom_anchor = pointer_pos;
                        if self.target_zoom <= 1.01 {
                            self.pan = Vec2::ZERO;
                        }
                    }

                    // Smoothly ease `zoom` toward `target_zoom` anchored around the cursor.
                    let dz = self.target_zoom - self.zoom;
                    if dz.abs() > 0.001 {
                        let dt = ui.input(|i| i.predicted_dt).clamp(0.001, 0.05);
                        let alpha = 1.0 - (-18.0 * dt).exp();
                        let old_zoom = self.zoom;
                        self.zoom += dz * alpha;
                        if (self.target_zoom - self.zoom).abs() <= 0.001 {
                            self.zoom = self.target_zoom;
                        }
                        if self.zoom <= 1.01 && self.target_zoom <= 1.01 {
                            self.pan = Vec2::ZERO;
                        } else if let Some(p) = self.zoom_anchor.or(pointer_pos) {
                            let rel = p - rect.center() - self.pan;
                            self.pan -= rel * (self.zoom / old_zoom.max(0.01) - 1.0);
                        }
                        ctx.request_repaint();
                    }

                    if bg_resp.dragged() && self.zoom > 1.02 {
                        self.pan += bg_resp.drag_delta();
                        self.zoom_anchor = None;
                    }
                    if bg_resp.double_clicked() {
                        self.zoom_anchor = pointer_pos;
                        if self.target_zoom > 1.2 {
                            self.target_zoom = 1.0;
                            self.pan = Vec2::ZERO;
                        } else {
                            self.target_zoom = 2.0;
                        }
                    }
                } else if bg_resp.clicked()
                    && let Some(ref vp) = self.video_player
                {
                    vp.toggle_play();
                }

                // Render media
                if item.media_type == MediaType::Video {
                    let mut drew = false;
                    if let Some(ref mut vp) = self.video_player {
                        let snap = vp.snapshot();
                        if snap.playing {
                            ctx.request_repaint_after(Duration::from_millis(16));
                        }
                        if let Some(tex) = vp.poll_frame(&ctx) {
                            draw_fitted_rotated(ui.painter(), rect, tex, 1.0, Vec2::ZERO, self.rotation_steps, self.flip_h, self.flip_v);
                            drew = true;
                        }
                        if let Some(err) = snap.error {
                            ui.painter().text(
                                rect.center(),
                                Align2::CENTER_CENTER,
                                format!("Video playback error:\n{err}"),
                                FontId::proportional(15.0),
                                theme::DANGER_RED,
                            );
                            drew = true;
                        }
                    }
                    if !drew {
                        if let Some(tex) = thumbs.get_or_request(
                            item.id,
                            &item.path,
                            item.media_type,
                            &item.ext,
                            item.thumb_state,
                        ) {
                            draw_fitted_rotated(ui.painter(), rect, tex, 1.0, Vec2::ZERO, self.rotation_steps, self.flip_h, self.flip_v);
                        }
                        let pill = Rect::from_center_size(
                            Pos2::new(rect.center().x, rect.bottom() - 108.0),
                            Vec2::new(150.0, 34.0),
                        );
                        ui.painter().rect_filled(pill, CornerRadius::same(17), theme::OVERLAY_DARK);
                        ui.painter().text(
                            pill.center(),
                            Align2::CENTER_CENTER,
                            "Loading video…",
                            FontId::proportional(12.5),
                            theme::TEXT_PRIMARY,
                        );
                    }
                } else if let Some(prev_tex) = self.converter.as_ref().and_then(|c| c.live_preview_texture()) {
                    draw_fitted_rotated(ui.painter(), rect, prev_tex, self.zoom, self.pan, 0, false, false);
                } else if !self.anim_frames.is_empty() {
                    let tex = &self.anim_frames[self.anim_idx].0;
                    draw_fitted_rotated(ui.painter(), rect, tex, self.zoom, self.pan, self.rotation_steps, self.flip_h, self.flip_v);
                } else if let Some(ref tex) = self.current_tex {
                    draw_fitted_rotated(ui.painter(), rect, tex, self.zoom, self.pan, self.rotation_steps, self.flip_h, self.flip_v);
                } else if let Some(ref err) = self.decode_error {
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        format!("Could not decode image\n{err}"),
                        FontId::proportional(15.0),
                        theme::DANGER_RED,
                    );
                } else {
                    if let Some(tex) = thumbs.get_or_request(
                        item.id,
                        &item.path,
                        item.media_type,
                        &item.ext,
                        item.thumb_state,
                    ) {
                        draw_fitted_rotated(ui.painter(), rect, tex, self.zoom, self.pan, self.rotation_steps, self.flip_h, self.flip_v);
                    }
                    if self.loading {
                        let pill = Rect::from_center_size(
                            Pos2::new(rect.center().x, rect.bottom() - 108.0),
                            Vec2::new(160.0, 34.0),
                        );
                        ui.painter().rect_filled(pill, CornerRadius::same(17), theme::OVERLAY_DARK);
                        ui.painter().text(
                            pill.center(),
                            Align2::CENTER_CENTER,
                            "Loading full resolution…",
                            FontId::proportional(12.0),
                            theme::TEXT_PRIMARY,
                        );
                    }
                }
                } // end !self.edit_mode

                // Floating Left / Right circular M3 navigation chevrons.
                if chrome_visible && !self.edit_mode && self.playlist.len() > 1 {
                    let prev_rect = Rect::from_center_size(
                        Pos2::new(rect.left() + 36.0, rect.center().y),
                        Vec2::splat(48.0),
                    );
                    let prev_resp = ui.allocate_rect(prev_rect, Sense::click());
                    ui.painter().circle_filled(
                        prev_rect.center(),
                        24.0,
                        if prev_resp.hovered() {
                            theme::BG_CHIP_HOVER
                        } else {
                            theme::OVERLAY_DARK
                        },
                    );
                    ui.painter().text(
                        prev_rect.center(),
                        Align2::CENTER_CENTER,
                        "‹",
                        FontId::proportional(28.0),
                        theme::TEXT_PRIMARY,
                    );
                    if prev_resp.clicked() {
                        self.navigate(-1, items, settings, &ctx);
                    }

                    let next_rect = Rect::from_center_size(
                        Pos2::new(rect.right() - 36.0, rect.center().y),
                        Vec2::splat(48.0),
                    );
                    let next_resp = ui.allocate_rect(next_rect, Sense::click());
                    ui.painter().circle_filled(
                        next_rect.center(),
                        24.0,
                        if next_resp.hovered() {
                            theme::BG_CHIP_HOVER
                        } else {
                            theme::OVERLAY_DARK
                        },
                    );
                    ui.painter().text(
                        next_rect.center(),
                        Align2::CENTER_CENTER,
                        "›",
                        FontId::proportional(28.0),
                        theme::TEXT_PRIMARY,
                    );
                    if next_resp.clicked() {
                        self.navigate(1, items, settings, &ctx);
                    }
                }

                // Floating Material 3 Top Pill Toolbar.
                if chrome_visible {
                    let bar_w = (rect.width() - 32.0).clamp(480.0, 1280.0);
                    let top_rect = Rect::from_center_size(
                        Pos2::new(rect.center().x, rect.min.y + 36.0),
                        Vec2::new(bar_w, 48.0),
                    );
                    ui.painter().add(theme::floating_shadow().as_shape(top_rect, CornerRadius::same(24)));
                    ui.painter().rect_filled(top_rect, CornerRadius::same(24), theme::OVERLAY_DARK);
                    ui.painter().rect_stroke(
                        top_rect,
                        CornerRadius::same(24),
                        Stroke::new(1.0, theme::BORDER_SUBTLE),
                        StrokeKind::Inside,
                    );
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(top_rect.shrink2(Vec2::new(14.0, 6.0))),
                        |ui| {
                            ui.horizontal_centered(|ui| {
                                if theme::tonal_button(ui, "← Back").clicked() {
                                    actions.push(ViewerAction::Close);
                                }
                                ui.add_space(4.0);
                                let show_title = top_rect.width() >= 960.0;
                                if show_title {
                                    let max_title_w = (top_rect.width() - 840.0).clamp(60.0, 260.0);
                                    ui.add_sized(
                                        [max_title_w, 24.0],
                                        egui::Label::new(
                                            egui::RichText::new(item.file_name.as_ref())
                                                .size(13.5)
                                                .strong()
                                                .color(theme::TEXT_PRIMARY),
                                        )
                                        .truncate(),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} / {}",
                                            self.cursor + 1,
                                            self.playlist.len()
                                        ))
                                        .size(12.0)
                                        .color(theme::TEXT_MUTED),
                                    );
                                }

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if theme::danger_button(ui, "Delete")
                                        .on_hover_text("Move to Recycle Bin (Delete)")
                                        .clicked()
                                    {
                                        actions.push(ViewerAction::DeleteItem {
                                            id: item.id,
                                            path: item.path.clone(),
                                        });
                                    }
                                    if theme::chip_button(ui, self.show_info, "Info")
                                        .on_hover_text("EXIF & Media Info (I)")
                                        .clicked()
                                    {
                                        self.show_info = !self.show_info;
                                        if self.show_info {
                                            self.convert_open = false;
                                            self.converter = None;
                                        }
                                    }
                                    // CONVERT button strictly between Fullscreen and Info!
                                    if item.media_type == MediaType::Image
                                        && theme::chip_button(ui, self.convert_open, "Convert")
                                            .on_hover_text("Convert format, resize & compress (C)")
                                            .clicked()
                                    {
                                        self.toggle_convert(&item, &ctx, &mut actions);
                                    }
                                    if theme::tonal_button(
                                        ui,
                                        if self.is_fullscreen { "Exit Full" } else { "Fullscreen" },
                                    )
                                    .on_hover_text("Toggle borderless fullscreen (F11)")
                                    .clicked()
                                    {
                                        self.is_fullscreen = !self.is_fullscreen;
                                        actions.push(ViewerAction::ToggleFullscreen);
                                    }
                                    if item.media_type == MediaType::Image {
                                        if theme::chip_button(
                                            ui,
                                            self.slideshow_active,
                                            if self.slideshow_active { "Pause Show" } else { "Slideshow" },
                                        )
                                        .on_hover_text("Auto slideshow (Space)")
                                        .clicked()
                                        {
                                            self.slideshow_active = !self.slideshow_active;
                                            self.slideshow_last_tick = Instant::now();
                                        }
                                        // EDIT button strictly between Rotate and Slideshow!
                                        let edit_tint = if self.edit_mode {
                                            theme::ACCENT
                                        } else {
                                            theme::TEXT_PRIMARY
                                        };
                                        if theme::icon_circle_button(
                                            ui,
                                            Icon::Edit,
                                            "Edit photo (E)",
                                            32.0,
                                            edit_tint,
                                        )
                                        .clicked()
                                        {
                                            self.toggle_edit(&item, &ctx, &mut actions);
                                        }
                                        if theme::icon_circle_button(
                                            ui,
                                            Icon::RotateCw,
                                            "Rotate 90° (R)",
                                            32.0,
                                            theme::TEXT_PRIMARY,
                                        )
                                        .clicked()
                                        {
                                            self.rotation_steps = (self.rotation_steps + 1) % 4;
                                            if let Some(ref mut pe) = self.photo_editor {
                                                pe.sync_transforms(self.rotation_steps, self.flip_h, self.flip_v);
                                            }
                                            if let Some(ref mut cv) = self.converter {
                                                cv.sync_transforms(self.rotation_steps, self.flip_h, self.flip_v);
                                            }
                                        }
                                        if theme::icon_circle_button(
                                            ui,
                                            Icon::FlipV,
                                            "Flip Vertical",
                                            32.0,
                                            if self.flip_v { theme::ACCENT } else { theme::TEXT_PRIMARY },
                                        )
                                        .clicked()
                                        {
                                            self.flip_v = !self.flip_v;
                                            if let Some(ref mut pe) = self.photo_editor {
                                                pe.sync_transforms(self.rotation_steps, self.flip_h, self.flip_v);
                                            }
                                            if let Some(ref mut cv) = self.converter {
                                                cv.sync_transforms(self.rotation_steps, self.flip_h, self.flip_v);
                                            }
                                        }
                                        if theme::icon_circle_button(
                                            ui,
                                            Icon::FlipH,
                                            "Flip Horizontal",
                                            32.0,
                                            if self.flip_h { theme::ACCENT } else { theme::TEXT_PRIMARY },
                                        )
                                        .clicked()
                                        {
                                            self.flip_h = !self.flip_h;
                                            if let Some(ref mut pe) = self.photo_editor {
                                                pe.sync_transforms(self.rotation_steps, self.flip_h, self.flip_v);
                                            }
                                            if let Some(ref mut cv) = self.converter {
                                                cv.sync_transforms(self.rotation_steps, self.flip_h, self.flip_v);
                                            }
                                        }
                                        if !self.edit_mode
                                            && (self.zoom - 1.0).abs() > 0.02
                                            && ui
                                                .button(format!("{}%", (self.zoom * 100.0).round()))
                                                .on_hover_text("Reset zoom (0)")
                                                .clicked()
                                        {
                                            self.target_zoom = 1.0;
                                            self.zoom_anchor = None;
                                            self.pan = Vec2::ZERO;
                                        }
                                    } else {
                                        // Video Edit + Flip controls in top toolbar!
                                        let edit_tint = if self.edit_mode {
                                            theme::ACCENT
                                        } else {
                                            theme::TEXT_PRIMARY
                                        };
                                        if theme::icon_circle_button(
                                            ui,
                                            Icon::Edit,
                                            "Edit video (E)",
                                            32.0,
                                            edit_tint,
                                        )
                                        .clicked()
                                        {
                                            self.toggle_edit(&item, &ctx, &mut actions);
                                        }
                                        if theme::icon_circle_button(
                                            ui,
                                            Icon::FlipV,
                                            "Flip Vertical",
                                            32.0,
                                            if self.flip_v { theme::ACCENT } else { theme::TEXT_PRIMARY },
                                        )
                                        .clicked()
                                        {
                                            self.flip_v = !self.flip_v;
                                            if let Some(ref mut ve) = self.video_editor {
                                                ve.params.flip_v = self.flip_v;
                                            }
                                        }
                                        if theme::icon_circle_button(
                                            ui,
                                            Icon::FlipH,
                                            "Flip Horizontal",
                                            32.0,
                                            if self.flip_h { theme::ACCENT } else { theme::TEXT_PRIMARY },
                                        )
                                        .clicked()
                                        {
                                            self.flip_h = !self.flip_h;
                                            if let Some(ref mut ve) = self.video_editor {
                                                ve.params.flip_h = self.flip_h;
                                            }
                                        }
                                    }
                                    let heart_btn = theme::icon_circle_button(
                                        ui,
                                        if item.is_favorite { Icon::HeartFilled } else { Icon::Heart },
                                        "Toggle Favorite (F)",
                                        32.0,
                                        if item.is_favorite {
                                            theme::FAVORITE_RED
                                        } else {
                                            theme::TEXT_PRIMARY
                                        },
                                    );
                                    if heart_btn.clicked() {
                                        actions.push(ViewerAction::ToggleFavorite { id: item.id });
                                    }
                                    if theme::tonal_button(ui, "Explorer")
                                        .on_hover_text("Show in File Explorer")
                                        .clicked()
                                    {
                                        actions.push(ViewerAction::OpenInExplorer {
                                            path: item.path.clone(),
                                        });
                                    }
                                    if theme::chip_button(ui, self.show_filmstrip, "Strip")
                                        .on_hover_text("Toggle thumbnail filmstrip")
                                        .clicked()
                                    {
                                        self.show_filmstrip = !self.show_filmstrip;
                                    }
                                });
                            });
                        },
                    );
                }

                // Floating Material 3 Video Controls Pill (hidden in Edit mode, where bottom timeline takes over!).
                if chrome_visible
                    && !self.edit_mode
                    && let Some(ref vp) = self.video_player
                {
                    let bottom_offset = if self.show_filmstrip && self.playlist.len() > 1 {
                        82.0
                    } else {
                        20.0
                    };
                    let bar_w = (rect.width() - 48.0).clamp(380.0, 900.0);
                    let bar_rect = Rect::from_center_size(
                        Pos2::new(rect.center().x, rect.max.y - bottom_offset - 38.0),
                        Vec2::new(bar_w, 74.0),
                    );
                    ui.painter().add(theme::floating_shadow().as_shape(bar_rect, CornerRadius::same(24)));
                    ui.painter()
                        .rect_filled(bar_rect, CornerRadius::same(24), theme::OVERLAY_DARK);
                    ui.painter().rect_stroke(
                        bar_rect,
                        CornerRadius::same(24),
                        Stroke::new(1.0, theme::BORDER_SUBTLE),
                        StrokeKind::Inside,
                    );

                    let snap = vp.snapshot();
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(bar_rect.shrink2(Vec2::new(18.0, 10.0))),
                        |ui| {
                            ui.horizontal(|ui| {
                                let cur_ms = (snap.position_secs * 1000.0) as u64;
                                let dur_ms = (snap.duration_secs * 1000.0) as u64;
                                ui.label(
                                    egui::RichText::new(format_duration_ms(cur_ms))
                                        .monospace()
                                        .size(11.5)
                                        .color(theme::TEXT_PRIMARY),
                                );
                                let mut pos = snap.position_secs;
                                let max_dur = snap.duration_secs.max(0.1);
                                let slider_w = (ui.available_width() - 56.0).max(100.0);
                                let resp = ui.add_sized(
                                    [slider_w, 18.0],
                                    egui::Slider::new(&mut pos, 0.0..=max_dur).show_value(false),
                                );
                                if resp.changed() || resp.drag_stopped() {
                                    vp.seek(pos);
                                }
                                ui.label(
                                    egui::RichText::new(format_duration_ms(dur_ms))
                                        .monospace()
                                        .size(11.5)
                                        .color(theme::TEXT_SECONDARY),
                                );
                            });

                            ui.horizontal(|ui| {
                                if ui
                                    .button(if snap.playing { "Pause" } else { "Play" })
                                    .on_hover_text("Space")
                                    .clicked()
                                {
                                    vp.toggle_play();
                                }
                                if ui.button("-10s").on_hover_text("Back 10s (J)").clicked() {
                                    vp.skip(-10.0);
                                }
                                if ui.button("+10s").on_hover_text("Forward 10s (L)").clicked() {
                                    vp.skip(10.0);
                                }
                                if ui.button("‹|").on_hover_text("Prev frame (,)").clicked() {
                                    vp.step_frame(-1);
                                }
                                if ui.button("|›").on_hover_text("Next frame (.)").clicked() {
                                    vp.step_frame(1);
                                }
                                if ui.selectable_label(snap.looping, "Loop").clicked() {
                                    let nl = !snap.looping;
                                    vp.set_loop(nl);
                                    actions.push(ViewerAction::LoopChanged(nl));
                                }

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui
                                        .button("External")
                                        .on_hover_text("Open video in external default player")
                                        .clicked()
                                    {
                                        actions.push(ViewerAction::OpenExternal {
                                            path: item.path.clone(),
                                        });
                                    }

                                    egui::ComboBox::from_id_salt("video_speed")
                                        .selected_text(format!("{}x", snap.speed))
                                        .width(64.0)
                                        .show_ui(ui, |ui| {
                                            for sp in [0.25f32, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
                                                if ui
                                                    .selectable_label((snap.speed - sp).abs() < 0.01, format!("{sp}x"))
                                                    .clicked()
                                                {
                                                    vp.set_speed(sp);
                                                }
                                            }
                                        });

                                    if snap.has_audio {
                                        let mut vol = snap.volume;
                                        let vresp = ui.add_sized(
                                            [84.0, 16.0],
                                            egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false),
                                        );
                                        if vresp.changed() {
                                            vp.set_volume(vol);
                                            actions.push(ViewerAction::VolumeChanged(vol));
                                        }
                                        if ui
                                            .button(if snap.muted || snap.volume < 0.01 { "Muted" } else { "Vol" })
                                            .on_hover_text("Mute (M)")
                                            .clicked()
                                        {
                                            vp.set_muted(!snap.muted);
                                        }
                                    } else {
                                        ui.label(
                                            egui::RichText::new("No audio")
                                                .size(11.0)
                                                .color(theme::TEXT_MUTED),
                                        );
                                    }
                                });
                            });
                        },
                    );
                }

                // Floating Rounded Mini Filmstrip Pill (hidden in Edit mode).
                if chrome_visible && !self.edit_mode && self.show_filmstrip && self.playlist.len() > 1 {
                    let thumb_s = 44.0;
                    let step = thumb_s + 6.0;
                    let max_visible = ((rect.width() - 64.0) / step).floor().max(1.0) as usize;
                    let half = max_visible / 2;
                    let start = self.cursor.saturating_sub(half);
                    let end = (start + max_visible).min(self.playlist.len());
                    let count = end - start;
                    let total_w = count as f32 * step - 6.0;
                    let pill_rect = Rect::from_center_size(
                        Pos2::new(rect.center().x, rect.bottom() - 40.0),
                        Vec2::new(total_w + 20.0, 60.0),
                    );
                    ui.painter().add(theme::floating_shadow().as_shape(pill_rect, CornerRadius::same(18)));
                    ui.painter()
                        .rect_filled(pill_rect, CornerRadius::same(18), theme::OVERLAY_DARK);
                    ui.painter().rect_stroke(
                        pill_rect,
                        CornerRadius::same(18),
                        Stroke::new(1.0, theme::BORDER_SUBTLE),
                        StrokeKind::Inside,
                    );

                    let mut x = pill_rect.left() + 10.0;
                    let mut clicked_cursor = None;
                    for c in start..end {
                        let idx = self.playlist[c];
                        if let Some(m) = items.get(idx) {
                            let tr = Rect::from_min_size(
                                Pos2::new(x, pill_rect.center().y - thumb_s * 0.5),
                                Vec2::new(thumb_s, thumb_s),
                            );
                            let t_resp = ui.allocate_rect(tr, Sense::click());
                            ui.painter().rect_filled(
                                tr,
                                CornerRadius::same(9),
                                theme::BG_TILE_PLACEHOLDER,
                            );
                            if let Some(tex) = thumbs.get_or_request(
                                m.id,
                                &m.path,
                                m.media_type,
                                &m.ext,
                                m.thumb_state,
                            ) {
                                crate::grid_view::draw_image_cover_rounded(
                                    ui,
                                    tr,
                                    tex,
                                    CornerRadius::same(9),
                                );
                            }
                            if c == self.cursor {
                                ui.painter().rect_stroke(
                                    tr,
                                    CornerRadius::same(9),
                                    Stroke::new(2.2, theme::ACCENT),
                                    StrokeKind::Inside,
                                );
                            }
                            if t_resp.clicked() {
                                clicked_cursor = Some(c);
                            }
                        }
                        x += step;
                    }
                    if let Some(nc) = clicked_cursor {
                        self.cursor = nc;
                        self.load_current(items, settings, &ctx);
                    }
                }
            });

        actions
    }

    fn toggle_convert(&mut self, item: &MediaItem, ctx: &egui::Context, actions: &mut Vec<ViewerAction>) {
        if self.convert_open {
            self.convert_open = false;
            self.converter = None;
            return;
        }
        self.show_info = false;
        self.edit_mode = false;
        self.photo_editor = None;
        self.video_editor = None;
        self.slideshow_active = false;
        match ImageConverter::open(
            PathBuf::from(&item.path),
            item.ext.to_string(),
            item.size_bytes,
            self.rotation_steps,
            self.flip_h,
            self.flip_v,
            ctx,
        ) {
            Ok(cv) => {
                self.converter = Some(cv);
                self.convert_open = true;
            }
            Err(e) => actions.push(ViewerAction::Toast(format!("Could not open converter: {e}"))),
        }
    }

    fn toggle_edit(&mut self, item: &MediaItem, ctx: &egui::Context, actions: &mut Vec<ViewerAction>) {
        if self.edit_mode {
            self.edit_mode = false;
            self.photo_editor = None;
            self.video_editor = None;
            return;
        }
        self.show_info = false;
        self.convert_open = false;
        self.converter = None;
        self.slideshow_active = false;
        if item.media_type == MediaType::Image {
            match PhotoEditor::open(
                PathBuf::from(&item.path),
                item.ext.to_string(),
                self.rotation_steps,
                self.flip_h,
                self.flip_v,
                ctx,
            ) {
                Ok(pe) => {
                    self.photo_editor = Some(pe);
                    self.video_editor = None;
                    self.edit_mode = true;
                }
                Err(e) => actions.push(ViewerAction::Toast(format!("Could not open editor: {e}"))),
            }
        } else {
            let mut ve = VideoEditor::open(item, ctx);
            ve.params.flip_h = self.flip_h;
            ve.params.flip_v = self.flip_v;
            ve.params.rotation_steps = self.rotation_steps;
            self.video_editor = Some(ve);
            self.photo_editor = None;
            self.edit_mode = true;
        }
    }

    fn show_info_drawer(&mut self, ui: &mut egui::Ui, item: &MediaItem, actions: &mut Vec<ViewerAction>) {
        ui.horizontal(|ui| {
            ui.heading("Details");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.show_info = false;
                }
            });
        });
        ui.add_space(6.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            let row = |ui: &mut egui::Ui, label: &str, val: &str| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(label).size(12.0).color(theme::TEXT_MUTED));
                    ui.label(egui::RichText::new(val).size(12.5).color(theme::TEXT_PRIMARY));
                });
                ui.add_space(3.0);
            };

            egui::Frame::new()
                .fill(theme::BG_ELEVATED)
                .corner_radius(CornerRadius::same(16))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    row(ui, "File:", item.file_name.as_ref());
                    row(ui, "Type:", &item.ext.to_uppercase());
                    row(ui, "Size:", &format_bytes(item.size_bytes));
                    row(ui, "Drive:", item.drive.as_ref());
                    row(ui, "Folder:", item.folder.as_ref());
                    row(ui, "Modified:", &format_timestamp(item.mtime_secs));

                    let (w, h) = if let Some(ref m) = self.current_meta
                        && m.width > 0
                        && m.height > 0
                    {
                        (m.width, m.height)
                    } else {
                        (item.width, item.height)
                    };
                    if w > 0 && h > 0 {
                        let mp = (w as f64 * h as f64) / 1_000_000.0;
                        row(ui, "Dimensions:", &format!("{w} × {h} ({mp:.1} MP)"));
                    }
                    if let Some(ref m) = self.current_meta {
                        if m.duration_ms > 0 {
                            row(ui, "Duration:", &format_duration_ms(m.duration_ms));
                        }
                        if let Some(ref c) = m.codec_name {
                            row(ui, "Codec:", c);
                        }
                        if let Some(ref ac) = m.audio_codec {
                            row(ui, "Audio:", ac);
                        }
                        if let Some(fps) = m.fps {
                            row(ui, "Frame rate:", &format!("{fps:.2} fps"));
                        }
                        if let Some(br) = m.bitrate_bps {
                            row(ui, "Bitrate:", &format!("{:.1} Mbps", br as f64 / 1_000_000.0));
                        }
                    }
                });

            if let Some(ref m) = self.current_meta
                && (m.date_taken.is_some()
                    || m.camera_model.is_some()
                    || m.lens_model.is_some()
                    || m.exposure_time.is_some())
            {
                ui.add_space(10.0);
                egui::Frame::new()
                    .fill(theme::BG_ELEVATED)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new("Camera / EXIF").strong().color(theme::ACCENT));
                        ui.add_space(4.0);
                        if let Some(ref dt) = m.date_taken {
                            row(ui, "Taken:", dt);
                        }
                        if let Some(ref mk) = m.camera_make {
                            row(ui, "Make:", mk);
                        }
                        if let Some(ref md) = m.camera_model {
                            row(ui, "Model:", md);
                        }
                        if let Some(ref lens) = m.lens_model {
                            row(ui, "Lens:", lens);
                        }
                        if let Some(ref fnm) = m.f_number {
                            row(ui, "Aperture:", fnm);
                        }
                        if let Some(ref exp) = m.exposure_time {
                            row(ui, "Shutter:", exp);
                        }
                        if let Some(ref iso) = m.iso {
                            row(ui, "ISO:", iso);
                        }
                        if let Some(ref fl) = m.focal_length {
                            row(ui, "Focal:", fl);
                        }
                        if let Some(ref cs) = m.color_space {
                            row(ui, "Color:", cs);
                        }
                    });
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Copy Path").clicked() {
                    actions.push(ViewerAction::CopyPath {
                        path: item.path.clone(),
                    });
                }
                if ui.button("Show in Explorer").clicked() {
                    actions.push(ViewerAction::OpenInExplorer {
                        path: item.path.clone(),
                    });
                }
            });
            if item.media_type == MediaType::Image
                && ui.button("Copy Image to Clipboard").clicked()
            {
                actions.push(ViewerAction::CopyImage {
                    path: item.path.clone(),
                    ext: item.ext.to_string(),
                });
            }
            ui.add_space(10.0);
            ui.label(egui::RichText::new(&item.path).monospace().size(11.0).color(theme::TEXT_MUTED));
        });
    }
}

fn draw_fitted_rotated(
    painter: &egui::Painter,
    rect: Rect,
    tex: &egui::TextureHandle,
    zoom: f32,
    pan: Vec2,
    rotation_steps: i32,
    flip_h: bool,
    flip_v: bool,
) {
    let [tw, th] = tex.resolution();
    if tw == 0 || th == 0 {
        return;
    }
    let rot = rotation_steps.rem_euclid(4);
    let (eff_w, eff_h) = if rot % 2 == 1 {
        (th as f32, tw as f32)
    } else {
        (tw as f32, th as f32)
    };
    let scale = (rect.width() / eff_w).min(rect.height() / eff_h) * zoom;
    let draw_w = tw as f32 * scale;
    let draw_h = th as f32 * scale;
    let center = rect.center() + pan;

    let (u0, u1) = if flip_h { (1.0, 0.0) } else { (0.0, 1.0) };
    let (v0, v1) = if flip_v { (1.0, 0.0) } else { (0.0, 1.0) };

    if rot == 0 {
        let dst = Rect::from_center_size(center, Vec2::new(draw_w, draw_h));
        painter.image(
            tex.id(),
            dst,
            Rect::from_min_max(Pos2::new(u0, v0), Pos2::new(u1, v1)),
            Color32::WHITE,
        );
    } else {
        let angle = rot as f32 * std::f32::consts::FRAC_PI_2;
        let (sin_a, cos_a) = angle.sin_cos();
        let hw = draw_w * 0.5;
        let hh = draw_h * 0.5;
        let rot_pt = |x: f32, y: f32| -> Pos2 {
            Pos2::new(center.x + x * cos_a - y * sin_a, center.y + x * sin_a + y * cos_a)
        };
        let mut mesh = egui::Mesh::with_texture(tex.id());
        let p0 = rot_pt(-hw, -hh);
        let p1 = rot_pt(hw, -hh);
        let p2 = rot_pt(hw, hh);
        let p3 = rot_pt(-hw, hh);
        mesh.vertices.push(egui::epaint::Vertex { pos: p0, uv: Pos2::new(u0, v0), color: Color32::WHITE });
        mesh.vertices.push(egui::epaint::Vertex { pos: p1, uv: Pos2::new(u1, v0), color: Color32::WHITE });
        mesh.vertices.push(egui::epaint::Vertex { pos: p2, uv: Pos2::new(u1, v1), color: Color32::WHITE });
        mesh.vertices.push(egui::epaint::Vertex { pos: p3, uv: Pos2::new(u0, v1), color: Color32::WHITE });
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        painter.add(egui::Shape::mesh(mesh));
    }
}
