//! Per-user Windows Explorer thumbnail provider & file-type registration (no admin rights needed!).
//!
//! Registers `lipi_thumb_handler.dll` (`{7C3E4A1B-9F28-4D6E-B5A0-8E2C1F4D9A01}`) for:
//!   - `HKCU\Software\Classes\Applications\Lipi-Gallery.exe` (so whenever Lipi Gallery is picked
//!     as default app for ANY image/video extension, Windows Explorer shows real thumbnails instead
//!     of the Lipi Gallery app icon!)
//!   - `HKCU\Software\Classes\.<ext>`, `SystemFileAssociations\.<ext>`, and the extension's active
//!     ProgID (e.g. `HEIC_auto_file`) for modern/RAW/HEIC/HEIF/AVIF formats Windows struggles with.

use crate::config;
use std::path::{Path, PathBuf};

#[cfg(windows)]
const THUMB_HANDLER_CLSID: &str = "{7C3E4A1B-9F28-4D6E-B5A0-8E2C1F4D9A01}";
#[cfg(windows)]
const ITHUMBNAIL_PROVIDER_SHELLEX: &str = r"ShellEx\{e357fccd-a995-4576-b01f-234630154e96}";
#[cfg(windows)]
const DLL_NAME: &str = "lipi_thumb_handler.dll";

/// Formats where we explicitly register our per-user Explorer thumbnail provider directly.
#[cfg(windows)]
const EXPLORER_IMAGE_EXTS: &[&str] = &[
    "heic", "heif", "heics", "heifs", "hif", "avif", "avifs", "dng", "raw", "cr2", "cr3", "nef",
    "arw", "orf", "rw2", "raf", "srw", "pef", "jxl",
];

#[derive(Debug, Clone, Default)]
pub struct ShellExtStatus {
    pub dll_installed: bool,
    pub dll_path: Option<String>,
    pub registered: bool,
    pub last_message: String,
}

#[cfg(windows)]
fn locate_source_dll() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let p = parent.join(DLL_NAME);
        if p.is_file() {
            return Some(p);
        }
        // Check sibling target/{release,debug} when running `cargo run`.
        if let Some(up1) = parent.parent() {
            for sub in ["release", "debug"] {
                let p = up1.join(sub).join(DLL_NAME);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    let fallback = config::app_data_dir().join(DLL_NAME);
    if fallback.is_file() {
        return Some(fallback);
    }
    None
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(Some(0))
        .collect()
}

#[cfg(windows)]
fn reg_set_sz(subkey: &str, name: Option<&str>, value: &str) -> bool {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let mut hkey: HKEY = std::ptr::null_mut();
    let sk_w = to_wide(subkey);
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sk_w.as_ptr(),
            0,
            std::ptr::null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        )
    };
    if rc != 0 {
        return false;
    }
    let val_w = to_wide(value);
    let name_w = name.map(to_wide);
    let name_ptr = name_w
        .as_ref()
        .map_or(std::ptr::null(), |v| v.as_ptr());
    let byte_len = (val_w.len() * 2) as u32;
    let ok = unsafe {
        RegSetValueExW(
            hkey,
            name_ptr,
            0,
            REG_SZ,
            val_w.as_ptr() as *const u8,
            byte_len,
        ) == 0
    };
    unsafe { RegCloseKey(hkey) };
    ok
}

#[cfg(windows)]
fn reg_set_dword(subkey: &str, name: &str, value: u32) -> bool {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
        REG_DWORD, REG_OPTION_NON_VOLATILE,
    };

    let mut hkey: HKEY = std::ptr::null_mut();
    let sk_w = to_wide(subkey);
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sk_w.as_ptr(),
            0,
            std::ptr::null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        )
    };
    if rc != 0 {
        return false;
    }
    let name_w = to_wide(name);
    let ok = unsafe {
        RegSetValueExW(
            hkey,
            name_w.as_ptr(),
            0,
            REG_DWORD,
            &value as *const u32 as *const u8,
            std::mem::size_of::<u32>() as u32,
        ) == 0
    };
    unsafe { RegCloseKey(hkey) };
    ok
}

