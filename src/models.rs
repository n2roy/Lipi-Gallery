use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum MediaType {
    Image = 0,
    Video = 1,
}

impl MediaType {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Video,
            _ => Self::Image,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum ThumbState {
    Pending = 0,
    Ready = 1,
    Failed = 2,
}

impl ThumbState {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Ready,
            2 => Self::Failed,
            _ => Self::Pending,
        }
    }
}

/// Compact in-memory representation of a media file in the gallery index.
/// Shared `Arc<str>` strings for drive/folder keep RAM tiny across tens of thousands of files.
#[derive(Debug, Clone)]
pub struct MediaItem {
    pub id: i64,
    pub path: String,
    pub drive: Arc<str>,
    pub folder: Arc<str>,
    pub folder_name: Arc<str>,
    pub file_name: Box<str>,
    pub ext: Box<str>,
    pub media_type: MediaType,
    pub size_bytes: u64,
    pub mtime_secs: i64,
    pub ctime_secs: i64,
    pub date_taken_secs: i64,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub orientation: u8,
    pub camera_model: Option<Box<str>>,
    pub is_favorite: bool,
    pub thumb_state: ThumbState,
}

impl MediaItem {
    /// Best timestamp for timeline sorting and display.
    #[inline]
    pub fn effective_timestamp(&self) -> i64 {
        if self.date_taken_secs > 0 {
            self.date_taken_secs
        } else if self.mtime_secs > 0 {
            self.mtime_secs
        } else {
            self.ctime_secs
        }
    }

    #[inline]
    pub fn is_heic(&self) -> bool {
        matches!(self.ext.as_ref(), "heic" | "heif" | "heics" | "heifs" | "hif")
    }

    #[inline]
    pub fn is_raw(&self) -> bool {
        matches!(
            self.ext.as_ref(),
            "dng" | "raw" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "srw" | "pef"
        )
    }
}

