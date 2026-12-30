use crate::config::{self, THUMB_JPEG_QUALITY, THUMB_MAX_EDGE};
use crate::models::{CodecStatus, MediaMeta, MediaType};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, GenericImageView, ImageReader, RgbaImage};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn configure_hidden_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdin(Stdio::null());
}

#[derive(Debug, Clone)]
pub struct CodecLocator {
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
    pub status: CodecStatus,
}

static CODEC_CACHE: OnceLock<CodecLocator> = OnceLock::new();

pub fn codecs() -> &'static CodecLocator {
    CODEC_CACHE.get_or_init(discover_codecs)
}

fn find_exe(name: &str) -> Option<PathBuf> {
    for dir in config::codec_search_dirs() {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn run_capture_stdout(exe: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::null());
    configure_hidden_command(&mut cmd);
    let out = cmd.output().ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        None
    }
}

pub fn discover_codecs() -> CodecLocator {
    let ffmpeg = find_exe(if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    });
    let ffprobe = find_exe(if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    });

    let mut status = CodecStatus {
        ffmpeg_path: ffmpeg.as_ref().map(|p| p.to_string_lossy().to_string()),
        ffprobe_path: ffprobe.as_ref().map(|p| p.to_string_lossy().to_string()),
        ..Default::default()
    };

    if let Some(ref ff) = ffmpeg {
        if let Some(ver) = run_capture_stdout(ff, &["-version"]) {
            status.ffmpeg_version = ver.lines().next().map(|s| s.to_string());
        }
        if let Some(dec) = run_capture_stdout(ff, &["-hide_banner", "-decoders"]) {
            status.hevc_decoder = dec.contains(" hevc ") || dec.contains("hevc");
            status.av1_decoder = dec.contains("libdav1d") || dec.contains("libaom-av1") || dec.contains(" av1 ");
        }
        if let Some(demux) = run_capture_stdout(ff, &["-hide_banner", "-demuxers"]) {
            status.heic_supported =
                status.hevc_decoder && (demux.contains("mov,mp4,m4a,3gp,3g2,mj2") || demux.contains("heif"));
        }
    }

    CodecLocator {
        ffmpeg,
        ffprobe,
        status,
    }
}

pub struct GeneratedThumb {
    pub jpeg_bytes: Vec<u8>,
    pub color_image: egui::ColorImage,
    pub thumb_w: u32,
    pub thumb_h: u32,
    pub orig_w: u32,
    pub orig_h: u32,
    pub duration_ms: u64,
    pub date_taken_secs: i64,
    pub orientation: u8,
    pub camera_model: Option<String>,
}

pub enum DecodedFullMedia {
    Static(egui::ColorImage),
    Animated(Vec<(egui::ColorImage, Duration)>),
}

#[derive(Debug, Default)]
struct ExifInfo {
    orientation: u8,
    date_taken_secs: i64,
    date_taken_str: Option<String>,
    camera_make: Option<String>,
    camera_model: Option<String>,
    lens_model: Option<String>,
    exposure_time: Option<String>,
    f_number: Option<String>,
    iso: Option<String>,
    focal_length: Option<String>,
    color_space: Option<String>,
}

fn read_exif_info(path: &Path) -> ExifInfo {
    let mut info = ExifInfo {
        orientation: 1,
        ..Default::default()
    };
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return info,
    };
    let mut reader = BufReader::new(file);
    let exif = match exif::Reader::new().read_from_container(&mut reader) {
        Ok(e) => e,
        Err(_) => return info,
    };

    if let Some(f) = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        && let Some(v) = f.value.get_uint(0)
        && (1..=8).contains(&v)
    {
        info.orientation = v as u8;
    }

    let dt_field = exif
        .get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)
        .or_else(|| exif.get_field(exif::Tag::DateTimeDigitized, exif::In::PRIMARY))
        .or_else(|| exif.get_field(exif::Tag::DateTime, exif::In::PRIMARY));
    if let Some(f) = dt_field {
        let s = f.display_value().to_string();
        let cleaned = s.trim_matches('"').trim().to_string();
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(&cleaned, "%Y-%m-%d %H:%M:%S")
            .or_else(|_| chrono::NaiveDateTime::parse_from_str(&cleaned, "%Y:%m:%d %H:%M:%S"))
        {
            info.date_taken_secs = naive
                .and_local_timezone(chrono::Local)
                .single()
                .map(|dt| dt.timestamp())
                .unwrap_or_else(|| naive.and_utc().timestamp());
        }
        info.date_taken_str = Some(cleaned);
    }

    let clean_str = |tag| -> Option<String> {
        exif.get_field(tag, exif::In::PRIMARY).map(|f| {
            f.display_value()
                .with_unit(&exif)
                .to_string()
                .trim_matches('"')
                .trim()
                .to_string()
        })
    };

    info.camera_make = clean_str(exif::Tag::Make).filter(|s| !s.is_empty());
    info.camera_model = clean_str(exif::Tag::Model).filter(|s| !s.is_empty());
    info.lens_model = clean_str(exif::Tag::LensModel).filter(|s| !s.is_empty());
    info.exposure_time = clean_str(exif::Tag::ExposureTime).filter(|s| !s.is_empty());
    info.f_number = clean_str(exif::Tag::FNumber).filter(|s| !s.is_empty());
    info.iso = clean_str(exif::Tag::PhotographicSensitivity).filter(|s| !s.is_empty());
    info.focal_length = clean_str(exif::Tag::FocalLength).filter(|s| !s.is_empty());
    info.color_space = clean_str(exif::Tag::ColorSpace).filter(|s| !s.is_empty());

    info
}

