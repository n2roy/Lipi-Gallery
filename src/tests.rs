use crate::config::{self, ExclusionMatcher};
use crate::db::GalleryDb;
use crate::decoder;
use crate::models::{AppSettings, MediaType, ScannedFileEntry, ThumbState};
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lipi_gallery_test_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn exclusion_rules_skip_system_and_allow_user_media() {
    // First check pure defaults (no extra includes).
    let default_matcher = ExclusionMatcher::from_settings(&AppSettings::default());
    assert!(default_matcher.is_path_str_excluded(r"C:\Windows", true));
    assert!(default_matcher.is_path_str_excluded(r"C:\Windows\System32\foo.jpg", false));
    assert!(default_matcher.is_path_str_excluded(r"C:\Program Files\App\logo.png", false));
    assert!(default_matcher.is_path_str_excluded(r"C:\Program Files (x86)\Legacy\icon.bmp", false));

    // Now add an extra include nested under C:\Windows.
    let mut settings = AppSettings::default();
    settings
        .extra_include_folders
        .push(r"C:\Windows\Web\Wallpaper".to_string());
    let matcher = ExclusionMatcher::from_settings(&settings);

    // Sibling system paths and files directly inside C:\Windows remain strictly excluded!
    assert!(matcher.is_path_str_excluded(r"C:\Windows\System32", true));
    assert!(matcher.is_path_str_excluded(r"C:\Windows\System32\foo.jpg", false));
    assert!(matcher.is_path_str_excluded(r"C:\Windows\setup.jpg", false));
    assert!(matcher.is_path_str_excluded(r"C:\Program Files\App\logo.png", false));
    assert!(matcher.is_path_str_excluded(r"C:\Program Files (x86)\Legacy\icon.bmp", false));

    // Additional smart system/dev exclusions
    assert!(matcher.is_path_str_excluded(r"C:\ProgramData\cache.png", false));
    assert!(matcher.is_path_str_excluded(r"D:\$RECYCLE.BIN\S-1-5\deleted.jpg", false));
    assert!(matcher.is_path_str_excluded(r"E:\Projects\web\node_modules\pkg\img.png", false));
    assert!(matcher.is_path_str_excluded(r"C:\Users\alex\AppData\Local\Temp\shot.png", false));
    assert!(matcher.is_path_str_excluded(r"F:\code\app\target\debug\img.png", false));

    // Normal user media MUST pass
    assert!(!matcher.is_path_str_excluded(r"D:\Photos\2026\IMG_001.HEIC", false));
    assert!(!matcher.is_path_str_excluded(r"C:\Users\alex\Pictures\trip.jpg", false));
    assert!(!matcher.is_path_str_excluded(r"E:\Videos\clip.mp4", false));
    assert!(!matcher.is_path_str_excluded(r"F:\Camera\raw.dng", false));

    // Prefix boundary safety: C:\WindowsStuff must NOT match C:\Windows
    assert!(!matcher.is_path_str_excluded(r"C:\WindowsStuff\photo.jpg", false));

    // Extra include overrides excluded parent, and its ancestor directory is traversable!
    assert!(!matcher.is_path_str_excluded(r"C:\Windows", true));
    assert!(!matcher.is_path_str_excluded(r"C:\Windows\Web\Wallpaper", true));
    assert!(!matcher.is_path_str_excluded(r"C:\Windows\Web\Wallpaper\img0.jpg", false));
}

#[test]
fn extension_classification_covers_heic_and_video() {
    assert_eq!(
        config::classify_path(Path::new(r"D:\a\photo.HEIC")),
        Some((MediaType::Image, "heic".to_string()))
    );
    assert_eq!(
        config::classify_path(Path::new(r"D:\a\photo.heif")),
        Some((MediaType::Image, "heif".to_string()))
    );
    assert_eq!(
        config::classify_path(Path::new(r"D:\a\photo.avif")),
        Some((MediaType::Image, "avif".to_string()))
    );
    assert_eq!(
        config::classify_path(Path::new(r"D:\a\movie.MKV")),
        Some((MediaType::Video, "mkv".to_string()))
    );
    assert_eq!(
        config::classify_path(Path::new(r"D:\a\doc.pdf")),
        None
    );
}