#[cfg(windows)]
fn reg_get_sz(subkey: &str, name: Option<&str>) -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
    };

    let mut hkey: HKEY = std::ptr::null_mut();
    let sk_w = to_wide(subkey);
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sk_w.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 {
        return None;
    }
    let name_w = name.map(to_wide);
    let name_ptr = name_w
        .as_ref()
        .map_or(std::ptr::null(), |v| v.as_ptr());
    let mut val_type: u32 = 0;
    let mut buf = [0u16; 520];
    let mut size: u32 = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            std::ptr::null_mut(),
            &mut val_type,
            buf.as_mut_ptr() as *mut u8,
            &mut size,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if rc != 0 || val_type != REG_SZ {
        return None;
    }
    let u16_len = (size as usize / 2).min(buf.len());
    let end = buf[..u16_len]
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(u16_len);
    Some(String::from_utf16_lossy(&buf[..end]))
}

#[cfg(windows)]
fn reg_delete_tree(subkey: &str) {
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    let sk_w = to_wide(subkey);
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, sk_w.as_ptr());
    }
}

#[cfg(windows)]
fn notify_shell_assoc_changed() {
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
}

#[cfg(windows)]
fn install_dll_to_app_data() -> Result<PathBuf, String> {
    let dest = config::app_data_dir().join(DLL_NAME);
    if let Some(src) = locate_source_dll() {
        if src != dest {
            let need_copy = if dest.is_file() {
                let s_meta = std::fs::metadata(&src).ok();
                let d_meta = std::fs::metadata(&dest).ok();
                match (s_meta, d_meta) {
                    (Some(sm), Some(dm)) => {
                        sm.len() != dm.len() || sm.modified().ok() > dm.modified().ok()
                    }
                    _ => true,
                }
            } else {
                true
            };
            if need_copy {
                // If Explorer currently has the old DLL mapped, keep using the existing copy cleanly.
                if let Err(e) = std::fs::copy(&src, &dest)
                    && !dest.is_file()
                {
                    return Err(format!("Could not install {DLL_NAME}: {e}"));
                }
            }
        }
        return Ok(dest);
    }
    Err(format!("{DLL_NAME} not found next to executable."))
}

#[cfg(windows)]
pub fn status() -> ShellExtStatus {
    let clsid_key = format!(r"Software\Classes\CLSID\{THUMB_HANDLER_CLSID}\InprocServer32");
    let reg_dll = reg_get_sz(&clsid_key, None);
    let dll_exists = reg_dll
        .as_deref()
        .is_some_and(|p| Path::new(p).is_file());
    let local_dll = config::app_data_dir().join(DLL_NAME);
    ShellExtStatus {
        dll_installed: local_dll.is_file() || locate_source_dll().is_some(),
        dll_path: reg_dll.or_else(|| {
            local_dll
                .is_file()
                .then(|| local_dll.to_string_lossy().to_string())
        }),
        registered: dll_exists,
        last_message: String::new(),
    }
}

