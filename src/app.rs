use crate::config;
use crate::db::GalleryDb;
use crate::decoder;
use crate::grid_view::{GridAction, GridState};
use crate::models::{
    extract_drive, extract_folder_info, format_bytes, format_timestamp, AppSettings, CodecStatus,
    DbStats, DriveInfo, FilterMode, GroupMode, MediaItem, ScanProgress, SortMode, ThumbState,
};
use crate::scanner::{ScanCommand, ScanEvent, ScannerHandle};
use crate::shell_ext::{self, ShellExtStatus};
use crate::theme::{self, Icon};
use crate::thumbs::ThumbService;
use crate::viewer::{FullscreenViewer, ViewerAction};
use egui::{CornerRadius, Key, Stroke, Vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Folders,
    Cache,
    Display,
    Codecs,
}

pub struct LipiGalleryApp {
    db: GalleryDb,
    settings: AppSettings,
    drives: Vec<DriveInfo>,
    items: Vec<MediaItem>,
    id_to_idx: HashMap<i64, usize>,
    drive_counts: HashMap<String, usize>,
    filtered_indices: Vec<usize>,
    filter_revision: u64,
    focus_search_next: bool,

    // Active filters & navigation
    filter_mode: FilterMode,
    search_query: String,
    active_drive_filter: Option<String>,
    active_folder_filter: Option<String>,

    // Selection
    selected_ids: HashSet<i64>,

    // Background services
    scanner: ScannerHandle,
    thumbs: ThumbService,
    scan_progress: ScanProgress,

    // UI Views
    grid: GridState,
    viewer: FullscreenViewer,
    viewer_open: bool,

    // Settings / "Add / Remove Folder" dialog
    show_settings: bool,
    settings_tab: SettingsTab,
    new_exclude_path_input: String,
    new_exclude_name_input: String,
    new_include_path_input: String,
    cached_db_stats: DbStats,
    last_stats_refresh: Instant,
    codec_status: CodecStatus,
    shell_ext_status: ShellExtStatus,
    logo_texture: Option<egui::TextureHandle>,

    // Delete confirmation
    pending_delete: Vec<(i64, String)>,

    // Toast notification
    toast: Option<(String, Instant)>,

    // Periodic save debounce for slider/prefs
    settings_dirty_at: Option<Instant>,

    // Re-apply native DWM dark titlebar on the first frames after eframe syncs winit theme.
    titlebar_reapply_frames: u8,
}

impl LipiGalleryApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cli_open_path: Option<PathBuf>) -> Self {
        theme::apply_theme(&cc.egui_ctx);
        theme::apply_native_dark_titlebar_from_handle(cc);

        let db_path = config::db_path();
        let db = GalleryDb::open(&db_path).expect("failed to initialize gallery index database");
        let codec_status = decoder::codecs().status.clone();

        // One-time self-heal if an earlier session marked HEIC/video files failed while FFmpeg was missing.
        if codec_status.ffmpeg_path.is_some() && db.get_meta_i64("heic_codec_heal_v1") == 0 {
            let _ = db.reset_failed_ffmpeg_thumbnails();
            let _ = db.set_meta_i64("heic_codec_heal_v1", 1);
        }

        let settings = db.load_settings();
        let items = db.load_all_items().unwrap_or_default();
        let mut id_to_idx = HashMap::with_capacity(items.len());
        for (i, it) in items.iter().enumerate() {
            id_to_idx.insert(it.id, i);
        }

        let drives = config::discover_drives();
        let last_scan_unix = db.get_meta_i64("last_scan_unix");
        let cached_db_stats = db.stats();
        let logo_texture = theme::load_logo_texture(&cc.egui_ctx);

        // Automatically install/refresh per-user Windows Explorer thumbnail provider if enabled.
        let shell_ext_status = if settings.explorer_thumbs_enabled {
            shell_ext::register_explorer_thumbnails()
        } else {
            shell_ext::status()
        };

        let scanner = ScannerHandle::start(db_path.clone(), settings.clone(), cc.egui_ctx.clone());
        let thumbs = ThumbService::start(db_path, settings.thumb_workers, cc.egui_ctx.clone());

        let mut app = Self {
            db,
            settings: settings.clone(),
            drives,
            items,
            id_to_idx,
            drive_counts: HashMap::new(),
            filtered_indices: Vec::new(),
            filter_revision: 1,
            focus_search_next: false,
            filter_mode: FilterMode::All,
            search_query: String::new(),
            active_drive_filter: None,
            active_folder_filter: None,
            selected_ids: HashSet::new(),
            scanner,
            thumbs,
            scan_progress: ScanProgress {
                last_completed_unix: last_scan_unix,
                status_text: "Starting background scan…".to_string(),
                ..Default::default()
            },
            grid: GridState::default(),
            viewer: FullscreenViewer::new(settings.show_filmstrip),
            viewer_open: false,
            show_settings: false,
            settings_tab: SettingsTab::Folders,
            new_exclude_path_input: String::new(),
            new_exclude_name_input: String::new(),
            new_include_path_input: String::new(),
            cached_db_stats,
            last_stats_refresh: Instant::now(),
            codec_status,
            shell_ext_status,
            logo_texture,
            pending_delete: Vec::new(),
            toast: None,
            settings_dirty_at: None,
            titlebar_reapply_frames: 4,
        };

        app.rebuild_filter();

        // If user opened a media file directly (CLI arg / Windows "Open With"), jump straight to full-screen viewer!
        if let Some(open_path) = cli_open_path {
            app.open_external_file(&open_path, &cc.egui_ctx);
        }

        app
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn mark_settings_dirty(&mut self) {
        self.settings_dirty_at = Some(Instant::now());
    }

    fn flush_settings_if_needed(&mut self) {
        if let Some(t) = self.settings_dirty_at
            && t.elapsed() >= Duration::from_millis(450)
        {
            let _ = self.db.save_settings(&self.settings);
            self.settings_dirty_at = None;
        }
    }

    fn apply_folder_rules_now(&mut self) {
        let _ = self.db.save_settings(&self.settings);
        self.settings_dirty_at = None;
        self.scanner
            .send(ScanCommand::UpdateSettings(self.settings.clone()));
        self.show_toast("Folder rules updated — syncing index in background");
    }

    fn rebuild_id_map(&mut self) {
        self.id_to_idx.clear();
        self.id_to_idx.reserve(self.items.len());
        for (i, it) in self.items.iter().enumerate() {
            self.id_to_idx.insert(it.id, i);
        }
    }