/// Rich metadata displayed in the full-screen viewer info drawer.
#[derive(Debug, Clone, Default)]
pub struct MediaMeta {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub codec_name: Option<String>,
    pub audio_codec: Option<String>,
    pub fps: Option<f32>,
    pub bitrate_bps: Option<u64>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub date_taken: Option<String>,
    pub exposure_time: Option<String>,
    pub f_number: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
    pub orientation: Option<u32>,
    pub color_space: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupMode {
    DriveFolder,
    Timeline,
    Folders,
    AllMedia,
}

impl GroupMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::DriveFolder => "Drive & Folder",
            Self::Timeline => "Timeline",
            Self::Folders => "Folders",
            Self::AllMedia => "All Media",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortMode {
    Newest,
    Oldest,
    NameAsc,
    NameDesc,
    SizeDesc,
}

impl SortMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest",
            Self::Oldest => "Oldest",
            Self::NameAsc => "Name A–Z",
            Self::NameDesc => "Name Z–A",
            Self::SizeDesc => "Largest",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterMode {
    All,
    Photos,
    Videos,
    Favorites,
    Heic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub excluded_paths: Vec<String>,
    pub excluded_folder_names: Vec<String>,
    pub extra_include_folders: Vec<String>,
    pub disabled_drives: Vec<String>,
    pub skip_hidden_files: bool,
    pub min_file_size_kb: u64,
    pub tile_size: f32,
    pub group_mode: GroupMode,
    pub sort_mode: SortMode,
    pub show_badges: bool,
    pub show_filenames_on_hover: bool,
    pub autoplay_videos: bool,
    pub video_volume: f32,
    pub video_loop: bool,
    pub slideshow_interval_secs: f32,
    pub bg_scan_interval_mins: u32,
    pub sidebar_expanded: bool,
    pub show_filmstrip: bool,
    pub thumb_workers: usize,
    pub tile_crop_square: bool,
    pub explorer_thumbs_enabled: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            excluded_paths: crate::config::default_excluded_paths(),
            excluded_folder_names: crate::config::default_excluded_folder_names(),
            extra_include_folders: Vec::new(),
            disabled_drives: Vec::new(),
            skip_hidden_files: true,
            min_file_size_kb: 0,
            tile_size: 176.0,
            group_mode: GroupMode::DriveFolder,
            sort_mode: SortMode::Newest,
            show_badges: true,
            show_filenames_on_hover: true,
            autoplay_videos: true,
            video_volume: 0.85,
            video_loop: false,
            slideshow_interval_secs: 4.0,
            bg_scan_interval_mins: 15,
            sidebar_expanded: true,
            show_filmstrip: true,
            thumb_workers: 0,
            tile_crop_square: true,
            explorer_thumbs_enabled: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DriveInfo {
    pub root: String,
    pub display_name: String,
    pub drive_type: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ScanProgress {
    pub active: bool,
    pub current_folder: String,
    pub dirs_scanned: u64,
    pub files_found: u64,
    pub files_added: u64,
    pub files_updated: u64,
    pub files_removed: u64,
    pub last_completed_unix: i64,
    pub status_text: String,
}

#[derive(Debug, Clone, Default)]
pub struct DbStats {
    pub db_path: String,
    pub db_size_bytes: u64,
    pub wal_size_bytes: u64,
    pub total_files: u64,
    pub photo_count: u64,
    pub video_count: u64,
    pub heic_count: u64,
    pub favorite_count: u64,
    pub thumb_ready_count: u64,
    pub thumb_pending_count: u64,
    pub thumb_failed_count: u64,
    pub thumb_blob_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct CodecStatus {
    pub ffmpeg_path: Option<String>,
    pub ffprobe_path: Option<String>,
    pub ffmpeg_version: Option<String>,
    pub hevc_decoder: bool,
    pub heic_supported: bool,
    pub av1_decoder: bool,
}

#[derive(Debug, Clone)]
pub struct ScannedFileEntry {
    pub path: String,
    pub drive: String,
    pub folder: String,
    pub folder_name: String,
    pub file_name: String,
    pub ext: String,
    pub media_type: MediaType,
    pub size_bytes: u64,
    pub mtime_secs: i64,
    pub ctime_secs: i64,
}

/// Normalize a Windows path for case-insensitive comparison.
pub fn normalize_path_key(p: &str) -> String {
    let mut s = p.replace('/', "\\").trim().to_ascii_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

/// Extract drive string (e.g., `C:\`) from a path.
pub fn extract_drive(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        format!("{}:\\", (bytes[0] as char).to_ascii_uppercase())
    } else if path.starts_with("\\\\") {
        let rest = &path[2..];
        let mut parts = rest.split('\\');
        if let (Some(srv), Some(share)) = (parts.next(), parts.next()) {
            return format!("\\\\{}\\{}\\", srv, share);
        }
        "\\\\Network\\".to_string()
    } else {
        "Other\\".to_string()
    }
}

/// Extract parent folder path and short folder display name.
pub fn extract_folder_info(path: &Path) -> (String, String) {
    let parent = path.parent().unwrap_or(path);
    let folder = parent.to_string_lossy().to_string();
    let folder_name = parent
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            if folder.ends_with('\\') {
                folder.clone()
            } else {
                format!("{folder}\\")
            }
        });
    (folder, folder_name)
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_duration_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn format_timestamp(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "Unknown".to_string();
    }
    chrono::DateTime::from_timestamp(unix_secs, 0)
        .map(|dt| dt.with_timezone(&chrono::Local).format("%b %d, %Y %I:%M %p").to_string())
        .unwrap_or_else(|| "Unknown".to_string())
}

pub fn format_date_bucket(unix_secs: i64) -> (i32, u32, String) {
    if unix_secs <= 0 {
        return (0, 0, "Unknown Date".to_string());
    }
    match chrono::DateTime::from_timestamp(unix_secs, 0) {
        Some(dt) => {
            let local = dt.with_timezone(&chrono::Local);
            use chrono::Datelike;
            (local.year(), local.month(), local.format("%B %Y").to_string())
        }
        None => (0, 0, "Unknown Date".to_string()),
    }
}
