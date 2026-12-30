use crate::models::{normalize_path_key, AppSettings, DriveInfo, MediaType};
use std::path::{Path, PathBuf};

pub const DB_FILE_NAME: &str = "lipi_gallery.db";
pub const THUMB_MAX_EDGE: u32 = 256;
pub const THUMB_JPEG_QUALITY: u8 = 80;

pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "webp", "gif", "bmp", "dib", "tif", "tiff", "heic",
    "heif", "heics", "heifs", "hif", "avif", "avifs", "ico", "tga", "qoi", "pbm", "pgm", "ppm",
    "pam", "dds", "hdr", "farbfeld", "dng", "raw", "cr2", "cr3", "nef", "arw", "orf", "rw2",
    "raf", "srw", "pef", "jxl",
];

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "avi", "webm", "wmv", "flv", "f4v", "3gp", "3g2", "mpg", "mpeg",
    "mpe", "ts", "mts", "m2ts", "vob", "ogv", "asf", "rm", "rmvb", "divx",
];

pub fn classify_extension(ext_lower: &str) -> Option<MediaType> {
    if IMAGE_EXTENSIONS.contains(&ext_lower) {
        Some(MediaType::Image)
    } else if VIDEO_EXTENSIONS.contains(&ext_lower) {
        Some(MediaType::Video)
    } else {
        None
    }
}

pub fn classify_path(path: &Path) -> Option<(MediaType, String)> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let media_type = classify_extension(&ext)?;
    Some((media_type, ext))
}

/// Default full-path exclusions (Windows system folders + requested folders).
pub fn default_excluded_paths() -> Vec<String> {
    vec![
        r"C:\Windows",
        r"C:\Program Files",
        r"C:\Program Files (x86)",
        r"C:\ProgramData",
        r"C:\$Recycle.Bin",
        r"C:\System Volume Information",
        r"C:\Recovery",
        r"C:\PerfLogs",
        r"C:\Boot",
        r"C:\Windows.old",
        r"C:\$WinREAgent",
        r"C:\Config.Msi",
        r"C:\MSOCache",
        r"C:\Intel",
        r"C:\AMD",
        r"C:\NVIDIA",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// Default folder names excluded on ALL drives (system caches, recycle bins, dev artifacts).
pub fn default_excluded_folder_names() -> Vec<String> {
    vec![
        "$RECYCLE.BIN",
        "System Volume Information",
        "AppData",
        "WindowsApps",
        "WpSystem",
        "WUDownloadCache",
        "OneDriveTemp",
        "CrashDumps",
        "$WinREAgent",
        "Config.Msi",
        "MSOCache",
        ".git",
        "node_modules",
        "target",
        "__pycache__",
        ".venv",
        "venv",
        ".cache",
        "Cache",
        "Code Cache",
        "GPUCache",
        "DawnCache",
        ".cargo",
        ".rustup",
        ".gradle",
        ".android",
        ".nuget",
        ".npm",
        ".vscode",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

pub fn app_data_dir() -> PathBuf {
    if let Some(proj) = directories::ProjectDirs::from("com", "Lipi", "Lipi-Gallery") {
        let dir = proj.data_local_dir().to_path_buf();
        let _ = std::fs::create_dir_all(&dir);
        return dir;
    }
    let fallback = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data");
    let _ = std::fs::create_dir_all(&fallback);
    fallback
}

pub fn db_path() -> PathBuf {
    app_data_dir().join(DB_FILE_NAME)
}

pub fn codec_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        dirs.push(parent.join("codecs"));
        dirs.push(parent.to_path_buf());
        // Walk up to 2 parents so `target/debug/Lipi-Gallery.exe` still finds `<repo>/codecs`.
        if let Some(up1) = parent.parent() {
            dirs.push(up1.join("codecs"));
            if let Some(up2) = up1.parent() {
                dirs.push(up2.join("codecs"));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("codecs"));
    }
    dirs.push(app_data_dir().join("codecs"));
    dirs
}

/// Pre-compiled, fast case-insensitive exclusion checker.
#[derive(Debug, Clone)]
pub struct ExclusionMatcher {
    excluded_paths: Vec<String>,
    excluded_names: Vec<String>,
    extra_includes: Vec<String>,
    disabled_drives: Vec<String>,
    pub skip_hidden_files: bool,
    pub min_file_size_bytes: u64,
}

impl ExclusionMatcher {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            excluded_paths: settings
                .excluded_paths
                .iter()
                .map(|s| normalize_path_key(s))
                .filter(|s| !s.is_empty())
                .collect(),
            excluded_names: settings
                .excluded_folder_names
                .iter()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
            extra_includes: settings
                .extra_include_folders
                .iter()
                .map(|s| normalize_path_key(s))
                .filter(|s| !s.is_empty())
                .collect(),
            disabled_drives: settings
                .disabled_drives
                .iter()
                .map(|s| normalize_path_key(s))
                .filter(|s| !s.is_empty())
                .collect(),
            skip_hidden_files: settings.skip_hidden_files,
            min_file_size_bytes: settings.min_file_size_kb.saturating_mul(1024),
        }
    }

    #[inline]
    fn path_starts_with_dir(path_key: &str, dir_key: &str) -> bool {
        if path_key == dir_key {
            return true;
        }
        if let Some(rest) = path_key.strip_prefix(dir_key) {
            dir_key.ends_with('\\') || rest.starts_with('\\')
        } else {
            false
        }
    }

    pub fn is_extra_included(&self, path_key: &str) -> bool {
        self.extra_includes
            .iter()
            .any(|inc| Self::path_starts_with_dir(path_key, inc))
    }

    pub fn is_drive_disabled(&self, drive_root: &str) -> bool {
        let key = normalize_path_key(drive_root);
        self.disabled_drives
            .iter()
            .any(|d| Self::path_starts_with_dir(&key, d) || key.starts_with(d))
    }

    /// Check if a directory or file path should be skipped during scanning/watching.
    pub fn is_path_excluded(&self, path: &Path, is_dir: bool) -> bool {
        let raw = path.to_string_lossy();
        let key = normalize_path_key(&raw);

        // Explicit extra include overrides drive disabling and ancestor path exclusions.
        if self.is_extra_included(&key) {
            return false;
        }

        // Check disabled drives (unless an extra include sits beneath this directory!).
        if self.disabled_drives.iter().any(|d| Self::path_starts_with_dir(&key, d)) {
            if is_dir
                && self
                    .extra_includes
                    .iter()
                    .any(|inc| Self::path_starts_with_dir(inc, &key))
            {
                return false;
            }
            return true;
        }

        // Check exact path prefix exclusions.
        if self
            .excluded_paths
            .iter()
            .any(|ex| Self::path_starts_with_dir(&key, ex))
        {
            if is_dir
                && self
                    .extra_includes
                    .iter()
                    .any(|inc| Self::path_starts_with_dir(inc, &key))
            {
                return false;
            }
            return true;
        }

        // Check folder-name exclusions on directory components only.
        if !self.excluded_names.is_empty() {
            let dir_to_check = if is_dir {
                Some(path)
            } else {
                path.parent()
            };
            if let Some(d) = dir_to_check {
                for comp in d.components() {
                    if let std::path::Component::Normal(name) = comp {
                        let lower = name.to_string_lossy().to_ascii_lowercase();
                        if self.excluded_names.iter().any(|ex| ex == &lower) {
                            if is_dir
                                && self
                                    .extra_includes
                                    .iter()
                                    .any(|inc| Self::path_starts_with_dir(inc, &key))
                            {
                                return false;
                            }
                            return true;
                        }
                    }
                }
            }
        }

        false
    }

    pub fn is_path_str_excluded(&self, path_str: &str, is_dir: bool) -> bool {
        self.is_path_excluded(Path::new(path_str), is_dir)
    }
}

/// Check Windows file attributes without extra syscalls beyond `GetFileAttributesW`.
#[cfg(windows)]
pub fn path_attributes(path: &Path) -> Option<(bool, bool, bool)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_ATTRIBUTE_SYSTEM, INVALID_FILE_ATTRIBUTES,
    };

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        return None;
    }
    let is_hidden = (attrs & FILE_ATTRIBUTE_HIDDEN) != 0;
    let is_system = (attrs & FILE_ATTRIBUTE_SYSTEM) != 0;
    let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    Some((is_hidden, is_system, is_reparse))
}

