//! Lightweight Windows Explorer `IThumbnailProvider` COM shell extension for Lipi Gallery.
//!
//! Lookup order for every thumbnail request from Explorer:
//!   1. Read-only lookup inside `%LOCALAPPDATA%\Lipi\Lipi-Gallery\data\lipi_gallery.db` (<1 ms!)
//!   2. Pure-Rust decode for standard image formats (JPEG, PNG, WebP, GIF, BMP, TIFF, ICO, etc.)
//!   3. Hidden-window FFmpeg decode for HEIC/HEIF/AVIF/RAW/videos (using ~30 ms embedded HEIC
//!      thumbnail stream when present, never passing `-vf` to multi-tile HEIF Tile Grids!)

#![cfg(windows)]

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageReader};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::HashSet;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use windows_sys::Win32::Graphics::Gdi::{
    CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};

type HResult = i32;

const S_OK: HResult = 0;
const S_FALSE: HResult = 1;
const E_NOINTERFACE: HResult = -2147467262; // 0x80004002
const E_POINTER: HResult = -2147467261; // 0x80004003
const E_FAIL: HResult = -2147467259; // 0x80004005
const E_UNEXPECTED: HResult = -2147418113; // 0x8000FFFF
const CLASS_E_NOAGGREGATION: HResult = -2147221232; // 0x80040110
const CLASS_E_CLASSNOTAVAILABLE: HResult = -2147221231; // 0x80040111
const HRESULT_ALREADY_INITIALIZED: HResult = -2147023649; // 0x800704DF

const WTSAT_RGB: i32 = 1;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

// {7C3E4A1B-9F28-4D6E-B5A0-8E2C1F4D9A01}
pub const CLSID_LIPI_THUMB_PROVIDER: Guid = Guid {
    data1: 0x7C3E_4A1B,
    data2: 0x9F28,
    data3: 0x4D6E,
    data4: [0xB5, 0xA0, 0x8E, 0x2C, 0x1F, 0x4D, 0x9A, 0x01],
};

// {00000000-0000-0000-C000-000000000046}
const IID_IUNKNOWN: Guid = Guid {
    data1: 0x0000_0000,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

// {00000001-0000-0000-C000-000000000046}
const IID_ICLASS_FACTORY: Guid = Guid {
    data1: 0x0000_0001,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

// {E357FCCD-A995-4576-B01F-234630154E96}
const IID_ITHUMBNAIL_PROVIDER: Guid = Guid {
    data1: 0xE357_FCCD,
    data2: 0xA995,
    data3: 0x4576,
    data4: [0xB0, 0x1F, 0x23, 0x46, 0x30, 0x15, 0x4E, 0x96],
};

// {B7D14566-0509-4CCE-A71F-0A554233BD9B}
const IID_IINITIALIZE_WITH_FILE: Guid = Guid {
    data1: 0xB7D1_4566,
    data2: 0x0509,
    data3: 0x4CCE,
    data4: [0xA7, 0x1F, 0x0A, 0x55, 0x42, 0x33, 0xBD, 0x9B],
};

static DLL_LOCK_COUNT: AtomicI32 = AtomicI32::new(0);

#[repr(C)]
struct ThumbnailProviderVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_thumbnail: unsafe extern "system" fn(*mut c_void, u32, *mut HBITMAP, *mut i32) -> HResult,
}

#[repr(C)]
struct InitializeWithFileVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    initialize: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HResult,
}

#[repr(C)]
struct ClassFactoryVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    create_instance: unsafe extern "system" fn(*mut c_void, *mut c_void, *const Guid, *mut *mut c_void) -> HResult,
    lock_server: unsafe extern "system" fn(*mut c_void, i32) -> HResult,
}

#[repr(C)]
struct ThumbHandlerObject {
    tp_vtbl: *const ThumbnailProviderVtbl,
    iwf_vtbl: *const InitializeWithFileVtbl,
    ref_count: AtomicU32,
    file_path: Mutex<Option<PathBuf>>,
}

#[repr(C)]
struct ClassFactoryObject {
    vtbl: *const ClassFactoryVtbl,
    ref_count: AtomicU32,
}