pub fn apply_orientation(img: DynamicImage, orientation: u8) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn is_ffmpeg_preferred_image_ext(ext: &str) -> bool {
    matches!(
        ext,
        "heic"
            | "heif"
            | "heics"
            | "heifs"
            | "hif"
            | "avif"
            | "avifs"
            | "jxl"
            | "dng"
            | "raw"
            | "cr2"
            | "cr3"
            | "nef"
            | "arw"
            | "orf"
            | "rw2"
            | "raf"
            | "srw"
            | "pef"
    )
}

fn is_heif_family_ext(ext: &str) -> bool {
    matches!(
        ext,
        "heic" | "heif" | "heics" | "heifs" | "hif" | "avif" | "avifs"
    )
}

fn dynamic_to_color_image(img: DynamicImage) -> egui::ColorImage {
    let rgba = img.to_rgba8();
    let w = rgba.width() as usize;
    let h = rgba.height() as usize;
    egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw())
}

pub fn decode_jpeg_to_color_image(jpeg_bytes: &[u8]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(jpeg_bytes).ok()?;
    Some(dynamic_to_color_image(img))
}

fn encode_thumb_jpeg(img: &DynamicImage, max_edge: u32) -> Result<(Vec<u8>, DynamicImage), String> {
    let (w, h) = img.dimensions();
    let thumb = if w > max_edge || h > max_edge {
        img.resize(max_edge, max_edge, FilterType::Triangle)
    } else {
        img.clone()
    };
    let rgb = thumb.to_rgb8();
    let mut buf = Vec::with_capacity(12 * 1024);
    let mut encoder = JpegEncoder::new_with_quality(&mut buf, THUMB_JPEG_QUALITY);
    encoder
        .encode_image(&rgb)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok((buf, thumb))
}

fn ffmpeg_extract_image_bytes(
    path: &Path,
    seek_secs: Option<f64>,
    max_edge: u32,
    use_png: bool,
    stream_map: Option<usize>,
    allow_vf_scale: bool,
) -> Result<Vec<u8>, String> {
    let ff = codecs()
        .ffmpeg
        .as_ref()
        .ok_or_else(|| "FFmpeg not found".to_string())?;

    let run_once = |with_vf: bool| -> Result<Vec<u8>, String> {
        let mut cmd = Command::new(ff);
        cmd.args(["-hide_banner", "-v", "error"]);
        if let Some(ss) = seek_secs
            && ss > 0.01
        {
            cmd.args(["-ss", &format!("{ss:.3}")]);
        }
        cmd.arg("-i").arg(path);
        if let Some(idx) = stream_map {
            cmd.args(["-map", &format!("0:{idx}")]);
        }
        cmd.args(["-frames:v", "1"]);

        if with_vf && max_edge > 0 {
            let vf = format!(
                "scale='if(gt(iw,ih),min({max_edge},iw),-2)':'if(gt(iw,ih),-2,min({max_edge},ih))'"
            );
            cmd.args(["-vf", &vf]);
        }

        if use_png {
            cmd.args(["-f", "image2pipe", "-vcodec", "png", "-compression_level", "1", "-"]);
        } else {
            cmd.args(["-f", "image2pipe", "-vcodec", "mjpeg", "-q:v", "3", "-"]);
        }

        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        configure_hidden_command(&mut cmd);

        let output = cmd.output().map_err(|e| format!("FFmpeg spawn failed: {e}"))?;
        if !output.status.success() || output.stdout.is_empty() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("FFmpeg decode failed: {}", err.trim()));
        }
        Ok(output.stdout)
    };

    if allow_vf_scale && max_edge > 0 {
        match run_once(true) {
            Ok(bytes) => Ok(bytes),
            // Multi-tile HEIF/HEIC and similar containers use an internal complex filtergraph
            // in FFmpeg, which rejects simple `-vf`; retry cleanly without `-vf` and scale in Rust.
            Err(_) => run_once(false),
        }
    } else {
        run_once(false)
    }
}