#[cfg(not(windows))]
pub fn path_attributes(_path: &Path) -> Option<(bool, bool, bool)> {
    Some((false, false, false))
}

/// Discover mounted Windows fixed and removable drives with volume labels & capacity.
#[cfg(windows)]
pub fn discover_drives() -> Vec<DriveInfo> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_REMOTE: u32 = 4;

    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();

    for i in 0..26u8 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let ch = (b'A' + i) as char;
        let root = format!("{ch}:\\");
        let wide: Vec<u16> = std::ffi::OsStr::new(&root)
            .encode_wide()
            .chain(Some(0))
            .collect();

        let dtype = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if dtype != DRIVE_FIXED && dtype != DRIVE_REMOVABLE && dtype != DRIVE_REMOTE {
            continue;
        }

        let drive_type = match dtype {
            DRIVE_FIXED => "Local Disk",
            DRIVE_REMOVABLE => "Removable",
            DRIVE_REMOTE => "Network",
            _ => "Drive",
        }
        .to_string();

        let mut vol_name = [0u16; 261];
        let ok = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                vol_name.as_mut_ptr(),
                vol_name.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        let label = if ok != 0 {
            let len = vol_name.iter().position(|&c| c == 0).unwrap_or(0);
            String::from_utf16_lossy(&vol_name[..len]).trim().to_string()
        } else {
            String::new()
        };

        let mut free_avail = 0u64;
        let mut total_bytes = 0u64;
        let mut total_free = 0u64;
        unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_avail,
                &mut total_bytes,
                &mut total_free,
            );
        }

        let display_name = if label.is_empty() {
            format!("{drive_type} ({ch}:)")
        } else {
            format!("{label} ({ch}:)")
        };

        drives.push(DriveInfo {
            root,
            display_name,
            drive_type,
            total_bytes,
            free_bytes: free_avail,
        });
    }

    drives
}