#[test]
fn sqlite_index_roundtrip_and_thumbnail_cache() {
    let dir = temp_test_dir("db");
    let db_path = dir.join("lipi_gallery.db");
    let mut db = GalleryDb::open(&db_path).expect("open db");

    // Settings persistence
    let mut s = AppSettings::default();
    s.tile_size = 240.0;
    s.excluded_paths.push(r"D:\Private".to_string());
    db.save_settings(&s).expect("save settings");
    let loaded = db.load_settings();
    assert!((loaded.tile_size - 240.0).abs() < 0.01);
    assert!(loaded.excluded_paths.iter().any(|p| p == r"D:\Private"));

    // Batch upsert
    let entries = vec![
        ScannedFileEntry {
            path: r"D:\Photos\a.heic".to_string(),
            drive: r"D:\".to_string(),
            folder: r"D:\Photos".to_string(),
            folder_name: "Photos".to_string(),
            file_name: "a.heic".to_string(),
            ext: "heic".to_string(),
            media_type: MediaType::Image,
            size_bytes: 12345,
            mtime_secs: 1000,
            ctime_secs: 900,
        },
        ScannedFileEntry {
            path: r"D:\Private\secret.jpg".to_string(),
            drive: r"D:\".to_string(),
            folder: r"D:\Private".to_string(),
            folder_name: "Private".to_string(),
            file_name: "secret.jpg".to_string(),
            ext: "jpg".to_string(),
            media_type: MediaType::Image,
            size_bytes: 555,
            mtime_secs: 2000,
            ctime_secs: 1900,
        },
    ];
    let (added, updated) = db.upsert_files_batch(&entries, 1).expect("upsert");
    assert_eq!(added.len(), 2);
    assert!(updated.is_empty());

    let keep_id = added[0].id;
    db.set_favorite(keep_id, true).expect("favorite");
    db.save_thumbnail_and_meta(
        keep_id,
        b"fakejpeg",
        256,
        192,
        4032,
        3024,
        0,
        1_700_000_000,
        1,
        Some("Pixel 9 Pro"),
    )
    .expect("save thumb");

    let (bytes, tw, th) = db.load_thumbnail(keep_id).expect("load thumb");
    assert_eq!(bytes, b"fakejpeg");
    assert_eq!((tw, th), (256, 192));

    // Pruning newly excluded folder removes secret.jpg and keeps a.heic
    let matcher = ExclusionMatcher::from_settings(&loaded);
    let removed = db.prune_excluded(&matcher).expect("prune");
    assert_eq!(removed.len(), 1);

    let items = db.load_all_items().expect("load all");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].file_name.as_ref(), "a.heic");
    assert!(items[0].is_favorite);
    assert_eq!(items[0].thumb_state, ThumbState::Ready);
    assert_eq!((items[0].width, items[0].height), (4032, 3024));
    assert_eq!(items[0].camera_model.as_deref(), Some("Pixel 9 Pro"));

    let stats = db.stats();
    assert_eq!(stats.total_files, 1);
    assert_eq!(stats.heic_count, 1);
    assert_eq!(stats.thumb_ready_count, 1);

    db.vacuum().expect("vacuum");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn drive_discovery_finds_windows_drives() {
    let drives = config::discover_drives();
    assert!(!drives.is_empty(), "expected at least one mounted drive");
    assert!(drives.iter().any(|d| d.root.eq_ignore_ascii_case(r"C:\")));
}

#[test]
fn decoder_handles_jpeg_heic_avif_and_mp4_video() {
    let dir = temp_test_dir("codecs");

    // 1. Pure-Rust JPEG test
    let jpg_path = dir.join("test.jpg");
    let img = image::RgbImage::from_fn(400, 300, |x, y| {
        image::Rgb([(x % 255) as u8, (y % 255) as u8, 128])
    });
    img.save(&jpg_path).expect("save jpg");
    let jpg_thumb = decoder::generate_thumbnail(&jpg_path, MediaType::Image, "jpg")
        .expect("jpeg thumb");
    assert!(!jpg_thumb.jpeg_bytes.is_empty());
    assert_eq!((jpg_thumb.orig_w, jpg_thumb.orig_h), (400, 300));
    assert!(jpg_thumb.thumb_w <= 256 && jpg_thumb.thumb_h <= 256);

    // 2. FFmpeg-powered HEIC, AVIF, and MP4 (with AAC audio) tests
    let status = &decoder::codecs().status;
    assert!(status.ffmpeg_path.is_some(), "FFmpeg should be available in codecs/");
    assert!(status.heic_supported, "HEIC/HEVC support should be detected");

    let ffmpeg = decoder::codecs().ffmpeg.as_ref().unwrap();
    let heic_path = dir.join("test.heic");
    let avif_path = dir.join("test.avif");
    let mp4_path = dir.join("test.mp4");

    let run = |args: &[&str]| {
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-y", "-hide_banner", "-v", "error"]).args(args);
        decoder::configure_hidden_command(&mut cmd);
        let st = cmd.status().expect("spawn ffmpeg");
        assert!(st.success(), "ffmpeg failed for {:?}", args);
    };

    run(&[
        "-f", "lavfi", "-i", "testsrc=duration=0.1:size=320x240:rate=1",
        "-frames:v", "1", "-c:v", "libx265", "-pix_fmt", "yuv420p",
        "-tag:v", "hvc1", "-f", "mp4", "-brand", "heic",
        heic_path.to_str().unwrap(),
    ]);
    run(&[
        "-f", "lavfi", "-i", "testsrc=duration=0.1:size=320x240:rate=1",
        "-frames:v", "1", "-c:v", "libaom-av1", "-pix_fmt", "yuv420p",
        "-brand", "avif",
        avif_path.to_str().unwrap(),
    ]);
    run(&[
        "-f", "lavfi", "-i", "testsrc=duration=2:size=640x360:rate=30",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest",
        mp4_path.to_str().unwrap(),
    ]);

    let heic_thumb = decoder::generate_thumbnail(&heic_path, MediaType::Image, "heic")
        .expect("heic thumb");
    assert_eq!((heic_thumb.orig_w, heic_thumb.orig_h), (320, 240));
    let heic_full = decoder::decode_full_image(&heic_path, "heic", 2048).expect("heic full");
    match heic_full {
        decoder::DecodedFullMedia::Static(im) => assert_eq!(im.resolution(), [320, 240]),
        _ => panic!("expected static HEIC image"),
    }

    let avif_thumb = decoder::generate_thumbnail(&avif_path, MediaType::Image, "avif")
        .expect("avif thumb");
    assert_eq!((avif_thumb.orig_w, avif_thumb.orig_h), (320, 240));

    let mp4_thumb = decoder::generate_thumbnail(&mp4_path, MediaType::Video, "mp4")
        .expect("mp4 thumb");
    assert_eq!((mp4_thumb.orig_w, mp4_thumb.orig_h), (640, 360));
    assert!(mp4_thumb.duration_ms >= 1800, "duration was {}ms", mp4_thumb.duration_ms);

    let meta = decoder::probe_full_metadata(&mp4_path, MediaType::Video);
    assert_eq!(meta.codec_name.as_deref(), Some("h264"));
    assert_eq!(meta.audio_codec.as_deref(), Some("aac"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ffprobe_parses_multitile_heic_grid_and_thumb_stream() {
    let sample_json: serde_json::Value = serde_json::json!({
        "stream_groups": [
            {
                "index": 0,
                "type": "Tile Grid",
                "nb_streams": 2,
                "components": [
                    {
                        "nb_tiles": 2,
                        "coded_width": 4096,
                        "coded_height": 3072,
                        "width": 4032,
                        "height": 3024,
                        "subcomponents": [
                            { "stream_index": 0 },
                            { "stream_index": 1 }
                        ]
                    }
                ],
                "side_data_list": [
                    { "side_data_type": "Display Matrix", "rotation": -90 }
                ]
            }
        ],
        "streams": [
            { "index": 0, "codec_type": "video", "codec_name": "hevc", "width": 512, "height": 512, "disposition": { "dependent": 1 } },
            { "index": 1, "codec_type": "video", "codec_name": "hevc", "width": 512, "height": 512, "disposition": { "dependent": 1 } },
            { "index": 2, "codec_type": "video", "codec_name": "hevc", "width": 320, "height": 240, "disposition": { "dependent": 0 } }
        ]
    });
    let info = decoder::parse_ffprobe_json(&sample_json);
    // Rotation -90 swaps 4032x3024 -> portrait 3024x4032, NOT single-tile 512x512!
    assert_eq!((info.width, info.height), (3024, 4032));
    assert_eq!(info.thumb_stream_index, Some(2));
}

#[test]
fn thumb_queue_never_permanently_stalls_evicted_or_active_bg_items() {
    use crate::thumbs::{SharedQueue, ThumbJob};

    let mut q = SharedQueue::new();

    // 1. Overfilling past MAX_HIGH_QUEUE evicts oldest items cleanly — they can be re-queued!
    for i in 1..=300i64 {
        assert!(q.request_visible(i, &format!("p{i}.heic"), MediaType::Image, "heic"));
    }
    assert!(!q.high_set.contains(&1), "oldest item should have been evicted");
    // Re-requesting an evicted item MUST succeed instead of getting stuck as placeholder forever!
    assert!(q.request_visible(1, "p1.heic", MediaType::Image, "heic"));
    assert!(q.high_set.contains(&1));

    // 2. Background prewarm job currently active gets upgraded to UI delivery when scrolled into view!
    q.low.push_back(ThumbJob {
        id: 999,
        path: "bg.heic".to_string(),
        media_type: MediaType::Image,
        ext: "heic".to_string(),
        display_needed: false,
    });
    q.low_set.insert(999);
    // Drain high first so pop_next pulls the low-priority job.
    while q.high.pop_front().is_some() {}
    q.high_set.clear();
    let job = q.pop_next().expect("pop bg job");
    assert_eq!(job.id, 999);
    assert!(!job.display_needed);

    // UI scrolls tile 999 into view while background worker is still decoding it.
    assert!(!q.request_visible(999, "bg.heic", MediaType::Image, "heic"));
    assert!(q.should_deliver_to_ui(job.display_needed, 999));
    q.finish(999);
}

#[test]
fn pending_thumbs_prioritizes_heic_and_subfolders_first() {
    let dir = temp_test_dir("priority");
    let mut db = GalleryDb::open(&dir.join("lipi_gallery.db")).expect("open db");

    let mk = |path: &str, folder: &str, fname: &str, ext: &str, mtype: MediaType, mtime: i64| ScannedFileEntry {
        path: path.to_string(),
        drive: r"D:\".to_string(),
        folder: folder.to_string(),
        folder_name: "f".to_string(),
        file_name: fname.to_string(),
        ext: ext.to_string(),
        media_type: mtype,
        size_bytes: 100,
        mtime_secs: mtime,
        ctime_secs: mtime,
    };

    let entries = vec![
        mk(r"D:\Other\new.jpg", r"D:\Other", "new.jpg", "jpg", MediaType::Image, 9000),
        mk(r"D:\Other\old.heic", r"D:\Other", "old.heic", "heic", MediaType::Image, 1000),
        mk(r"D:\Trips\pic.jpg", r"D:\Trips", "pic.jpg", "jpg", MediaType::Image, 5000),
        mk(r"D:\Trips\Sub\nested.heif", r"D:\Trips\Sub", "nested.heif", "heif", MediaType::Image, 100),
    ];
    db.upsert_files_batch(&entries, 1).expect("upsert");

    let ordered = db.pending_thumb_ids_prioritized(10, Some(r"D:\Trips"));
    let names: Vec<&str> = ordered
        .iter()
        .map(|(_, p, _, _)| p.rsplit('\\').next().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["nested.heif", "pic.jpg", "old.heic", "new.jpg"]
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn filters_have_over_50_presets_and_export_valid_cube_lut() {
    use crate::filters::{self, FILTERS};
    assert!(
        FILTERS.len() > 50,
        "expected > 50 mobile filters, got {}",
        FILTERS.len()
    );
    assert_eq!(FILTERS[0].name, "Original");

    // Verify identity on Original
    let (r, g, b) = filters::eval_filter_rgb(0.4, 0.5, 0.6, &FILTERS[0].params, 1.0);
    assert!((r - 0.4).abs() < 0.001 && (g - 0.5).abs() < 0.001 && (b - 0.6).abs() < 0.001);

    // Verify every single filter runs cleanly and stays within [0..1]
    for (idx, preset) in FILTERS.iter().enumerate() {
        let mut buf = vec![120u8, 150, 200, 255, 40, 200, 80, 255, 220, 120, 90, 255, 20, 20, 20, 255];
        filters::apply_filter_rgba(&mut buf, 2, 2, idx, 1.0, true);
        assert_eq!(buf[3], 255, "alpha preserved for {}", preset.name);
        if preset.params.bw {
            assert_eq!(buf[0], buf[1], "B&W filter {} R==G", preset.name);
            assert_eq!(buf[1], buf[2], "B&W filter {} G==B", preset.name);
        }
    }

    // Verify `.cube` 3D LUT output format
    let dir = temp_test_dir("lut");
    let lut_path = dir.join("test.cube");
    let preset_idx = FILTERS.iter().position(|f| f.name == "Teal & Orange").unwrap();
    filters::write_cube_lut_3d(&lut_path, 9, |r, g, b| {
        filters::eval_filter_rgb(r, g, b, &FILTERS[preset_idx].params, 1.0)
    })
    .expect("write cube lut");
    let text = std::fs::read_to_string(&lut_path).expect("read lut");
    assert!(text.contains("LUT_3D_SIZE 9"));
    let data_lines = text
        .lines()
        .filter(|l| l.split_whitespace().count() == 3 && !l.starts_with("TITLE") && !l.starts_with("LUT_3D_SIZE"))
        .count();
    assert_eq!(data_lines, 9 * 9 * 9);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn photo_editor_pipeline_executes_all_pixel_tools() {
    use crate::photo_editor::{
        apply_photo_pipeline, EraserStroke, MarkupStroke, MarkupTool, MoveOp, PhotoEditParams,
        RedactStyle,
    };

    let src = image::RgbaImage::from_fn(80, 60, |x, y| {
        image::Rgba([(x * 3) as u8, (y * 4) as u8, 128, 255])
    });

    let mut p = PhotoEditParams::default();
    p.crop = [0.1, 0.1, 0.9, 0.9];
    p.straighten_deg = 4.0;
    p.flip_h = true;
    p.flip_v = false;
    p.rotation_steps = 1;
    p.perspective_corners = [[0.03, 0.02], [0.97, 0.04], [0.98, 0.98], [0.02, 0.96]];
    p.brightness = 12.0;
    p.contrast = 18.0;
    p.ultra_hdr = 30.0;
    p.tone = 10.0;
    p.white_point = 15.0;
    p.highlights = -12.0;
    p.shadows = 20.0;
    p.black_point = 8.0;
    p.saturation = 15.0;
    p.warmth = 10.0;
    p.tint = -5.0;
    p.skin_tone = 15.0;
    p.blue_tone = 20.0;
    p.vignette = 25.0;
    p.eraser_strokes.push(EraserStroke {
        points: vec![[0.5, 0.5], [0.55, 0.55]],
        radius: 0.08,
    });
    p.move_op = Some(MoveOp {
        center: [0.3, 0.3],
        radius: 0.12,
        offset: [0.15, 0.1],
        scale: 1.1,
    });
    p.unblur = 35.0;
    p.touch_up = 30.0;
    p.portrait_blur = 40.0;
    p.pop = 25.0;
    p.sharpen = 20.0;
    p.denoise = 25.0;
    p.filter_idx = 10;
    p.filter_intensity = 0.8;
    p.markup.push(MarkupStroke {
        tool: MarkupTool::Pen,
        points: vec![[0.1, 0.1], [0.4, 0.2]],
        color: [255, 0, 0, 255],
        size: 0.02,
        redact_style: RedactStyle::Solid,
        text: String::new(),
        text_bg: false,
    });
    p.markup.push(MarkupStroke {
        tool: MarkupTool::Redact,
        points: vec![[0.6, 0.6], [0.85, 0.85]],
        color: [0, 0, 0, 255],
        size: 0.0,
        redact_style: RedactStyle::Pixelate,
        text: String::new(),
        text_bg: false,
    });
    p.markup.push(MarkupStroke {
        tool: MarkupTool::Text,
        points: vec![[0.5, 0.8]],
        color: [255, 255, 255, 255],
        size: 0.12,
        redact_style: RedactStyle::Solid,
        text: "HI 26".to_string(),
        text_bg: true,
    });

    let out = apply_photo_pipeline(&src, &p, false, true);
    assert!(out.width() > 20 && out.height() > 20);
    // Verify image actually transformed (rotation swapped aspect + crop shrank dims)
    assert_ne!(out.dimensions(), src.dimensions());
}

#[test]
fn video_editor_ffmpeg_export_with_lut_speed_curve_crop_and_text() {
    use crate::video_editor::{
        run_ffmpeg_export, SpeedCurvePreset, VideoEditParams,
    };
    use std::sync::atomic::AtomicBool;

    let ffmpeg = decoder::codecs().ffmpeg.as_ref().expect("ffmpeg available");
    let dir = temp_test_dir("vid_export");
    let src = dir.join("in.mp4");
    let dst = dir.join("out.mp4");

    let mut mk = Command::new(ffmpeg);
    mk.args([
        "-y", "-hide_banner", "-v", "error",
        "-f", "lavfi", "-i", "testsrc=duration=2:size=320x240:rate=24",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest",
    ]).arg(&src);
    decoder::configure_hidden_command(&mut mk);
    assert!(mk.status().expect("spawn ffmpeg").success());

    let mut p = VideoEditParams::for_duration(2.0);
    p.speed_curve_enabled = true;
    p.curve_points = SpeedCurvePreset::Montage.points();
    p.flip_h = true;
    p.crop = [0.05, 0.05, 0.95, 0.95];
    p.filter_idx = crate::filters::FILTERS.iter().position(|f| f.name == "Teal & Orange").unwrap();
    p.warmth = 12.0;
    p.contrast = 10.0;
    p.text_overlay = "LIPI 26".to_string();
    p.video_fade_in = 0.2;
    p.video_fade_out = 0.2;
    p.audio_denoise = true;
    p.audio_fade_in = 0.1;
    p.bass_db = 3.0;
    p.letterbox = true;

    let cancel = AtomicBool::new(false);
    let (tx, _rx) = crossbeam_channel::unbounded();
    let ctx = egui::Context::default();
    let res = run_ffmpeg_export(ffmpeg, &src, &dst, &p, true, 2.0, &cancel, &tx, &ctx);
    assert!(res.is_ok(), "FFmpeg video export failed: {:?}", res);
    let meta = std::fs::metadata(&dst).expect("output mp4 exists");
    assert!(meta.len() > 2000, "output mp4 unexpectedly small: {} bytes", meta.len());

    let probe = decoder::ffprobe_media(&dst).expect("probe output mp4");
    assert!(probe.has_audio, "output should retain audio");
    assert!(probe.duration_ms > 500, "output duration {}ms", probe.duration_ms);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn atomic_save_clears_readonly_on_overwrite() {
    let dir = temp_test_dir("atomic_save");
    let target = dir.join("readonly_test.png");
    std::fs::write(&target, b"old-content").expect("seed file");

    let mut perms = std::fs::metadata(&target).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&target, perms).expect("set readonly");

    // Atomic overwrite with allow_clear_readonly = true succeeds and preserves new data!
    config::write_bytes_atomically(&target, b"new-image-bytes", true)
        .expect("atomic overwrite should clear readonly and succeed");
    assert_eq!(std::fs::read(&target).unwrap(), b"new-image-bytes");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn image_converter_encodes_formats_resizes_and_reduces_quality_size() {
    use crate::converter::{
        encode_converted_bytes, ConvertFormat, ConvertParams, MatteColor, PngCompress, ResizeFilter,
    };

    // High-entropy gradient + checkerboard so quality differences are clear.
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(320, 240, |x, y| {
        let n = ((x.wrapping_mul(37) ^ y.wrapping_mul(91)) & 255) as u8;
        image::Rgba([(x % 255) as u8, (y % 255) as u8, n, if x < 10 { 128 } else { 255 }])
    }));

    let base_params = |fmt: ConvertFormat, q: u8, w: u32, h: u32| ConvertParams {
        format: fmt,
        quality: q,
        webp_lossless: false,
        png_compress: PngCompress::Balanced,
        matte: MatteColor::White,
        target_w: w,
        target_h: h,
        keep_aspect: true,
        allow_upscale: false,
        resize_filter: ResizeFilter::Sharp,
        apply_view_transform: false,
    };

    let jpg_hi = encode_converted_bytes(&img, &base_params(ConvertFormat::Jpg, 95, 320, 240), 0, false, false)
        .expect("jpg high");
    let jpg_lo = encode_converted_bytes(&img, &base_params(ConvertFormat::Jpg, 25, 320, 240), 0, false, false)
        .expect("jpg low");
    assert!(jpg_lo.len() < jpg_hi.len(), "low quality jpg ({}) should be smaller than high ({})", jpg_lo.len(), jpg_hi.len());

    let png_small = encode_converted_bytes(&img, &base_params(ConvertFormat::Png, 85, 160, 120), 0, false, false)
        .expect("png resized");
    let dec_png = image::load_from_memory(&png_small).expect("decode png");
    assert_eq!((dec_png.width(), dec_png.height()), (160, 120));

    let bmp = encode_converted_bytes(&img, &base_params(ConvertFormat::Bmp, 85, 80, 60), 0, false, false)
        .expect("bmp");
    assert!(!bmp.is_empty());

    let tiff = encode_converted_bytes(&img, &base_params(ConvertFormat::Tiff, 85, 80, 60), 0, false, false)
        .expect("tiff");
    assert!(!tiff.is_empty());

    let gif = encode_converted_bytes(&img, &base_params(ConvertFormat::Gif, 85, 80, 60), 0, false, false)
        .expect("gif");
    assert!(!gif.is_empty());

    // ICO auto-clamps >256 to <=256 cleanly
    let ico = encode_converted_bytes(&img, &base_params(ConvertFormat::Ico, 85, 320, 240), 0, false, false)
        .expect("ico");
    let dec_ico = image::load_from_memory(&ico).expect("decode ico");
    assert!(dec_ico.width() <= 256 && dec_ico.height() <= 256);

    // Pure-Rust lossless WebP
    let mut wl = base_params(ConvertFormat::Webp, 85, 120, 90);
    wl.webp_lossless = true;
    let webp_ll = encode_converted_bytes(&img, &wl, 0, false, false).expect("webp lossless");
    assert!(!webp_ll.is_empty());

    // FFmpeg lossy WebP, HEIC, AVIF
    if decoder::codecs().ffmpeg.is_some() {
        let webp_lossy = encode_converted_bytes(&img, &base_params(ConvertFormat::Webp, 60, 160, 120), 0, false, false)
            .expect("webp lossy");
        assert!(!webp_lossy.is_empty());

        let heic = encode_converted_bytes(&img, &base_params(ConvertFormat::Heic, 75, 160, 120), 0, false, false)
            .expect("heic");
        assert!(heic.len() > 100);

        let avif = encode_converted_bytes(&img, &base_params(ConvertFormat::Avif, 75, 160, 120), 0, false, false)
            .expect("avif");
        assert!(avif.len() > 100);
    }
}