    fn rebuild_filter(&mut self) {
        let q = self.search_query.trim().to_ascii_lowercase();
        let drive_f = self.active_drive_filter.as_deref();
        let folder_f = self.active_folder_filter.as_deref();
        let mode = self.filter_mode;

        let mut list: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                if let Some(df) = drive_f
                    && !m.drive.eq_ignore_ascii_case(df)
                {
                    return false;
                }
                if let Some(ff) = folder_f
                    && !m.folder.eq_ignore_ascii_case(ff)
                {
                    return false;
                }
                match mode {
                    FilterMode::All => {}
                    FilterMode::Photos => {
                        if m.media_type != crate::models::MediaType::Image {
                            return false;
                        }
                    }
                    FilterMode::Videos => {
                        if m.media_type != crate::models::MediaType::Video {
                            return false;
                        }
                    }
                    FilterMode::Favorites => {
                        if !m.is_favorite {
                            return false;
                        }
                    }
                    FilterMode::Heic => {
                        if !m.is_heic() {
                            return false;
                        }
                    }
                }
                if !q.is_empty() {
                    let match_name = m.file_name.to_ascii_lowercase().contains(&q);
                    let match_folder = m.folder.to_ascii_lowercase().contains(&q);
                    let match_ext = m.ext.to_ascii_lowercase().contains(&q);
                    let match_cam = m
                        .camera_model
                        .as_deref()
                        .is_some_and(|c| c.to_ascii_lowercase().contains(&q));
                    if !(match_name || match_folder || match_ext || match_cam) {
                        return false;
                    }
                }
                true
            })
            .map(|(i, _)| i)
            .collect();

        match self.settings.sort_mode {
            SortMode::Newest => list.sort_by(|&a, &b| {
                self.items[b]
                    .effective_timestamp()
                    .cmp(&self.items[a].effective_timestamp())
                    .then_with(|| self.items[a].file_name.cmp(&self.items[b].file_name))
            }),
            SortMode::Oldest => list.sort_by(|&a, &b| {
                self.items[a]
                    .effective_timestamp()
                    .cmp(&self.items[b].effective_timestamp())
                    .then_with(|| self.items[a].file_name.cmp(&self.items[b].file_name))
            }),
            SortMode::NameAsc => list.sort_by(|&a, &b| {
                self.items[a]
                    .file_name
                    .to_ascii_lowercase()
                    .cmp(&self.items[b].file_name.to_ascii_lowercase())
            }),
            SortMode::NameDesc => list.sort_by(|&a, &b| {
                self.items[b]
                    .file_name
                    .to_ascii_lowercase()
                    .cmp(&self.items[a].file_name.to_ascii_lowercase())
            }),
            SortMode::SizeDesc => {
                list.sort_by(|&a, &b| self.items[b].size_bytes.cmp(&self.items[a].size_bytes))
            }
        }

        self.filtered_indices = list;
        self.drive_counts.clear();
        for it in &self.items {
            *self.drive_counts.entry(it.drive.to_string()).or_insert(0) += 1;
        }
        // Keep background thumbnail workers focused on the active folder (+ subfolders) or drive.
        let priority = self
            .active_folder_filter
            .clone()
            .or_else(|| self.active_drive_filter.clone());
        self.thumbs.set_priority_folder(priority);
        self.filter_revision = self.filter_revision.wrapping_add(1);
        self.grid.invalidate();
    }

    fn open_external_file(&mut self, path: &Path, ctx: &egui::Context) {
        if !path.is_file() {
            self.show_toast(format!("File not found: {}", path.display()));
            return;
        }
        let target_str = path.to_string_lossy().to_string();
        let target_key = target_str.to_ascii_lowercase();

        // Collect all sibling media files from the same folder so Left/Right arrows work naturally!
        let parent = path.parent();
        if let Some(dir) = parent {
            self.thumbs
                .set_priority_folder(Some(dir.to_string_lossy().to_string()));
        }
        let mut sibling_paths: Vec<PathBuf> = Vec::new();
        if let Some(dir) = parent
            && let Ok(entries) = std::fs::read_dir(dir)
        {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file() && config::classify_path(&p).is_some() {
                    sibling_paths.push(p);
                }
            }
        }
        sibling_paths.sort_by(|a, b| {
            a.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase()
                .cmp(
                    &b.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase(),
                )
        });
        if sibling_paths.is_empty() {
            sibling_paths.push(path.to_path_buf());
        }

        let mut playlist = Vec::with_capacity(sibling_paths.len());
        let mut start_cursor = 0usize;
        let mut next_temp_id = -10_000i64;

        for sp in sibling_paths {
            let sp_str = sp.to_string_lossy().to_string();
            let sp_key = sp_str.to_ascii_lowercase();
            let existing_idx = self
                .items
                .iter()
                .position(|m| m.path.to_ascii_lowercase() == sp_key);
            let idx = if let Some(i) = existing_idx {
                i
            } else {
                let (mtype, ext) = config::classify_path(&sp).unwrap_or((crate::models::MediaType::Image, "jpg".into()));
                let meta = std::fs::metadata(&sp).ok();
                let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let mtime_secs = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let drive = extract_drive(&sp_str);
                let (folder, folder_name) = extract_folder_info(&sp);
                let file_name = sp
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let id = next_temp_id;
                next_temp_id -= 1;
                let item = MediaItem {
                    id,
                    path: sp_str,
                    drive: Arc::from(drive.as_str()),
                    folder: Arc::from(folder.as_str()),
                    folder_name: Arc::from(folder_name.as_str()),
                    file_name: file_name.into_boxed_str(),
                    ext: ext.into_boxed_str(),
                    media_type: mtype,
                    size_bytes,
                    mtime_secs,
                    ctime_secs: mtime_secs,
                    date_taken_secs: 0,
                    width: 0,
                    height: 0,
                    duration_ms: 0,
                    orientation: 1,
                    camera_model: None,
                    is_favorite: false,
                    thumb_state: ThumbState::Pending,
                };
                let new_idx = self.items.len();
                self.id_to_idx.insert(id, new_idx);
                self.items.push(item);
                new_idx
            };

            if sp_key == target_key {
                start_cursor = playlist.len();
            }
            playlist.push(idx);
        }

        self.viewer
            .open(playlist, start_cursor, &self.items, &self.settings, true, ctx);
        self.viewer_open = true;
    }

    fn poll_background_events(&mut self, ctx: &egui::Context) {
        let mut needs_refilter = false;
        let mut drained = 0usize;

        while drained < 32 {
            let Ok(ev) = self.scanner.event_rx.try_recv() else {
                break;
            };
            drained += 1;
            match ev {
                ScanEvent::Progress(p) => {
                    self.scan_progress = p;
                }
                ScanEvent::ItemsAdded(added) => {
                    for it in added {
                        let key_exists = self.id_to_idx.contains_key(&it.id);
                        if !key_exists {
                            let idx = self.items.len();
                            self.id_to_idx.insert(it.id, idx);
                            self.items.push(it);
                        }
                    }
                    needs_refilter = true;
                }
                ScanEvent::ItemsUpdated(updated) => {
                    let mut inv_ids = Vec::with_capacity(updated.len());
                    for it in updated {
                        inv_ids.push(it.id);
                        if let Some(&idx) = self.id_to_idx.get(&it.id) {
                            self.items[idx] = it;
                        }
                    }
                    self.thumbs.invalidate_ids(&inv_ids);
                    needs_refilter = true;
                }
                ScanEvent::ItemsRemoved(removed_ids) => {
                    let rset: HashSet<i64> = removed_ids.iter().copied().collect();
                    self.items.retain(|it| !rset.contains(&it.id));
                    self.rebuild_id_map();
                    self.thumbs.invalidate_ids(&removed_ids);
                    for id in &removed_ids {
                        self.selected_ids.remove(id);
                    }
                    needs_refilter = true;
                }
                ScanEvent::ScanComplete {
                    added,
                    updated,
                    removed,
                    total_found,
                    completed_unix,
                } => {
                    self.scan_progress.active = false;
                    self.scan_progress.last_completed_unix = completed_unix;
                    self.scan_progress.status_text = format!("Up to date · {total_found} items");
                    if added + updated + removed > 0 {
                        self.cached_db_stats = self.db.stats();
                    }
                }
                ScanEvent::NotifyError(err) => {
                    self.show_toast(err);
                }
            }
        }

        // Poll ready thumbnails & metadata enrichments.
        let thumb_updates = self.thumbs.poll_results(ctx);
        for (id, state, ow, oh, dur, dt_taken, orient, cam) in thumb_updates {
            if let Some(&idx) = self.id_to_idx.get(&id) {
                let m = &mut self.items[idx];
                m.thumb_state = state;
                if ow > 0 {
                    m.width = ow;
                }
                if oh > 0 {
                    m.height = oh;
                }
                if dur > 0 {
                    m.duration_ms = dur;
                }
                if dt_taken > 0 {
                    m.date_taken_secs = dt_taken;
                }
                if orient > 0 {
                    m.orientation = orient;
                }
                if let Some(c) = cam {
                    m.camera_model = Some(c.into_boxed_str());
                }
            }
        }

        if needs_refilter {
            self.rebuild_filter();
        }
    }

    fn toggle_favorite(&mut self, id: i64) {
        if let Some(&idx) = self.id_to_idx.get(&id) {
            let new_val = !self.items[idx].is_favorite;
            self.items[idx].is_favorite = new_val;
            if id > 0 {
                let _ = self.db.set_favorite(id, new_val);
            }
            if self.filter_mode == FilterMode::Favorites {
                self.rebuild_filter();
            }
        }
    }

    fn open_in_explorer(&mut self, path: &str) {
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("explorer.exe")
                .args(["/select,", path])
                .spawn();
        }
        #[cfg(not(windows))]
        {
            if let Some(parent) = Path::new(path).parent() {
                let _ = open::that(parent);
            }
        }
    }

    fn copy_path(&mut self, path: &str) {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(path.to_string());
            self.show_toast("Copied path to clipboard");
        }
    }

    fn copy_image(&mut self, path: &str, ext: &str) {
        match decoder::decode_full_image(Path::new(path), ext, 2560) {
            Ok(decoder::DecodedFullMedia::Static(img)) => {
                let bytes: Vec<u8> = img
                    .pixels()
                    .iter()
                    .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
                    .collect();
                let data = arboard::ImageData {
                    width: img.resolution()[0],
                    height: img.resolution()[1],
                    bytes: std::borrow::Cow::Owned(bytes),
                };
                if let Ok(mut cb) = arboard::Clipboard::new()
                    && cb.set_image(data).is_ok()
                {
                    self.show_toast("Copied image to clipboard");
                    return;
                }
                self.show_toast("Clipboard copy failed");
            }
            _ => self.show_toast("Could not decode image for clipboard"),
        }
    }

    fn confirm_delete_items(&mut self, ctx: &egui::Context) {
        let targets = std::mem::take(&mut self.pending_delete);
        if targets.is_empty() {
            return;
        }
        let mut deleted_ids = Vec::new();
        let mut fail_count = 0usize;

        for (id, path) in targets {
            match trash::delete(&path) {
                Ok(_) => {
                    deleted_ids.push(id);
                }
                Err(_) => {
                    fail_count += 1;
                }
            }
        }

        if !deleted_ids.is_empty() {
            let real_ids: Vec<i64> = deleted_ids.iter().copied().filter(|&id| id > 0).collect();
            let _ = self.db.delete_by_ids(&real_ids);
            let del_set: HashSet<i64> = deleted_ids.iter().copied().collect();
            self.items.retain(|it| !del_set.contains(&it.id));
            self.rebuild_id_map();
            self.thumbs.invalidate_ids(&deleted_ids);
            for id in &deleted_ids {
                self.selected_ids.remove(id);
                if self.viewer_open {
                    let still_open = self.viewer.on_item_removed(*id, &self.items, &self.settings, ctx);
                    if !still_open {
                        self.viewer_open = false;
                    }
                }
            }
            self.rebuild_filter();
            self.show_toast(format!(
                "Moved {} item{} to Recycle Bin",
                deleted_ids.len(),
                if deleted_ids.len() == 1 { "" } else { "s" }
            ));
        }
        if fail_count > 0 {
            self.show_toast(format!("Failed to delete {fail_count} file(s)"));
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if let Some(first) = dropped.first()
            && first.is_file()
            && config::classify_path(first).is_some()
        {
            self.open_external_file(first, ctx);
        }
    }
}