static TP_VTBL: ThumbnailProviderVtbl = ThumbnailProviderVtbl {
    query_interface: tp_query_interface,
    add_ref: tp_add_ref,
    release: tp_release,
    get_thumbnail: tp_get_thumbnail,
};

static IWF_VTBL: InitializeWithFileVtbl = InitializeWithFileVtbl {
    query_interface: iwf_query_interface,
    add_ref: iwf_add_ref,
    release: iwf_release,
    initialize: iwf_initialize,
};

static CF_VTBL: ClassFactoryVtbl = ClassFactoryVtbl {
    query_interface: cf_query_interface,
    add_ref: cf_add_ref,
    release: cf_release,
    create_instance: cf_create_instance,
    lock_server: cf_lock_server,
};

impl ThumbHandlerObject {
    fn new() -> *mut Self {
        DLL_LOCK_COUNT.fetch_add(1, Ordering::SeqCst);
        Box::into_raw(Box::new(Self {
            tp_vtbl: &TP_VTBL,
            iwf_vtbl: &IWF_VTBL,
            ref_count: AtomicU32::new(1),
            file_path: Mutex::new(None),
        }))
    }

    unsafe fn from_tp(this: *mut c_void) -> *mut Self {
        this as *mut Self
    }

    unsafe fn from_iwf(this: *mut c_void) -> *mut Self {
        let offset = std::mem::offset_of!(Self, iwf_vtbl);
        unsafe { (this as *mut u8).sub(offset) as *mut Self }
    }

    unsafe fn query_interface(obj: *mut Self, riid: *const Guid, ppv: *mut *mut c_void) -> HResult {
        if ppv.is_null() {
            return E_POINTER;
        }
        unsafe { *ppv = std::ptr::null_mut() };
        if riid.is_null() {
            return E_NOINTERFACE;
        }
        let iid = unsafe { *riid };
        if iid == IID_IUNKNOWN || iid == IID_ITHUMBNAIL_PROVIDER {
            unsafe {
                (*obj).ref_count.fetch_add(1, Ordering::Relaxed);
                *ppv = obj as *mut c_void;
            }
            S_OK
        } else if iid == IID_IINITIALIZE_WITH_FILE {
            unsafe {
                (*obj).ref_count.fetch_add(1, Ordering::Relaxed);
                *ppv = std::ptr::addr_of_mut!((*obj).iwf_vtbl) as *mut c_void;
            }
            S_OK
        } else {
            E_NOINTERFACE
        }
    }

    unsafe fn add_ref(obj: *mut Self) -> u32 {
        unsafe { (*obj).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
    }

    unsafe fn release(obj: *mut Self) -> u32 {
        let prev = unsafe { (*obj).ref_count.fetch_sub(1, Ordering::Release) };
        if prev == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            unsafe { drop(Box::from_raw(obj)) };
            DLL_LOCK_COUNT.fetch_sub(1, Ordering::SeqCst);
            0
        } else {
            prev - 1
        }
    }
}