#[cfg(not(windows))]
pub fn discover_drives() -> Vec<DriveInfo> {
    Vec::new()
}

/// Default writable fallback folder when a source directory is protected / read-only.
pub fn user_fallback_save_dir() -> PathBuf {
    if let Some(ud) = directories::UserDirs::new() {
        if let Some(pics) = ud.picture_dir() {
            return pics.join("Lipi Gallery");
        }
        if let Some(dl) = ud.download_dir() {
            return dl.join("Lipi Gallery");
        }
        return ud.home_dir().join("Pictures").join("Lipi Gallery");
    }
    app_data_dir().join("Saved")
}

/// Result of attempting to save a file with atomic replace + PermissionDenied Save As fallback.
#[derive(Debug)]
pub enum SafeWriteResult {
    Saved(PathBuf),
    Cancelled(String),
    Error(String),
}

/// Atomically write `bytes` to `target` via a sibling temp file and replace.
/// When `allow_clear_readonly` is true and `target` exists with the read-only attribute,
/// it clears read-only before replacing (used only after explicit overwrite confirmation).
pub fn write_bytes_atomically(
    target: &Path,
    bytes: &[u8],
    allow_clear_readonly: bool,
) -> std::io::Result<()> {
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        std::fs::create_dir_all(parent)?;
    }

    if allow_clear_readonly && target.exists() {
        if let Ok(meta) = std::fs::metadata(target) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                perms.set_readonly(false);
                let _ = std::fs::set_permissions(target, perms);
            }
        }
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let tmp_path = parent.join(format!(".{stem}.lipi_tmp_{}_{}", std::process::id(), nanos));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.flush()?;
        let _ = f.sync_all();
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }

    let replace_res = replace_file_atomic(&tmp_path, target);
    if let Err(e) = replace_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file_atomic(tmp_path: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let src_w: Vec<u16> = tmp_path.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst_w: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn replace_file_atomic(tmp_path: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::rename(tmp_path, target)
}

/// Write `bytes` to `target`. If the source folder rejects the write with Access Denied (os error 5)
/// or read-only filesystem, automatically prompt the user with a Save As dialog defaulting to
/// `Pictures\Lipi Gallery` so edits are never lost.
pub fn write_bytes_with_fallback(
    target: &Path,
    bytes: &[u8],
    allow_clear_readonly: bool,
    dialog_title: &str,
) -> SafeWriteResult {
    match write_bytes_atomically(target, bytes, allow_clear_readonly) {
        Ok(()) => SafeWriteResult::Saved(target.to_path_buf()),
        Err(e)
            if e.kind() == std::io::ErrorKind::PermissionDenied
                || e.raw_os_error() == Some(5)
                || e.raw_os_error() == Some(19) =>
        {
            let fallback_dir = user_fallback_save_dir();
            let _ = std::fs::create_dir_all(&fallback_dir);
            let file_name = target
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "image.jpg".to_string());
            let mut dlg = rfd::FileDialog::new()
                .set_title(dialog_title)
                .set_directory(&fallback_dir)
                .set_file_name(&file_name);
            if let Some(ext) = target.extension().and_then(|s| s.to_str()) {
                dlg = dlg.add_filter(ext.to_ascii_uppercase(), &[ext]);
            }
            if let Some(chosen) = dlg.save_file() {
                match write_bytes_atomically(&chosen, bytes, true) {
                    Ok(()) => SafeWriteResult::Saved(chosen),
                    Err(e2) => SafeWriteResult::Error(format!(
                        "Save failed at {}: {e2}",
                        chosen.display()
                    )),
                }
            } else {
                SafeWriteResult::Cancelled(
                    "Folder is protected (Access denied) — choose another folder with Save As…".to_string(),
                )
            }
        }
        Err(e) => SafeWriteResult::Error(format!("Save failed: {e}")),
    }
}

/// Show a Save As dialog for an image file and write atomically.
pub fn save_bytes_dialog(
    suggested_path: &Path,
    bytes: &[u8],
    dialog_title: &str,
) -> SafeWriteResult {
    let start_dir = suggested_path
        .parent()
        .filter(|p| p.is_dir())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(user_fallback_save_dir);
    let file_name = suggested_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "image.jpg".to_string());
    let mut dlg = rfd::FileDialog::new()
        .set_title(dialog_title)
        .set_directory(&start_dir)
        .set_file_name(&file_name);
    if let Some(ext) = suggested_path.extension().and_then(|s| s.to_str()) {
        dlg = dlg.add_filter(ext.to_ascii_uppercase(), &[ext]);
    }
    if let Some(chosen) = dlg.save_file() {
        match write_bytes_atomically(&chosen, bytes, true) {
            Ok(()) => SafeWriteResult::Saved(chosen),
            Err(e) => SafeWriteResult::Error(format!("Save failed: {e}")),
        }
    } else {
        SafeWriteResult::Cancelled(String::new())
    }
}