impl eframe::App for LipiGalleryApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.titlebar_reapply_frames > 0 {
            theme::apply_native_dark_titlebar_from_handle(frame);
            self.titlebar_reapply_frames -= 1;
        }
        let ctx = ui.ctx().clone();
        self.poll_background_events(&ctx);
        self.flush_settings_if_needed();
        self.handle_dropped_files(&ctx);

        // If full-screen viewer is active, render it exclusively over the whole window!
        if self.viewer_open {
            let vactions = self
                .viewer
                .show(ui, &self.items, &self.settings, &mut self.thumbs);
            for act in vactions {
                match act {
                    ViewerAction::Close => {
                        self.viewer.close();
                        self.viewer_open = false;
                    }
                    ViewerAction::ToggleFavorite { id } => self.toggle_favorite(id),
                    ViewerAction::OpenInExplorer { path } => self.open_in_explorer(&path),
                    ViewerAction::OpenExternal { path } => {
                        let _ = open::that(path);
                    }
                    ViewerAction::CopyPath { path } => self.copy_path(&path),
                    ViewerAction::CopyImage { path, ext } => self.copy_image(&path, &ext),
                    ViewerAction::DeleteItem { id, path } => {
                        self.pending_delete = vec![(id, path)];
                    }
                    ViewerAction::ToggleFullscreen => {
                        let cur = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!cur));
                        self.titlebar_reapply_frames = 4;
                    }
                    ViewerAction::VolumeChanged(v) => {
                        self.settings.video_volume = v;
                        self.mark_settings_dirty();
                    }
                    ViewerAction::LoopChanged(l) => {
                        self.settings.video_loop = l;
                        self.mark_settings_dirty();
                    }
                    ViewerAction::MediaSaved(saved_path) => {
                        self.show_toast(format!(
                            "Saved {}",
                            saved_path.file_name().unwrap_or_default().to_string_lossy()
                        ));
                        self.scanner.send(ScanCommand::ForceRescan);
                    }
                    ViewerAction::MediaOverwritten(p) => {
                        let pk = p.to_string_lossy().to_ascii_lowercase();
                        if let Some(it) = self.items.iter().find(|m| m.path.to_ascii_lowercase() == pk) {
                            let id = it.id;
                            self.thumbs.invalidate_ids(&[id]);
                        }
                        self.show_toast(format!(
                            "Overwrote {}",
                            p.file_name().unwrap_or_default().to_string_lossy()
                        ));
                        self.scanner.send(ScanCommand::ForceRescan);
                    }
                    ViewerAction::Toast(msg) => {
                        self.show_toast(msg);
                    }
                }
            }
            self.draw_delete_modal(&ctx);
            self.draw_toast(&ctx);
            return;
        }

        // Global shortcuts when in gallery grid.
        if ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command) && i.key_pressed(Key::A)) {
            for &idx in &self.filtered_indices {
                self.selected_ids.insert(self.items[idx].id);
            }
        }
        if ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command) && i.key_pressed(Key::F)) {
            self.focus_search_next = true;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.show_settings {
                self.show_settings = false;
            } else if !self.selected_ids.is_empty() {
                self.selected_ids.clear();
            }
        }
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.drives = config::discover_drives();
            self.scanner.send(ScanCommand::ForceRescan);
            self.show_toast("Refreshing library in background…");
        }

        // Top Material You App Bar (seamless against #131314 canvas, floating pill controls!).
        egui::Panel::top("top_app_bar")
            .exact_size(64.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_BASE)
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ui, |ui| {
                self.draw_top_bar(ui);
            });

        // Soft tonal Left Navigation Sidebar with Material 3 capsule pills.
        let rail_w = if self.settings.sidebar_expanded { 228.0 } else { 64.0 };
        egui::Panel::left("nav_rail")
            .exact_size(rail_w)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_SURFACE)
                    .inner_margin(egui::Margin::symmetric(10, 12))
                    .corner_radius(CornerRadius {
                        nw: 0,
                        ne: 20,
                        sw: 0,
                        se: 20,
                    }),
            )
            .show(ui, |ui| {
                self.draw_sidebar(ui);
            });

        // Central Dark Virtualized Grid!
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_BASE)
                    .inner_margin(egui::Margin::symmetric(14, 6)),
            )
            .show(ui, |ui| {
                // Active filter breadcrumb if zoomed into a single drive/folder.
                if self.active_drive_filter.is_some() || self.active_folder_filter.is_some() {
                    ui.horizontal(|ui| {
                        if ui.button("← All Drives").clicked() {
                            self.active_drive_filter = None;
                            self.active_folder_filter = None;
                            self.rebuild_filter();
                        }
                        if let Some(ref df) = self.active_drive_filter {
                            ui.label(egui::RichText::new(format!("Drive: {df}")).color(theme::ACCENT));
                        }
                        if let Some(ref ff) = self.active_folder_filter {
                            ui.label(egui::RichText::new(format!("Folder: {ff}")).color(theme::ACCENT));
                        }
                    });
                    ui.add_space(4.0);
                }

                // Warn unobtrusively if FFmpeg wasn't found.
                if self.codec_status.ffmpeg_path.is_none() {
                    egui::Frame::new()
                        .fill(egui::Color32::from_rgb(50, 38, 18))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("⚠ FFmpeg codec not found — HEIC/HEIF and video playback need codecs/ffmpeg.exe.")
                                        .color(theme::WARNING_AMBER)
                                        .size(12.5),
                                );
                                if ui.button("Codec Info").clicked() {
                                    self.settings_tab = SettingsTab::Codecs;
                                    self.show_settings = true;
                                }
                            });
                        });
                    ui.add_space(6.0);
                }

                let actions = self.grid.show(
                    ui,
                    &self.items,
                    &self.filtered_indices,
                    &self.drives,
                    &self.settings,
                    &mut self.thumbs,
                    &self.selected_ids,
                    self.filter_revision,
                );

                for act in actions {
                    match act {
                        GridAction::OpenViewer { item_idx } => {
                            let order = self.grid.visible_order().to_vec();
                            let playlist = if order.is_empty() {
                                self.filtered_indices.clone()
                            } else {
                                order
                            };
                            let start_cursor = playlist
                                .iter()
                                .position(|&idx| idx == item_idx)
                                .unwrap_or(0);
                            self.viewer.open(
                                playlist,
                                start_cursor,
                                &self.items,
                                &self.settings,
                                false,
                                &ctx,
                            );
                            self.viewer_open = true;
                        }
                        GridAction::ToggleFavorite { id } => self.toggle_favorite(id),
                        GridAction::SelectItem { id, toggle, range } => {
                            if range
                                && let Some(anchor_id) = self.grid.last_selected_id()
                            {
                                let order = self.grid.visible_order();
                                let a = order.iter().position(|&idx| self.items[idx].id == anchor_id);
                                let b = order.iter().position(|&idx| self.items[idx].id == id);
                                if let (Some(ia), Some(ib)) = (a, b) {
                                    let (lo, hi) = if ia <= ib { (ia, ib) } else { (ib, ia) };
                                    for &idx in &order[lo..=hi] {
                                        self.selected_ids.insert(self.items[idx].id);
                                    }
                                }
                            } else if toggle {
                                if !self.selected_ids.remove(&id) {
                                    self.selected_ids.insert(id);
                                }
                                self.grid.set_last_selected_id(Some(id));
                            } else {
                                self.selected_ids.clear();
                                self.selected_ids.insert(id);
                                self.grid.set_last_selected_id(Some(id));
                            }
                        }
                        GridAction::EnterFolder { folder } => {
                            self.active_folder_filter = Some(folder);
                            self.settings.group_mode = GroupMode::AllMedia;
                            self.rebuild_filter();
                        }
                        GridAction::OpenInExplorer { path } => self.open_in_explorer(&path),
                        GridAction::CopyPath { path } => self.copy_path(&path),
                        GridAction::CopyImage { path, ext } => self.copy_image(&path, &ext),
                        GridAction::DeleteItem { id, path } => {
                            self.pending_delete = vec![(id, path)];
                        }
                        GridAction::ZoomDelta { delta_px } => {
                            self.settings.tile_size =
                                (self.settings.tile_size + delta_px).clamp(92.0, 360.0);
                            self.grid.invalidate();
                            self.mark_settings_dirty();
                        }
                    }
                }
            });

        self.draw_selection_pill(&ctx);
        self.draw_settings_modal(&ctx);
        self.draw_delete_modal(&ctx);
        self.draw_toast(&ctx);
    }

    fn on_exit(&mut self) {
        let _ = self.db.save_settings(&self.settings);
        self.scanner.send(ScanCommand::Shutdown);
    }
}