unsafe extern "system" fn tp_query_interface(
    this: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> HResult {
    unsafe { ThumbHandlerObject::query_interface(ThumbHandlerObject::from_tp(this), riid, ppv) }
}

unsafe extern "system" fn tp_add_ref(this: *mut c_void) -> u32 {
    unsafe { ThumbHandlerObject::add_ref(ThumbHandlerObject::from_tp(this)) }
}

unsafe extern "system" fn tp_release(this: *mut c_void) -> u32 {
    unsafe { ThumbHandlerObject::release(ThumbHandlerObject::from_tp(this)) }
}

unsafe extern "system" fn iwf_query_interface(
    this: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> HResult {
    unsafe { ThumbHandlerObject::query_interface(ThumbHandlerObject::from_iwf(this), riid, ppv) }
}

unsafe extern "system" fn iwf_add_ref(this: *mut c_void) -> u32 {
    unsafe { ThumbHandlerObject::add_ref(ThumbHandlerObject::from_iwf(this)) }
}

unsafe extern "system" fn iwf_release(this: *mut c_void) -> u32 {
    unsafe { ThumbHandlerObject::release(ThumbHandlerObject::from_iwf(this)) }
}

unsafe extern "system" fn iwf_initialize(
    this: *mut c_void,
    psz_file_path: *const u16,
    _grf_mode: u32,
) -> HResult {
    if psz_file_path.is_null() {
        return E_POINTER;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        let obj = unsafe { ThumbHandlerObject::from_iwf(this) };
        let mut len = 0usize;
        unsafe {
            while *psz_file_path.add(len) != 0 {
                len += 1;
            }
        }
        let slice = unsafe { std::slice::from_raw_parts(psz_file_path, len) };
        let path_str = String::from_utf16_lossy(slice);
        let mut guard = match unsafe { (*obj).file_path.lock() } {
            Ok(g) => g,
            Err(_) => return E_UNEXPECTED,
        };
        if guard.is_some() {
            return HRESULT_ALREADY_INITIALIZED;
        }
        *guard = Some(PathBuf::from(path_str));
        S_OK
    }));
    res.unwrap_or(E_UNEXPECTED)
}

unsafe extern "system" fn tp_get_thumbnail(
    this: *mut c_void,
    cx: u32,
    phbmp: *mut HBITMAP,
    pdw_alpha: *mut i32,
) -> HResult {
    if phbmp.is_null() || pdw_alpha.is_null() {
        return E_POINTER;
    }
    unsafe {
        *phbmp = std::ptr::null_mut();
        *pdw_alpha = WTSAT_RGB;
    }

    let res = catch_unwind(AssertUnwindSafe(|| {
        let obj = unsafe { ThumbHandlerObject::from_tp(this) };
        let path = match unsafe { (*obj).file_path.lock() } {
            Ok(g) => match g.clone() {
                Some(p) => p,
                None => return E_UNEXPECTED,
            },
            Err(_) => return E_UNEXPECTED,
        };

        let max_edge = cx.clamp(16, 1024);
        let Some(img) = load_thumbnail_image(&path, max_edge) else {
            return E_FAIL;
        };
        let Some(hbmp) = dynamic_image_to_hbitmap(&img, max_edge) else {
            return E_FAIL;
        };
        unsafe {
            *phbmp = hbmp;
            *pdw_alpha = WTSAT_RGB;
        }
        S_OK
    }));
    res.unwrap_or(E_FAIL)
}

// === IClassFactory ===