#[derive(Debug, Default)]
pub struct ProbeInfo {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub fps: Option<f32>,
    pub bitrate_bps: Option<u64>,
    pub has_audio: bool,
    pub rotation: i32,
    pub thumb_stream_index: Option<usize>,
    pub date_taken_secs: i64,
    pub date_taken_str: Option<String>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
}

fn parse_fps(raw: &str) -> Option<f32> {
    if let Some((num_s, den_s)) = raw.split_once('/') {
        let n: f32 = num_s.parse().ok()?;
        let d: f32 = den_s.parse().ok()?;
        if d > 0.0 && n > 0.0 {
            return Some(n / d);
        }
    }
    raw.parse::<f32>().ok().filter(|&v| v > 0.0)
}

fn parse_iso_timestamp(s: &str) -> i64 {
    let trimmed = s.trim();
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return dt.timestamp();
    }
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y:%m:%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, fmt) {
            return naive
                .and_local_timezone(chrono::Local)
                .single()
                .map(|dt| dt.timestamp())
                .unwrap_or_else(|| naive.and_utc().timestamp());
        }
    }
    0
}

pub fn ffprobe_media(path: &Path) -> Option<ProbeInfo> {
    let fp = codecs().ffprobe.as_ref()?;
    let mut cmd = Command::new(fp);
    cmd.args([
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-show_stream_groups",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    configure_hidden_command(&mut cmd);

    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    Some(parse_ffprobe_json(&val))
}

/// Parse ffprobe JSON including FFmpeg 7+/8+/9+ multi-tile HEIC/HEIF `Tile Grid` stream groups.
pub(crate) fn parse_ffprobe_json(val: &serde_json::Value) -> ProbeInfo {
    let mut info = ProbeInfo::default();
    let mut tile_member_indices = std::collections::HashSet::<usize>::new();

    // First inspect `stream_groups` so we capture stitched HEIC/HEIF Tile Grid dimensions,
    // rotation, and member tile indices (so we don't mistake one 512x512 tile for a thumbnail!).
    if let Some(groups) = val.get("stream_groups").and_then(|v| v.as_array()) {
        for g in groups {
            let gtype = g
                .get("type")
                .or_else(|| g.get("group_type"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if gtype.eq_ignore_ascii_case("Tile Grid") {
                if let Some(comps) = g.get("components").and_then(|v| v.as_array()) {
                    for comp in comps {
                        if info.width == 0 {
                            let gw = comp
                                .get("width")
                                .or_else(|| comp.get("coded_width"))
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0) as u32;
                            let gh = comp
                                .get("height")
                                .or_else(|| comp.get("coded_height"))
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0) as u32;
                            if gw > 0 && gh > 0 {
                                info.width = gw;
                                info.height = gh;
                            }
                        }
                        if let Some(subs) = comp.get("subcomponents").and_then(|v| v.as_array()) {
                            for sc in subs {
                                if let Some(idx) = sc.get("stream_index").and_then(|v| v.as_u64()) {
                                    tile_member_indices.insert(idx as usize);
                                }
                            }
                        }
                    }
                }
                if info.width == 0 {
                    let gw = g
                        .get("width")
                        .or_else(|| g.get("coded_width"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32;
                    let gh = g
                        .get("height")
                        .or_else(|| g.get("coded_height"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32;
                    if gw > 0 && gh > 0 {
                        info.width = gw;
                        info.height = gh;
                    }
                }
                if let Some(side_data) = g.get("side_data_list").and_then(|v| v.as_array()) {
                    for sd in side_data {
                        if let Some(rot) = sd.get("rotation").and_then(|v| v.as_i64()) {
                            info.rotation = rot as i32;
                        }
                    }
                }
            }
        }
    }

    if let Some(streams) = val.get("streams").and_then(|v| v.as_array()) {
        for s in streams {
            let s_idx = s.get("index").and_then(|v| v.as_u64()).map(|n| n as usize);
            let ctype = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
            if ctype == "video" {
                let sw = s.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let sh = s.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let disp = s.get("disposition");
                let attached_pic = disp
                    .and_then(|d| d.get("attached_pic"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                let dependent = disp
                    .and_then(|d| d.get("dependent"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);

                // Detect fast embedded thumbnail stream inside HEIC/HEIF containers (e.g., iPhone 320x240 stream).
                if let Some(idx) = s_idx
                    && !tile_member_indices.is_empty()
                    && !tile_member_indices.contains(&idx)
                    && dependent == 0
                    && sw >= 64
                    && sh >= 64
                    && sw <= 640
                    && sh <= 640
                    && info.thumb_stream_index.is_none()
                {
                    info.thumb_stream_index = Some(idx);
                }

                if info.video_codec.is_none()
                    && !(attached_pic == 1 && streams.len() > 1)
                {
                    if info.width == 0 {
                        info.width = sw;
                        info.height = sh;
                    }
                    info.video_codec = s
                        .get("codec_name")
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    if let Some(rfr) = s
                        .get("avg_frame_rate")
                        .and_then(|v| v.as_str())
                        .filter(|r| *r != "0/0")
                        .or_else(|| s.get("r_frame_rate").and_then(|v| v.as_str()))
                    {
                        info.fps = parse_fps(rfr);
                    }
                    if let Some(dur_s) = s.get("duration").and_then(|v| v.as_str())
                        && let Ok(d) = dur_s.parse::<f64>()
                        && d > 0.0
                    {
                        info.duration_ms = (d * 1000.0) as u64;
                    }
                    if info.rotation == 0
                        && let Some(side_data) = s.get("side_data_list").and_then(|v| v.as_array())
                    {
                        for sd in side_data {
                            if let Some(rot) = sd.get("rotation").and_then(|v| v.as_i64()) {
                                info.rotation = rot as i32;
                            }
                        }
                    }
                    if info.rotation == 0
                        && let Some(rot_s) = s
                            .get("tags")
                            .and_then(|t| t.get("rotate"))
                            .and_then(|v| v.as_str())
                        && let Ok(r) = rot_s.parse::<i32>()
                    {
                        info.rotation = r;
                    }
                }
            } else if ctype == "audio" && !info.has_audio {
                info.has_audio = true;
                info.audio_codec = s
                    .get("codec_name")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
        }
    }

    if let Some(fmt) = val.get("format") {
        if info.duration_ms == 0
            && let Some(dur_s) = fmt.get("duration").and_then(|v| v.as_str())
            && let Ok(d) = dur_s.parse::<f64>()
            && d > 0.0
        {
            info.duration_ms = (d * 1000.0) as u64;
        }
        if let Some(br_s) = fmt.get("bit_rate").and_then(|v| v.as_str()) {
            info.bitrate_bps = br_s.parse::<u64>().ok();
        }
        if let Some(tags) = fmt.get("tags") {
            if let Some(ct) = tags
                .get("creation_time")
                .or_else(|| tags.get("com.apple.quicktime.creationdate"))
                .and_then(|v| v.as_str())
            {
                let ts = parse_iso_timestamp(ct);
                if ts > 0 {
                    info.date_taken_secs = ts;
                }
                info.date_taken_str = Some(ct.to_string());
            }
            info.camera_make = tags
                .get("com.apple.quicktime.make")
                .or_else(|| tags.get("make"))
                .and_then(|v| v.as_str())
                .map(String::from);
            info.camera_model = tags
                .get("com.apple.quicktime.model")
                .or_else(|| tags.get("model"))
                .and_then(|v| v.as_str())
                .map(String::from);
        }
    }

    // Account for 90°/270° rotated phone videos/images in reported dimensions.
    if info.rotation.abs() == 90 || info.rotation.abs() == 270 {
        std::mem::swap(&mut info.width, &mut info.height);
    }

    info
}

pub fn generate_thumbnail(
    path: &Path,
    media_type: MediaType,
    ext: &str,
) -> Result<GeneratedThumb, String> {
    let ext_lower = ext.to_ascii_lowercase();

    match media_type {
        MediaType::Video => {
            let probe = ffprobe_media(path).unwrap_or_default();
            let duration_secs = probe.duration_ms as f64 / 1000.0;
            let seek = if duration_secs > 4.0 {
                (duration_secs * 0.12).min(2.5)
            } else if duration_secs > 0.5 {
                duration_secs * 0.25
            } else {
                0.0
            };

            let raw_bytes = ffmpeg_extract_image_bytes(path, Some(seek), THUMB_MAX_EDGE, false, None, true)
                .or_else(|_| ffmpeg_extract_image_bytes(path, None, THUMB_MAX_EDGE, false, None, true))?;
            let img = image::load_from_memory(&raw_bytes)
                .map_err(|e| format!("Decode video thumb failed: {e}"))?;
            let (jpeg_bytes, thumb_img) = encode_thumb_jpeg(&img, THUMB_MAX_EDGE)?;
            let (tw, th) = thumb_img.dimensions();
            let (orig_w, orig_h) = if probe.width > 0 && probe.height > 0 {
                (probe.width, probe.height)
            } else {
                img.dimensions()
            };
            Ok(GeneratedThumb {
                jpeg_bytes,
                color_image: dynamic_to_color_image(thumb_img),
                thumb_w: tw,
                thumb_h: th,
                orig_w,
                orig_h,
                duration_ms: probe.duration_ms,
                date_taken_secs: probe.date_taken_secs,
                orientation: 1,
                camera_model: probe.camera_model,
            })
        }
        MediaType::Image => {
            let exif = read_exif_info(path);

            // Try pure-Rust fast path first for standard formats.
            if !is_ffmpeg_preferred_image_ext(&ext_lower)
                && let Ok(reader) = ImageReader::open(path)
                && let Ok(guessed) = reader.with_guessed_format()
                && let Ok(decoded) = guessed.decode()
            {
                let oriented = apply_orientation(decoded, exif.orientation);
                let (orig_w, orig_h) = oriented.dimensions();
                let (jpeg_bytes, thumb_img) = encode_thumb_jpeg(&oriented, THUMB_MAX_EDGE)?;
                let (tw, th) = thumb_img.dimensions();
                return Ok(GeneratedThumb {
                    jpeg_bytes,
                    color_image: dynamic_to_color_image(thumb_img),
                    thumb_w: tw,
                    thumb_h: th,
                    orig_w,
                    orig_h,
                    duration_ms: 0,
                    date_taken_secs: exif.date_taken_secs,
                    orientation: exif.orientation,
                    camera_model: exif.camera_model,
                });
            }

            // FFmpeg path for HEIC/HEIF/AVIF/RAW/JXL and fallback images.
            // For multi-tile HEIC/HEIF containers, prefer embedded thumbnail stream (~30ms)
            // and never pass `-vf` to the stitched Tile Grid filtergraph.
            let probe = ffprobe_media(path);
            let is_heif = is_heif_family_ext(&ext_lower);
            let raw_bytes = if is_heif
                && let Some(tidx) = probe.as_ref().and_then(|p| p.thumb_stream_index)
            {
                ffmpeg_extract_image_bytes(path, None, THUMB_MAX_EDGE, false, Some(tidx), false)
                    .or_else(|_| {
                        ffmpeg_extract_image_bytes(path, None, THUMB_MAX_EDGE, false, None, false)
                    })?
            } else {
                ffmpeg_extract_image_bytes(
                    path,
                    None,
                    THUMB_MAX_EDGE,
                    false,
                    None,
                    !is_heif,
                )?
            };
            let img = image::load_from_memory(&raw_bytes)
                .map_err(|e| format!("Decode image thumb failed: {e}"))?;
            let (jpeg_bytes, thumb_img) = encode_thumb_jpeg(&img, THUMB_MAX_EDGE)?;
            let (tw, th) = thumb_img.dimensions();
            let (orig_w, orig_h) = probe
                .as_ref()
                .filter(|p| p.width > 0 && p.height > 0)
                .map(|p| (p.width, p.height))
                .unwrap_or_else(|| img.dimensions());
            let date_taken_secs = if exif.date_taken_secs > 0 {
                exif.date_taken_secs
            } else {
                probe.as_ref().map(|p| p.date_taken_secs).unwrap_or(0)
            };
            let camera_model = exif
                .camera_model
                .or_else(|| probe.and_then(|p| p.camera_model));

            Ok(GeneratedThumb {
                jpeg_bytes,
                color_image: dynamic_to_color_image(thumb_img),
                thumb_w: tw,
                thumb_h: th,
                orig_w,
                orig_h,
                duration_ms: 0,
                date_taken_secs,
                orientation: exif.orientation,
                camera_model,
            })
        }
    }
}

pub fn decode_full_image(path: &Path, ext: &str, max_edge: u32) -> Result<DecodedFullMedia, String> {
    let ext_lower = ext.to_ascii_lowercase();

    // Animated GIF fast path.
    if ext_lower == "gif"
        && let Ok(file) = std::fs::File::open(path)
    {
        let reader = BufReader::new(file);
        if let Ok(decoder) = image::codecs::gif::GifDecoder::new(reader)
            && let Ok(raw_frames) = decoder.into_frames().take(240).collect::<Result<Vec<_>, _>>()
            && raw_frames.len() > 1
        {
            let frames: Vec<(egui::ColorImage, Duration)> = raw_frames
                .into_iter()
                .map(|f| {
                    let delay: Duration = f.delay().into();
                    let clamped_delay = if delay.as_millis() < 20 {
                        Duration::from_millis(80)
                    } else {
                        delay
                    };
                    let buf: RgbaImage = f.into_buffer();
                    let dyn_img = DynamicImage::ImageRgba8(buf);
                    let scaled = if dyn_img.width() > 1600 || dyn_img.height() > 1600 {
                        dyn_img.resize(1600, 1600, FilterType::Triangle)
                    } else {
                        dyn_img
                    };
                    (dynamic_to_color_image(scaled), clamped_delay)
                })
                .collect();
            return Ok(DecodedFullMedia::Animated(frames));
        }
    }

    // Standard pure-Rust image decode.
    if !is_ffmpeg_preferred_image_ext(&ext_lower) {
        let exif = read_exif_info(path);
        if let Ok(reader) = ImageReader::open(path)
            && let Ok(guessed) = reader.with_guessed_format()
            && let Ok(decoded) = guessed.decode()
        {
            let oriented = apply_orientation(decoded, exif.orientation);
            let (w, h) = oriented.dimensions();
            let capped = if w > max_edge || h > max_edge {
                oriented.resize(max_edge, max_edge, FilterType::CatmullRom)
            } else {
                oriented
            };
            return Ok(DecodedFullMedia::Static(dynamic_to_color_image(capped)));
        }
    }

    // FFmpeg decode for HEIC/HEIF/AVIF/RAW/JXL and fallback.
    // Skip `-vf` for HEIC/HEIF/AVIF so FFmpeg's internal Tile Grid complex filtergraph succeeds,
    // then resize in pure Rust if larger than `max_edge`.
    let is_heif = is_heif_family_ext(&ext_lower);
    let bytes = ffmpeg_extract_image_bytes(path, None, max_edge, true, None, !is_heif)?;
    let img = image::load_from_memory(&bytes)
        .or_else(|_| image::load_from_memory_with_format(&bytes, image::ImageFormat::Png))
        .map_err(|e| format!("Failed to decode image: {e}"))?;
    let (w, h) = img.dimensions();
    let capped = if max_edge > 0 && (w > max_edge || h > max_edge) {
        img.resize(max_edge, max_edge, FilterType::CatmullRom)
    } else {
        img
    };
    Ok(DecodedFullMedia::Static(dynamic_to_color_image(capped)))
}

pub fn probe_full_metadata(path: &Path, media_type: MediaType) -> MediaMeta {
    let mut meta = MediaMeta::default();
    if media_type == MediaType::Image {
        let exif = read_exif_info(path);
        meta.camera_make = exif.camera_make;
        meta.camera_model = exif.camera_model;
        meta.lens_model = exif.lens_model;
        meta.date_taken = exif.date_taken_str;
        meta.exposure_time = exif.exposure_time;
        meta.f_number = exif.f_number;
        meta.iso = exif.iso;
        meta.focal_length = exif.focal_length;
        meta.orientation = Some(exif.orientation as u32);
        meta.color_space = exif.color_space;
    }

    if let Some(p) = ffprobe_media(path) {
        meta.width = p.width;
        meta.height = p.height;
        meta.duration_ms = p.duration_ms;
        meta.codec_name = p.video_codec;
        meta.audio_codec = p.audio_codec;
        meta.fps = p.fps;
        meta.bitrate_bps = p.bitrate_bps;
        if meta.date_taken.is_none() {
            meta.date_taken = p.date_taken_str;
        }
        if meta.camera_make.is_none() {
            meta.camera_make = p.camera_make;
        }
        if meta.camera_model.is_none() {
            meta.camera_model = p.camera_model;
        }
    }

    meta
}