impl LipiGalleryApp {
    fn draw_top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            // Circular menu button
            if theme::icon_circle_button(
                ui,
                Icon::Menu,
                "Toggle navigation sidebar",
                36.0,
                theme::TEXT_SECONDARY,
            )
            .clicked()
            {
                self.settings.sidebar_expanded = !self.settings.sidebar_expanded;
                self.mark_settings_dirty();
            }

            // Optimized Lipi Gallery logo image + wordmark
            if let Some(ref logo) = self.logo_texture {
                let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), egui::Sense::hover());
                egui::Image::from_texture((logo.id(), logo_rect.size()))
                    .corner_radius(CornerRadius::same(7))
                    .paint_at(ui, logo_rect);
            } else {
                let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
                theme::draw_logo_mark(ui.painter(), logo_rect.center(), 12.5);
            }
            ui.label(
                egui::RichText::new("Lipi Gallery")
                    .size(18.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );

            ui.add_space(6.0);

            // Floating Material 3 pill search bar
            let search_w = (ui.available_width() - 620.0).clamp(160.0, 380.0);
            egui::Frame::new()
                .fill(theme::BG_CHIP)
                .corner_radius(CornerRadius::same(22))
                .inner_margin(egui::Margin::symmetric(14, 5))
                .show(ui, |ui| {
                    ui.set_width(search_w);
                    ui.horizontal(|ui| {
                        let (icon_r, _) =
                            ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                        theme::draw_icon(
                            ui.painter(),
                            Icon::Search,
                            icon_r.center(),
                            15.0,
                            theme::TEXT_MUTED,
                        );
                        let inner_w = (search_w - if self.search_query.is_empty() { 26.0 } else { 52.0 }).max(80.0);
                        let sresp = ui.add_sized(
                            [inner_w, 22.0],
                            egui::TextEdit::singleline(&mut self.search_query)
                                .frame(egui::Frame::NONE)
                                .hint_text("Search photos, folders, HEIC… (Ctrl+F)"),
                        );
                        if self.focus_search_next {
                            sresp.request_focus();
                            self.focus_search_next = false;
                        }
                        if sresp.changed() {
                            self.rebuild_filter();
                        }
                        if !self.search_query.is_empty()
                            && ui
                                .add(egui::Button::new("✕").frame(false))
                                .on_hover_text("Clear search")
                                .clicked()
                        {
                            self.search_query.clear();
                            self.rebuild_filter();
                        }
                    });
                });

            // Subtle live scanning pill
            if self.scan_progress.active {
                egui::Frame::new()
                    .fill(theme::ACCENT_CONTAINER)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                egui::RichText::new(&self.scan_progress.status_text)
                                    .size(11.5)
                                    .color(theme::ACCENT_ON_CONTAINER),
                            )
                            .on_hover_text(&self.scan_progress.current_folder);
                        });
                    });
            }

            // Right side: Settings gear, M3 primary-tonal Add/Remove Folder pill, tile slider pill, Group & Sort
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon_circle_button(
                    ui,
                    Icon::Settings,
                    "Settings, cache & codecs",
                    36.0,
                    theme::TEXT_SECONDARY,
                )
                .clicked()
                {
                    self.cached_db_stats = self.db.stats();
                    self.last_stats_refresh = Instant::now();
                    self.show_settings = true;
                }

                // Iconic M3 primary-container pill for Add / Remove Folder
                let folder_btn = egui::Button::new(
                    egui::RichText::new("+  Add / Remove Folder")
                        .color(theme::ACCENT_ON_CONTAINER)
                        .size(12.5),
                )
                .fill(theme::ACCENT_CONTAINER)
                .corner_radius(CornerRadius::same(20))
                .min_size(Vec2::new(0.0, 34.0));
                if ui
                    .add(folder_btn)
                    .on_hover_text("Manage excluded system folders, custom exclusions & extra folders")
                    .clicked()
                {
                    self.settings_tab = SettingsTab::Folders;
                    self.show_settings = true;
                }

                // Compact tonal pill wrapping the tile-size slider (synced with Ctrl+Wheel)
                egui::Frame::new()
                    .fill(theme::BG_SURFACE)
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (sr, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                            theme::draw_icon(ui.painter(), Icon::Sliders, sr.center(), 13.5, theme::TEXT_MUTED);
                            let mut tsize = self.settings.tile_size;
                            let resp = ui
                                .add_sized(
                                    [86.0, 18.0],
                                    egui::Slider::new(&mut tsize, 92.0..=360.0).show_value(false),
                                )
                                .on_hover_text(format!("Tile size: {}px (or Ctrl + Mouse Wheel)", tsize.round()));
                            if resp.changed() {
                                self.settings.tile_size = tsize;
                                self.grid.invalidate();
                                self.mark_settings_dirty();
                            }
                            ui.label(
                                egui::RichText::new(format!("{}", self.settings.tile_size.round()))
                                    .size(11.0)
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                    });

                egui::ComboBox::from_id_salt("sort_combo")
                    .selected_text(self.settings.sort_mode.label())
                    .width(86.0)
                    .show_ui(ui, |ui| {
                        for sm in [
                            SortMode::Newest,
                            SortMode::Oldest,
                            SortMode::NameAsc,
                            SortMode::NameDesc,
                            SortMode::SizeDesc,
                        ] {
                            if ui
                                .selectable_label(self.settings.sort_mode == sm, sm.label())
                                .clicked()
                            {
                                self.settings.sort_mode = sm;
                                self.rebuild_filter();
                                self.mark_settings_dirty();
                            }
                        }
                    });

                egui::ComboBox::from_id_salt("group_combo")
                    .selected_text(self.settings.group_mode.label())
                    .width(114.0)
                    .show_ui(ui, |ui| {
                        for gm in [
                            GroupMode::DriveFolder,
                            GroupMode::Timeline,
                            GroupMode::Folders,
                            GroupMode::AllMedia,
                        ] {
                            if ui
                                .selectable_label(self.settings.group_mode == gm, gm.label())
                                .clicked()
                            {
                                self.settings.group_mode = gm;
                                self.grid.invalidate();
                                self.mark_settings_dirty();
                            }
                        }
                    });
            });
        });
    }

    fn draw_sidebar(&mut self, ui: &mut egui::Ui) {
        let expanded = self.settings.sidebar_expanded;

        if theme::nav_pill(
            ui,
            expanded,
            self.filter_mode == FilterMode::All
                && self.active_drive_filter.is_none()
                && self.active_folder_filter.is_none(),
            Icon::AllMedia,
            "All Media",
            Some(self.items.len().to_string()),
        )
        .clicked()
        {
            self.filter_mode = FilterMode::All;
            self.active_drive_filter = None;
            self.active_folder_filter = None;
            self.rebuild_filter();
        }
        if theme::nav_pill(ui, expanded, self.filter_mode == FilterMode::Photos, Icon::Photos, "Photos", None).clicked() {
            self.filter_mode = FilterMode::Photos;
            self.rebuild_filter();
        }
        if theme::nav_pill(ui, expanded, self.filter_mode == FilterMode::Videos, Icon::Videos, "Videos", None).clicked() {
            self.filter_mode = FilterMode::Videos;
            self.rebuild_filter();
        }
        if theme::nav_pill(ui, expanded, self.filter_mode == FilterMode::Favorites, Icon::HeartFilled, "Favorites", None).clicked() {
            self.filter_mode = FilterMode::Favorites;
            self.rebuild_filter();
        }
        if theme::nav_pill(ui, expanded, self.filter_mode == FilterMode::Heic, Icon::Heic, "HEIC / HEIF", None).clicked() {
            self.filter_mode = FilterMode::Heic;
            self.rebuild_filter();
        }

        ui.add_space(12.0);

        if expanded {
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("DRIVES")
                        .size(11.0)
                        .strong()
                        .color(theme::TEXT_MUTED),
                );
            });
            ui.add_space(4.0);

            let drives_clone = self.drives.clone();
            for d in drives_clone {
                let count = self.drive_counts.get(&d.root).copied().unwrap_or(0);
                let active = self
                    .active_drive_filter
                    .as_deref()
                    .is_some_and(|df| df.eq_ignore_ascii_case(&d.root));
                if theme::nav_pill(
                    ui,
                    true,
                    active,
                    Icon::Drive,
                    &d.display_name,
                    Some(count.to_string()),
                )
                .on_hover_text(format!(
                    "{} free of {}",
                    format_bytes(d.free_bytes),
                    format_bytes(d.total_bytes)
                ))
                .clicked()
                {
                    if active {
                        self.active_drive_filter = None;
                    } else {
                        self.active_drive_filter = Some(d.root);
                        self.active_folder_filter = None;
                    }
                    self.rebuild_filter();
                }
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("LIBRARY")
                        .size(11.0)
                        .strong()
                        .color(theme::TEXT_MUTED),
                );
            });
            ui.add_space(4.0);

            if theme::nav_pill(ui, true, false, Icon::Refresh, "Rescan Drives", None).clicked() {
                self.drives = config::discover_drives();
                self.scanner.send(ScanCommand::ForceRescan);
                self.show_toast("Background scan started");
            }
            if theme::nav_pill(ui, true, false, Icon::FolderPlus, "Add / Remove Folder", None).clicked() {
                self.settings_tab = SettingsTab::Folders;
                self.show_settings = true;
            }

            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                egui::Frame::new()
                    .fill(theme::BG_ELEVATED)
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                                ui.painter().circle_filled(
                                    dot_r.center(),
                                    3.8,
                                    if self.scan_progress.active {
                                        theme::ACCENT
                                    } else {
                                        theme::SUCCESS_GREEN
                                    },
                                );
                                ui.label(
                                    egui::RichText::new(if self.scan_progress.active {
                                        "Scanning…"
                                    } else {
                                        "Index live"
                                    })
                                    .size(11.5)
                                    .color(theme::TEXT_SECONDARY),
                                );
                            });
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} items · {} GPU thumbs",
                                    self.filtered_indices.len(),
                                    self.thumbs.gpu_cached_count()
                                ))
                                .size(10.5)
                                .color(theme::TEXT_MUTED),
                            );
                        });
                    });
            });
        } else {
            ui.add_space(4.0);
            if theme::nav_pill(ui, false, false, Icon::Refresh, "Rescan drives (F5)", None).clicked() {
                self.drives = config::discover_drives();
                self.scanner.send(ScanCommand::ForceRescan);
            }
            if theme::nav_pill(ui, false, false, Icon::FolderPlus, "Add / Remove Folder", None).clicked() {
                self.settings_tab = SettingsTab::Folders;
                self.show_settings = true;
            }
        }
    }

    fn draw_selection_pill(&mut self, ctx: &egui::Context) {
        if self.selected_ids.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("selection_floating_pill"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -22.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::BG_ELEVATED)
                    .stroke(Stroke::new(1.0, theme::BORDER_STRONG))
                    .corner_radius(CornerRadius::same(28))
                    .shadow(theme::floating_shadow())
                    .inner_margin(egui::Margin::symmetric(18, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{} selected", self.selected_ids.len()))
                                    .strong()
                                    .color(theme::ACCENT),
                            );
                            ui.add_space(6.0);
                            if ui.button("Favorite").clicked() {
                                let ids: Vec<i64> = self.selected_ids.iter().copied().collect();
                                for id in ids {
                                    if let Some(&idx) = self.id_to_idx.get(&id) {
                                        self.items[idx].is_favorite = true;
                                        if id > 0 {
                                            let _ = self.db.set_favorite(id, true);
                                        }
                                    }
                                }
                                self.show_toast("Added selected items to Favorites");
                            }
                            if ui.button("Copy Paths").clicked() {
                                let paths: Vec<String> = self
                                    .selected_ids
                                    .iter()
                                    .filter_map(|id| self.id_to_idx.get(id).map(|&i| self.items[i].path.clone()))
                                    .collect();
                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                    let _ = cb.set_text(paths.join("\r\n"));
                                    self.show_toast(format!("Copied {} path(s)", paths.len()));
                                }
                            }
                            if ui
                                .button(egui::RichText::new("Recycle Bin").color(theme::DANGER_RED))
                                .clicked()
                            {
                                self.pending_delete = self
                                    .selected_ids
                                    .iter()
                                    .filter_map(|id| {
                                        self.id_to_idx
                                            .get(id)
                                            .map(|&i| (*id, self.items[i].path.clone()))
                                    })
                                    .collect();
                            }
                            if ui.button("Clear").clicked() {
                                self.selected_ids.clear();
                            }
                        });
                    });
            });
    }

    fn draw_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        if self.settings_tab == SettingsTab::Cache
            && self.last_stats_refresh.elapsed() >= Duration::from_secs(2)
        {
            self.cached_db_stats = self.db.stats();
            self.last_stats_refresh = Instant::now();
        }

        let mut open = self.show_settings;
        egui::Window::new("Settings & Add / Remove Folder")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([760.0, 560.0])
            .min_size([560.0, 420.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                // Tab bar
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(self.settings_tab == SettingsTab::Folders, "Add / Remove Folder")
                        .clicked()
                    {
                        self.settings_tab = SettingsTab::Folders;
                    }
                    if ui
                        .selectable_label(self.settings_tab == SettingsTab::Cache, "Index & Cache")
                        .clicked()
                    {
                        self.settings_tab = SettingsTab::Cache;
                        self.cached_db_stats = self.db.stats();
                        self.last_stats_refresh = Instant::now();
                    }
                    if ui
                        .selectable_label(self.settings_tab == SettingsTab::Display, "Display & Playback")
                        .clicked()
                    {
                        self.settings_tab = SettingsTab::Display;
                    }
                    if ui
                        .selectable_label(self.settings_tab == SettingsTab::Codecs, "Codecs & Shortcuts")
                        .clicked()
                    {
                        self.settings_tab = SettingsTab::Codecs;
                    }
                });
                ui.separator();

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.settings_tab {
                        SettingsTab::Folders => self.draw_folders_tab(ui),
                        SettingsTab::Cache => self.draw_cache_tab(ui),
                        SettingsTab::Display => self.draw_display_tab(ui),
                        SettingsTab::Codecs => self.draw_codecs_tab(ui),
                    });
            });
        self.show_settings = open;
    }

    fn draw_folders_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        // 1. Drives toggle
        ui.label(egui::RichText::new("Scanned Drives").size(15.0).strong().color(theme::ACCENT));
        ui.label(
            egui::RichText::new("Uncheck a drive to stop scanning it (unless an Extra Included Folder inside it is added below).")
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let drives_snapshot = self.drives.clone();
            for d in drives_snapshot {
                let key = crate::models::normalize_path_key(&d.root);
                let mut enabled = !self
                    .settings
                    .disabled_drives
                    .iter()
                    .any(|x| crate::models::normalize_path_key(x) == key);
                if ui
                    .checkbox(
                        &mut enabled,
                        format!("{} ({} free)", d.display_name, format_bytes(d.free_bytes)),
                    )
                    .changed()
                {
                    if enabled {
                        self.settings
                            .disabled_drives
                            .retain(|x| crate::models::normalize_path_key(x) != key);
                    } else {
                        self.settings.disabled_drives.push(d.root.clone());
                    }
                    changed = true;
                }
            }
        });

        ui.add_space(14.0);
        ui.separator();

        // 2. Excluded full folder paths (Windows, Program Files, Program Files (x86), etc.)
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Excluded Folder Paths")
                    .size(15.0)
                    .strong()
                    .color(theme::ACCENT),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Restore Defaults").clicked() {
                    self.settings.excluded_paths = config::default_excluded_paths();
                    changed = true;
                }
            });
        });
        ui.label(
            egui::RichText::new("System folders (Windows, Program Files, Program Files (x86), etc.) are excluded by default. Add or remove any path below.")
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [380.0, 26.0],
                egui::TextEdit::singleline(&mut self.new_exclude_path_input)
                    .hint_text(r"e.g. D:\Backups\Temp"),
            );
            if ui.button("Add").clicked() {
                let p = self.new_exclude_path_input.trim().to_string();
                if !p.is_empty()
                    && !self
                        .settings
                        .excluded_paths
                        .iter()
                        .any(|x| x.eq_ignore_ascii_case(&p))
                {
                    self.settings.excluded_paths.push(p);
                    self.new_exclude_path_input.clear();
                    changed = true;
                }
            }
            if ui.button("Browse Folder…").clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                let p = folder.to_string_lossy().to_string();
                if !self
                    .settings
                    .excluded_paths
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(&p))
                {
                    self.settings.excluded_paths.push(p);
                    changed = true;
                }
            }
        });
        ui.add_space(6.0);

        let mut remove_path_idx: Option<usize> = None;
        egui::Frame::new()
            .fill(theme::BG_SURFACE)
            .corner_radius(CornerRadius::same(16))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                for (i, p) in self.settings.excluded_paths.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(p).monospace().size(12.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Remove").clicked() {
                                remove_path_idx = Some(i);
                            }
                        });
                    });
                }
            });
        if let Some(i) = remove_path_idx {
            self.settings.excluded_paths.remove(i);
            changed = true;
        }

        ui.add_space(14.0);
        ui.separator();

        // 3. Excluded folder names across ALL drives
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Excluded Folder Names (All Drives)")
                    .size(15.0)
                    .strong()
                    .color(theme::ACCENT),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Restore Defaults").clicked() {
                    self.settings.excluded_folder_names = config::default_excluded_folder_names();
                    changed = true;
                }
            });
        });
        ui.label(
            egui::RichText::new("Any folder with one of these names is skipped on every drive (system caches, recycle bins, dev folders).")
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [300.0, 26.0],
                egui::TextEdit::singleline(&mut self.new_exclude_name_input)
                    .hint_text("e.g. Cache or node_modules"),
            );
            if ui.button("Add Name").clicked() {
                let n = self.new_exclude_name_input.trim().to_string();
                if !n.is_empty()
                    && !self
                        .settings
                        .excluded_folder_names
                        .iter()
                        .any(|x| x.eq_ignore_ascii_case(&n))
                {
                    self.settings.excluded_folder_names.push(n);
                    self.new_exclude_name_input.clear();
                    changed = true;
                }
            }
        });
        ui.add_space(6.0);

        let mut remove_name_idx: Option<usize> = None;
        ui.horizontal_wrapped(|ui| {
            for (i, n) in self.settings.excluded_folder_names.iter().enumerate() {
                egui::Frame::new()
                    .fill(theme::BG_CHIP)
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(n).size(12.0));
                            if ui.small_button("✕").clicked() {
                                remove_name_idx = Some(i);
                            }
                        });
                    });
            }
        });
        if let Some(i) = remove_name_idx {
            self.settings.excluded_folder_names.remove(i);
            changed = true;
        }

        ui.add_space(14.0);
        ui.separator();

        // 4. Extra Included Folders
        ui.label(
            egui::RichText::new("Extra Included Folders (Always Scan)")
                .size(15.0)
                .strong()
                .color(theme::SUCCESS_GREEN),
        );
        ui.label(
            egui::RichText::new("Force-include a specific folder even if it is inside an excluded path, disabled drive, or network share.")
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_sized(
                [380.0, 26.0],
                egui::TextEdit::singleline(&mut self.new_include_path_input)
                    .hint_text(r"e.g. C:\Windows\Web\Wallpaper"),
            );
            if ui.button("Add").clicked() {
                let p = self.new_include_path_input.trim().to_string();
                if !p.is_empty()
                    && !self
                        .settings
                        .extra_include_folders
                        .iter()
                        .any(|x| x.eq_ignore_ascii_case(&p))
                {
                    self.settings.extra_include_folders.push(p);
                    self.new_include_path_input.clear();
                    changed = true;
                }
            }
            if ui.button("Browse Folder…").clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                let p = folder.to_string_lossy().to_string();
                if !self
                    .settings
                    .extra_include_folders
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(&p))
                {
                    self.settings.extra_include_folders.push(p);
                    changed = true;
                }
            }
        });
        let mut remove_inc_idx: Option<usize> = None;
        for (i, p) in self.settings.extra_include_folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(p).monospace().size(12.0));
                if ui.small_button("Remove").clicked() {
                    remove_inc_idx = Some(i);
                }
            });
        }
        if let Some(i) = remove_inc_idx {
            self.settings.extra_include_folders.remove(i);
            changed = true;
        }

        if changed {
            self.apply_folder_rules_now();
        }
    }

    fn draw_cache_tab(&mut self, ui: &mut egui::Ui) {
        let s = &self.cached_db_stats;
        ui.label(
            egui::RichText::new("Single Persistent Index & Thumbnail Cache")
                .size(15.0)
                .strong()
                .color(theme::ACCENT),
        );
        ui.label(
            egui::RichText::new("Instead of relying on Windows system thumbnail cache, Lipi Gallery stores compact JPEG thumbnails and metadata in one low-RAM SQLite WAL database that updates automatically in the background.")
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(10.0);

        egui::Grid::new("db_stats_grid")
            .num_columns(2)
            .spacing([24.0, 6.0])
            .show(ui, |ui| {
                ui.label("Index file:");
                ui.label(egui::RichText::new(&s.db_path).monospace().size(11.5));
                ui.end_row();
                ui.label("Index file size:");
                ui.label(format!(
                    "{} (+ {} WAL)",
                    format_bytes(s.db_size_bytes),
                    format_bytes(s.wal_size_bytes)
                ));
                ui.end_row();
                ui.label("Thumbnail blob data:");
                ui.label(format_bytes(s.thumb_blob_bytes));
                ui.end_row();
                ui.label("GPU texture cache:");
                ui.label(format!("{} / 360 textures (bounded LRU)", self.thumbs.gpu_cached_count()));
                ui.end_row();
                ui.label("Total indexed files:");
                ui.label(format!("{} ({} photos, {} videos, {} HEIC/HEIF)", s.total_files, s.photo_count, s.video_count, s.heic_count));
                ui.end_row();
                ui.label("Favorites:");
                ui.label(format!("{}", s.favorite_count));
                ui.end_row();
                ui.label("Thumbnail status:");
                ui.label(format!("{} cached · {} pending · {} failed", s.thumb_ready_count, s.thumb_pending_count, s.thumb_failed_count));
                ui.end_row();
                ui.label("Last full scan:");
                ui.label(format_timestamp(self.scan_progress.last_completed_unix));
                ui.end_row();
            });

        ui.add_space(14.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("↻ Rescan Drives Now").clicked() {
                self.scanner.send(ScanCommand::ForceRescan);
                self.show_toast("Started full incremental rescan");
            }
            if ui.button("Retry Failed Thumbnails").clicked() {
                let count = self.db.reset_failed_thumbnails().unwrap_or(0);
                for it in &mut self.items {
                    if it.thumb_state == ThumbState::Failed {
                        it.thumb_state = ThumbState::Pending;
                    }
                }
                self.thumbs.clear_cache();
                self.cached_db_stats = self.db.stats();
                self.show_toast(format!("Queued {count} failed thumbnail(s) to retry"));
            }
            if ui.button("Compact / Vacuum DB").clicked() {
                match self.db.vacuum() {
                    Ok(_) => {
                        self.cached_db_stats = self.db.stats();
                        self.show_toast("Index database compacted");
                    }
                    Err(e) => self.show_toast(format!("Vacuum failed: {e}")),
                }
            }
            if ui.button("Open Cache Folder").clicked() {
                let _ = open::that(config::app_data_dir());
            }
            if ui
                .button(egui::RichText::new("Clear Thumbnail Cache").color(theme::DANGER_RED))
                .clicked()
            {
                let _ = self.db.clear_thumbnail_cache();
                for it in &mut self.items {
                    it.thumb_state = ThumbState::Pending;
                }
                self.thumbs.clear_cache();
                self.cached_db_stats = self.db.stats();
                self.show_toast("Thumbnail cache cleared — rebuilding in background");
            }
        });
    }

    fn draw_display_tab(&mut self, ui: &mut egui::Ui) {
        let mut save = false;
        let mut rescan = false;

        ui.label(egui::RichText::new("Grid & Scanning").size(15.0).strong().color(theme::ACCENT));
        if ui
            .checkbox(&mut self.settings.skip_hidden_files, "Skip hidden & system files/folders")
            .changed()
        {
            save = true;
            rescan = true;
        }
        ui.horizontal(|ui| {
            ui.label("Minimum file size (KB):");
            if ui
                .add(egui::DragValue::new(&mut self.settings.min_file_size_kb).range(0..=50_000))
                .changed()
            {
                save = true;
                rescan = true;
            }
        });
        if ui
            .checkbox(&mut self.settings.tile_crop_square, "Crop tiles to uniform squares (Google Photos style)")
            .changed()
        {
            self.grid.invalidate();
            save = true;
        }
        if ui
            .checkbox(&mut self.settings.show_badges, "Show duration & HEIC/RAW/GIF badges")
            .changed()
        {
            save = true;
        }
        if ui
            .checkbox(&mut self.settings.show_filenames_on_hover, "Show filename caption on tile hover")
            .changed()
        {
            save = true;
        }
        if ui
            .checkbox(&mut self.settings.show_filmstrip, "Show mini filmstrip in full-screen viewer")
            .changed()
        {
            save = true;
        }
        ui.add_space(10.0);
        ui.separator();
        ui.label(
            egui::RichText::new("Windows Explorer Thumbnails")
                .size(15.0)
                .strong()
                .color(theme::ACCENT),
        );
        ui.label(
            egui::RichText::new("Registers Lipi Gallery's lightweight thumbnail provider (per-user, no admin needed) so Windows Explorer always shows real photo/video previews instead of the app icon — even when Lipi Gallery is your default app for HEIC/HEIF.")
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
        );
        if ui
            .checkbox(
                &mut self.settings.explorer_thumbs_enabled,
                "Show real thumbnails in Windows Explorer (HEIC, HEIF, AVIF, RAW & defaults)",
            )
            .changed()
        {
            self.shell_ext_status = if self.settings.explorer_thumbs_enabled {
                shell_ext::register_explorer_thumbnails()
            } else {
                shell_ext::unregister_explorer_thumbnails()
            };
            if !self.shell_ext_status.last_message.is_empty() {
                self.show_toast(self.shell_ext_status.last_message.clone());
            }
            save = true;
        }
        ui.horizontal(|ui| {
            let status_txt = if self.shell_ext_status.registered {
                "Status: Registered in HKCU"
            } else if self.shell_ext_status.dll_installed {
                "Status: DLL present, not registered"
            } else {
                "Status: lipi_thumb_handler.dll not installed"
            };
            let lbl = ui.label(
                egui::RichText::new(status_txt)
                    .size(11.5)
                    .color(if self.shell_ext_status.registered {
                        theme::SUCCESS_GREEN
                    } else {
                        theme::TEXT_MUTED
                    }),
            );
            if let Some(ref dp) = self.shell_ext_status.dll_path {
                lbl.on_hover_text(dp);
            }
            if ui.button("Refresh Explorer Thumbnails").clicked() {
                self.shell_ext_status = shell_ext::register_explorer_thumbnails();
                shell_ext::refresh_explorer_icon_cache();
                self.show_toast("Refreshed Windows Explorer thumbnail registration");
            }
        });
        ui.horizontal(|ui| {
            ui.label("Background rescan interval (minutes, 0 = watcher only):");
            if ui
                .add(egui::DragValue::new(&mut self.settings.bg_scan_interval_mins).range(0..=240))
                .changed()
            {
                save = true;
                rescan = true;
            }
        });

        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new("Video & Slideshow").size(15.0).strong().color(theme::ACCENT));
        if ui
            .checkbox(&mut self.settings.autoplay_videos, "Auto-play videos when opened full screen")
            .changed()
        {
            save = true;
        }
        if ui
            .checkbox(&mut self.settings.video_loop, "Loop videos by default")
            .changed()
        {
            save = true;
        }
        ui.horizontal(|ui| {
            ui.label("Default video volume:");
            if ui
                .add(egui::Slider::new(&mut self.settings.video_volume, 0.0..=1.0))
                .changed()
            {
                save = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Slideshow interval (seconds):");
            if ui
                .add(egui::Slider::new(&mut self.settings.slideshow_interval_secs, 1.5..=15.0))
                .changed()
            {
                save = true;
            }
        });

        if rescan {
            self.apply_folder_rules_now();
        } else if save {
            self.mark_settings_dirty();
        }
    }

    fn draw_codecs_tab(&mut self, ui: &mut egui::Ui) {
        let cs = &self.codec_status;
        ui.label(egui::RichText::new("Bundled Media Codecs").size(15.0).strong().color(theme::ACCENT));
        ui.add_space(4.0);

        let status_row = |ui: &mut egui::Ui, label: &str, ok: bool, detail: &str| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(if ok { "●" } else { "○" })
                        .color(if ok { theme::SUCCESS_GREEN } else { theme::DANGER_RED }),
                );
                ui.label(egui::RichText::new(label).strong());
                ui.label(egui::RichText::new(detail).size(12.0).color(theme::TEXT_SECONDARY));
            });
        };

        status_row(
            ui,
            "FFmpeg:",
            cs.ffmpeg_path.is_some(),
            cs.ffmpeg_path.as_deref().unwrap_or("Not found (place ffmpeg.exe in codecs/)"),
        );
        status_row(
            ui,
            "FFprobe:",
            cs.ffprobe_path.is_some(),
            cs.ffprobe_path.as_deref().unwrap_or("Not found"),
        );
        status_row(
            ui,
            "HEIC / HEIF & HEVC:",
            cs.heic_supported,
            if cs.heic_supported {
                "Supported natively via bundled FFmpeg HEVC + HEIF demuxer"
            } else {
                "Unavailable without FFmpeg HEVC support"
            },
        );
        status_row(
            ui,
            "AV1 Video / AVIF:",
            cs.av1_decoder,
            if cs.av1_decoder { "Supported" } else { "Unavailable" },
        );
        if let Some(ref ver) = cs.ffmpeg_version {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(ver).monospace().size(11.0).color(theme::TEXT_MUTED));
        }

        ui.add_space(14.0);
        ui.separator();
        ui.label(egui::RichText::new("Keyboard Shortcuts").size(15.0).strong().color(theme::ACCENT));
        ui.add_space(4.0);

        egui::Grid::new("shortcuts_grid")
            .num_columns(2)
            .spacing([24.0, 4.0])
            .show(ui, |ui| {
                let rows = [
                    ("Ctrl + Mouse Wheel", "Resize gallery tiles"),
                    ("Ctrl + Click / Shift + Click", "Multi-select / range select"),
                    ("Ctrl + A", "Select all visible items"),
                    ("F5", "Rescan drives now"),
                    ("Left / Right Arrows", "Previous / Next photo or video"),
                    ("Mouse Wheel (viewer)", "Zoom image centered at cursor"),
                    ("Double-click (viewer)", "Toggle Fit / 200% zoom"),
                    ("R / Shift + R", "Rotate image 90° CW / CCW"),
                    ("Space", "Play/Pause video or slideshow"),
                    ("J / L", "Skip video -10s / +10s"),
                    (", / .", "Step video frame backward / forward"),
                    ("M", "Mute / unmute video"),
                    ("F", "Toggle Favorite"),
                    ("I", "Toggle EXIF & Info drawer"),
                    ("F11", "Toggle borderless fullscreen"),
                    ("Delete", "Move item to Recycle Bin"),
                    ("Esc", "Exit fullscreen viewer / close modal"),
                ];
                for (k, d) in rows {
                    ui.label(egui::RichText::new(k).monospace().size(12.0).color(theme::ACCENT));
                    ui.label(egui::RichText::new(d).size(12.5).color(theme::TEXT_SECONDARY));
                    ui.end_row();
                }
            });
    }

    fn draw_delete_modal(&mut self, ctx: &egui::Context) {
        if self.pending_delete.is_empty() {
            return;
        }
        let count = self.pending_delete.len();
        let preview = self.pending_delete[0].1.clone();
        let mut cancel = false;
        let mut confirm = false;

        egui::Window::new("Move to Recycle Bin?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                if count == 1 {
                    ui.label("Move this file to the Windows Recycle Bin?");
                    ui.label(egui::RichText::new(preview).monospace().size(11.5).color(theme::TEXT_SECONDARY));
                } else {
                    ui.label(format!("Move {count} selected files to the Windows Recycle Bin?"));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(egui::RichText::new("Move to Recycle Bin").color(theme::DANGER_RED))
                        .clicked()
                    {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if confirm {
            self.confirm_delete_items(ctx);
        } else if cancel {
            self.pending_delete.clear();
        }
    }

    fn draw_toast(&mut self, ctx: &egui::Context) {
        let Some((msg, at)) = self.toast.clone() else {
            return;
        };
        if at.elapsed() >= Duration::from_secs(3) {
            self.toast = None;
            return;
        }
        egui::Area::new(egui::Id::unique("toast_overlay"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -24.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::BG_CHIP)
                    .stroke(Stroke::new(1.0, theme::BORDER_STRONG))
                    .corner_radius(CornerRadius::same(22))
                    .shadow(theme::floating_shadow())
                    .inner_margin(egui::Margin::symmetric(18, 10))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(msg).size(13.0).color(theme::TEXT_PRIMARY));
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}