unsafe extern "system" fn cf_query_interface(
    this: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> HResult {
    if ppv.is_null() {
        return E_POINTER;
    }
    unsafe { *ppv = std::ptr::null_mut() };
    if riid.is_null() {
        return E_NOINTERFACE;
    }
    let iid = unsafe { *riid };
    if iid == IID_IUNKNOWN || iid == IID_ICLASS_FACTORY {
        let cf = this as *mut ClassFactoryObject;
        unsafe {
            (*cf).ref_count.fetch_add(1, Ordering::Relaxed);
            *ppv = this;
        }
        S_OK
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn cf_add_ref(this: *mut c_void) -> u32 {
    let cf = this as *mut ClassFactoryObject;
    unsafe { (*cf).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn cf_release(this: *mut c_void) -> u32 {
    let cf = this as *mut ClassFactoryObject;
    let prev = unsafe { (*cf).ref_count.fetch_sub(1, Ordering::Release) };
    if prev == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(cf)) };
        DLL_LOCK_COUNT.fetch_sub(1, Ordering::SeqCst);
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn cf_create_instance(
    _this: *mut c_void,
    p_unk_outer: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> HResult {
    if ppv.is_null() {
        return E_POINTER;
    }
    unsafe { *ppv = std::ptr::null_mut() };
    if !p_unk_outer.is_null() {
        return CLASS_E_NOAGGREGATION;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        let obj = ThumbHandlerObject::new();
        let hr = unsafe { ThumbHandlerObject::query_interface(obj, riid, ppv) };
        unsafe { ThumbHandlerObject::release(obj) };
        hr
    }));
    res.unwrap_or(E_FAIL)
}

unsafe extern "system" fn cf_lock_server(_this: *mut c_void, f_lock: i32) -> HResult {
    if f_lock != 0 {
        DLL_LOCK_COUNT.fetch_add(1, Ordering::SeqCst);
    } else {
        DLL_LOCK_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
    S_OK
}

// === DLL Exports ===

#[unsafe(no_mangle)]
pub extern "system" fn DllGetClassObject(
    rclsid: *const Guid,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> HResult {
    if ppv.is_null() {
        return E_POINTER;
    }
    unsafe { *ppv = std::ptr::null_mut() };
    if rclsid.is_null() || riid.is_null() {
        return E_NOINTERFACE;
    }
    if unsafe { *rclsid } != CLSID_LIPI_THUMB_PROVIDER {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        DLL_LOCK_COUNT.fetch_add(1, Ordering::SeqCst);
        let cf = Box::into_raw(Box::new(ClassFactoryObject {
            vtbl: &CF_VTBL,
            ref_count: AtomicU32::new(1),
        }));
        let hr = unsafe { cf_query_interface(cf as *mut c_void, riid, ppv) };
        unsafe { cf_release(cf as *mut c_void) };
        hr
    }));
    res.unwrap_or(E_FAIL)
}

#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HResult {
    if DLL_LOCK_COUNT.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

// === Thumbnail lookup & decoding ===

fn data_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "Lipi", "Lipi-Gallery")
        .map(|p| p.data_local_dir().to_path_buf())
}

fn find_tool(name: &str) -> Option<PathBuf> {
    if let Some(dir) = data_dir() {
        let p = dir.join("codecs").join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn configure_hidden(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
}

fn load_cached_from_db(path: &Path) -> Option<DynamicImage> {
    let db_path = data_dir()?.join("lipi_gallery.db");
    if !db_path.is_file() {
        return None;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(&db_path, flags).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(250));
    let path_str = path.to_string_lossy().to_string();
    let blob: Option<Vec<u8>> = conn
        .query_row(
            "SELECT t.jpeg_bytes FROM thumbnails t
             JOIN files f ON f.id = t.file_id
             WHERE f.path = ?1 COLLATE NOCASE
             LIMIT 1",
            [&path_str],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let bytes = blob?;
    image::load_from_memory(&bytes).ok()
}

fn is_heif_family(ext: &str) -> bool {
    matches!(
        ext,
        "heic" | "heif" | "heics" | "heifs" | "hif" | "avif" | "avifs"
    )
}

fn is_video(ext: &str) -> bool {
    matches!(
        ext,
        "mp4" | "m4v" | "mov" | "mkv" | "avi" | "webm" | "wmv" | "flv" | "f4v" | "3gp" | "3g2"
            | "mpg" | "mpeg" | "mpe" | "ts" | "mts" | "m2ts" | "vob" | "ogv" | "asf"
    )
}

fn find_heic_thumb_stream(ffprobe: &Path, path: &Path) -> Option<usize> {
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_streams",
        "-show_stream_groups",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    configure_hidden(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let mut tile_members = HashSet::<usize>::new();
    if let Some(groups) = val.get("stream_groups").and_then(|v| v.as_array()) {
        for g in groups {
            let gtype = g
                .get("type")
                .or_else(|| g.get("group_type"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if gtype.eq_ignore_ascii_case("Tile Grid")
                && let Some(comps) = g.get("components").and_then(|v| v.as_array())
            {
                for comp in comps {
                    if let Some(subs) = comp.get("subcomponents").and_then(|v| v.as_array()) {
                        for sc in subs {
                            if let Some(idx) = sc.get("stream_index").and_then(|v| v.as_u64()) {
                                tile_members.insert(idx as usize);
                            }
                        }
                    }
                }
            }
        }
    }
    if tile_members.is_empty() {
        return None;
    }
    let streams = val.get("streams")?.as_array()?;
    for s in streams {
        let idx = s.get("index").and_then(|v| v.as_u64())? as usize;
        if tile_members.contains(&idx) {
            continue;
        }
        let ctype = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
        if ctype != "video" {
            continue;
        }
        let dep = s
            .get("disposition")
            .and_then(|d| d.get("dependent"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let sw = s.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
        let sh = s.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
        if dep == 0 && sw >= 64 && sh >= 64 && sw <= 640 && sh <= 640 {
            return Some(idx);
        }
    }
    None
}

fn ffmpeg_thumb(path: &Path, ext: &str, max_edge: u32) -> Option<DynamicImage> {
    let ffmpeg = find_tool("ffmpeg.exe")?;
    let run = |seek: Option<&str>, map_idx: Option<usize>, use_vf: bool| -> Option<DynamicImage> {
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-hide_banner", "-v", "error"]);
        if let Some(ss) = seek {
            cmd.args(["-ss", ss]);
        }
        cmd.arg("-i").arg(path);
        if let Some(idx) = map_idx {
            cmd.args(["-map", &format!("0:{idx}")]);
        }
        cmd.args(["-frames:v", "1"]);
        if use_vf {
            let vf = format!(
                "scale='if(gt(iw,ih),min({max_edge},iw),-2)':'if(gt(iw,ih),-2,min({max_edge},ih))'"
            );
            cmd.args(["-vf", &vf]);
        }
        cmd.args(["-f", "image2pipe", "-vcodec", "mjpeg", "-q:v", "3", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        configure_hidden(&mut cmd);
        let out = cmd.output().ok()?;
        if !out.status.success() || out.stdout.is_empty() {
            return None;
        }
        image::load_from_memory(&out.stdout).ok()
    };

    if is_heif_family(ext) {
        if let Some(fp) = find_tool("ffprobe.exe")
            && let Some(tidx) = find_heic_thumb_stream(&fp, path)
            && let Some(img) = run(None, Some(tidx), false)
        {
            return Some(img);
        }
        // Fallback: decode primary Tile Grid without `-vf`!
        return run(None, None, false);
    }

    if is_video(ext) {
        return run(Some("1.0"), None, true).or_else(|| run(None, None, true));
    }

    run(None, None, true).or_else(|| run(None, None, false))
}

fn load_thumbnail_image(path: &Path, max_edge: u32) -> Option<DynamicImage> {
    if !path.is_file() {
        return None;
    }

    // 1. Fast SQLite index cache hit (<1 ms!).
    if let Some(img) = load_cached_from_db(path) {
        return Some(img);
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // 2. Pure-Rust standard image fast path.
    if !is_heif_family(&ext)
        && !is_video(&ext)
        && !matches!(ext.as_str(), "dng" | "raw" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "srw" | "pef" | "jxl")
        && let Ok(reader) = ImageReader::open(path)
        && let Ok(guessed) = reader.with_guessed_format()
        && let Ok(img) = guessed.decode()
    {
        return Some(img);
    }

    // 3. FFmpeg fallback (HEIC/HEIF/AVIF/RAW/videos).
    ffmpeg_thumb(path, &ext, max_edge)
}

fn dynamic_image_to_hbitmap(img: &DynamicImage, max_edge: u32) -> Option<HBITMAP> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let resized = if w > max_edge || h > max_edge {
        img.resize(max_edge, max_edge, FilterType::Triangle)
    } else {
        img.clone()
    };
    let rgba = resized.to_rgba8();
    let (rw, rh) = rgba.dimensions();
    if rw == 0 || rh == 0 {
        return None;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: rw as i32,
            biHeight: -(rh as i32), // Top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [unsafe { std::mem::zeroed() }],
    };

    let mut bits: *mut c_void = std::ptr::null_mut();
    let hbmp = unsafe {
        CreateDIBSection(
            std::ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if hbmp.is_null() || bits.is_null() {
        return None;
    }

    let src = rgba.as_raw();
    let dst_len = (rw as usize) * (rh as usize) * 4;
    let dst = unsafe { std::slice::from_raw_parts_mut(bits as *mut u8, dst_len) };

    // Convert RGBA -> BGRA opaque (alpha = 255 for WTSAT_RGB).
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = 255;
    }

    Some(hbmp)
}