#[cfg(windows)]
pub fn register_explorer_thumbnails() -> ShellExtStatus {
    let dll_path = match install_dll_to_app_data() {
        Ok(p) => p,
        Err(e) => {
            return ShellExtStatus {
                last_message: e,
                ..status()
            };
        }
    };
    let dll_str = dll_path.to_string_lossy().to_string();

    // 1. Register COM CLSID per-user with DisableProcessIsolation so IInitializeWithFile
    //    can read lipi_gallery.db and invoke hidden FFmpeg for HEIC/HEIF/AVIF/RAW thumbnails.
    let clsid_base = format!(r"Software\Classes\CLSID\{THUMB_HANDLER_CLSID}");
    reg_set_sz(&clsid_base, None, "Lipi Gallery Thumbnail Provider");
    reg_set_dword(&clsid_base, "DisableProcessIsolation", 1);
    let inproc = format!(r"{clsid_base}\InprocServer32");
    reg_set_sz(&inproc, None, &dll_str);
    reg_set_sz(&inproc, Some("ThreadingModel"), "Apartment");

    // 2. Register on `Applications\Lipi-Gallery.exe` so ANY image/video extension set to open
    //    with Lipi Gallery always shows real photo/video thumbnails with NO app-icon overlay!
    let app_key = r"Software\Classes\Applications\Lipi-Gallery.exe";
    reg_set_sz(app_key, Some("FriendlyAppName"), "Lipi Gallery");
    reg_set_dword(app_key, "Treatment", 0);
    reg_set_sz(app_key, Some("TypeOverlay"), "");
    if let Ok(exe) = std::env::current_exe() {
        let exe_str = exe.to_string_lossy().to_string();
        reg_set_sz(&format!(r"{app_key}\DefaultIcon"), None, &format!("{exe_str},0"));
        reg_set_sz(
            &format!(r"{app_key}\shell\open\command"),
            None,
            &format!("\"{exe_str}\" \"%1\""),
        );
    }
    reg_set_sz(
        &format!(r"{app_key}\{ITHUMBNAIL_PROVIDER_SHELLEX}"),
        None,
        THUMB_HANDLER_CLSID,
    );

    // 3. Register directly on HEIC/HEIF/AVIF/RAW extensions, SystemFileAssociations,
    //    and any active auto_file ProgID so Explorer overrides the failing WIC provider.
    for ext in EXPLORER_IMAGE_EXTS {
        let ext_key = format!(r"Software\Classes\.{ext}");
        reg_set_sz(&ext_key, Some("PerceivedType"), "image");
        reg_set_dword(&ext_key, "Treatment", 0);
        reg_set_sz(&ext_key, Some("TypeOverlay"), "");
        reg_set_sz(
            &format!(r"{ext_key}\{ITHUMBNAIL_PROVIDER_SHELLEX}"),
            None,
            THUMB_HANDLER_CLSID,
        );

        let sfa_key = format!(r"Software\Classes\SystemFileAssociations\.{ext}");
        reg_set_sz(&sfa_key, Some("PerceivedType"), "image");
        reg_set_dword(&sfa_key, "Treatment", 0);
        reg_set_sz(&sfa_key, Some("TypeOverlay"), "");
        reg_set_sz(
            &format!(r"{sfa_key}\{ITHUMBNAIL_PROVIDER_SHELLEX}"),
            None,
            THUMB_HANDLER_CLSID,
        );

        if let Some(progid) = reg_get_sz(&ext_key, None)
            && !progid.is_empty()
        {
            let pk = format!(r"Software\Classes\{progid}");
            reg_set_dword(&pk, "Treatment", 0);
            reg_set_sz(&pk, Some("TypeOverlay"), "");
            reg_set_sz(
                &format!(r"{pk}\{ITHUMBNAIL_PROVIDER_SHELLEX}"),
                None,
                THUMB_HANDLER_CLSID,
            );
        }
    }

    notify_shell_assoc_changed();
    refresh_explorer_icon_cache();

    let mut st = status();
    st.last_message = "Windows Explorer thumbnails enabled for HEIC/HEIF & Lipi Gallery defaults".to_string();
    st
}

#[cfg(windows)]
pub fn unregister_explorer_thumbnails() -> ShellExtStatus {
    reg_delete_tree(&format!(r"Software\Classes\CLSID\{THUMB_HANDLER_CLSID}"));
    reg_delete_tree(&format!(
        r"Software\Classes\Applications\Lipi-Gallery.exe\{ITHUMBNAIL_PROVIDER_SHELLEX}"
    ));
    for ext in EXPLORER_IMAGE_EXTS {
        reg_delete_tree(&format!(
            r"Software\Classes\.{ext}\{ITHUMBNAIL_PROVIDER_SHELLEX}"
        ));
        reg_delete_tree(&format!(
            r"Software\Classes\SystemFileAssociations\.{ext}\{ITHUMBNAIL_PROVIDER_SHELLEX}"
        ));
    }
    notify_shell_assoc_changed();
    let mut st = status();
    st.last_message = "Windows Explorer thumbnail handler removed".to_string();
    st
}

/// Ask Windows Explorer to flush stale icon/thumbnail views gently (never kills Explorer).
#[cfg(windows)]
pub fn refresh_explorer_icon_cache() {
    notify_shell_assoc_changed();
    let mut cmd = std::process::Command::new("ie4uinit.exe");
    cmd.arg("-show");
    crate::decoder::configure_hidden_command(&mut cmd);
    let _ = cmd.spawn();
}

#[cfg(not(windows))]
pub fn status() -> ShellExtStatus {
    ShellExtStatus::default()
}

#[cfg(not(windows))]
pub fn register_explorer_thumbnails() -> ShellExtStatus {
    ShellExtStatus::default()
}

#[cfg(not(windows))]
pub fn unregister_explorer_thumbnails() -> ShellExtStatus {
    ShellExtStatus::default()
}

#[cfg(not(windows))]
pub fn refresh_explorer_icon_cache() {}
