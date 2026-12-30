<div align="center">

<img src="assets/icon_128.png" alt="Lipi Gallery Logo" width="104" height="104" />

# Lipi Gallery

**A fast, low-memory Google Photos / Pixel-style image & video gallery viewer, editor, and converter for Windows — written in Rust.**

[![Latest Release](https://img.shields.io/github/v/release/n2roy/Lipi-Gallery?label=release&color=A8C7FA)](https://github.com/n2roy/Lipi-Gallery/releases/latest)
[![Download Installer](https://img.shields.io/badge/Download-Lipi--Gallery--Setup--0.1.0.exe-2EA043?logo=windows&logoColor=white)](https://github.com/n2roy/Lipi-Gallery/releases/latest/download/Lipi-Gallery-Setup-0.1.0.exe)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6?logo=windows&logoColor=white)](https://github.com/n2roy/Lipi-Gallery/releases/latest)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange?logo=rust)](https://www.rust-lang.org/)

### ⬇️ [Download Windows Installer (v0.1.0)](https://github.com/n2roy/Lipi-Gallery/releases/latest/download/Lipi-Gallery-Setup-0.1.0.exe) · [View Releases](https://github.com/n2roy/Lipi-Gallery/releases/tag/v0.1.0)

*Per-user installer (no admin rights required) — bundles FFmpeg 9.1 codecs and the Windows Explorer thumbnail provider for HEIC/HEIF/AVIF/RAW.*

<br />

<img src="Icon/Preview.jpg" alt="Lipi Gallery Preview" width="100%" />

</div>

---

## Features

### Gallery & Indexing
- **Background Multi-Drive Scanner**: Automatically indexes photos and videos across mounted drives while excluding Windows system folders (`C:\Windows`, `C:\Program Files`, `C:\Program Files (x86)`, `C:\ProgramData`, `$Recycle.Bin`, etc.) and common cache/dev directories (`AppData`, `node_modules`, `.git`, `target`, …).
- **Add / Remove Folder Manager**: Customize excluded paths, excluded folder names, disabled drives, and explicit include overrides from **Settings**.
- **Low-Memory SQLite Cache**: Stores metadata and cached thumbnails in a single local WAL database (`%LOCALAPPDATA%\Lipi\Lipi-Gallery\data\lipi_gallery.db`), kept up to date via a live filesystem watcher.
- **Google Photos–Style Dark UI**: Material You dark palette, native Windows 11 dark titlebar, Drive/Folder/Timeline/All Media grouping, smooth `Ctrl+Wheel` and slider tile resizing, instant search (`Ctrl+F`), favorites, multi-select, and Recycle Bin deletion.
- **Full HEIC / HEIF / AVIF / RAW & Video Support**: Handles multi-tile iPhone `.HEIC` files, animated GIFs, and audio-synced video playback (`FFmpeg` + `cpal`).
- **Windows Explorer Thumbnails**: Pure-Rust COM `IThumbnailProvider` DLL (`thumb_handler`) registers per-user so `.heic`, `.heif`, `.avif`, `.raw`, and associated files display **real photo thumbnails** in Explorer instead of a generic app icon.

### Fullscreen Viewer
- Smooth exponential cursor-anchored mouse-wheel zoom, pan, double-click zoom, rotate (`R`), horizontal/vertical flip, slideshow (`Space`), filmstrip toggle, fullscreen (`F11`), and EXIF/codec info drawer (`I`).
- Open files directly via Windows **Open With**, command-line argument, or drag-and-drop onto the window.

### Built-in Photo Editor (`E`)
Non-destructive preview editing with Undo/Redo, Reset All, Compare Original, and full-resolution **atomic save** (with **Save As…** button and automatic fallback dialog if a folder is protected/read-only):
- **Crop**: Crop (aspect presets), Straighten (auto-crop corners), Rotate, Perspective corners/keystone, Mirror.
- **Adjust**: Brightness, Contrast, Ultra HDR, Tone, White Point, Highlights, Shadows, Black Point, Saturation, Warmth, Tint, Skin Tone, Blue Tone, Vignette, plus **Auto Enhance**.
- **Actions**: Magic Eraser, Unblur, Touch Up, Move, Portrait Blur, Zoom Enhance (with optional 2× upscale), Pop, Sharpen, Denoise.
- **Markup**: Pen, Highlighter, Redact (Solid / Pixelate), Text.
- **Filters**: **73** curated mobile-style filter presets with category tabs and intensity slider.

### Built-in Video Editor (`E` on videos)
- Right-side inspector with **Crop & Transform**, **Speed** (constant or 5-point speed curve ramp + presets + Reverse + smooth slow-mo), **Audio** (replace/mix external track, EQ, denoise, normalize, pitch, fades), **Color**, **73 Filters** (`.cube` 3D LUT export), **FX** (text overlay, fades, film grain, letterbox, deshake, mirror split), and **Export** (`H.264`, `HEVC`, `AV1`, `VP9`, `GIF`) with live progress bar.
- Bottom **filmstrip timeline** with playhead scrubbing, trim in/out, and split/cut segments.

### Built-in Image Converter (`C` — between `Fullscreen` and `Info`)
- Convert to **9 formats**: `JPG`, `PNG`, `WebP` (lossy or lossless), `HEIC`, `AVIF`, `BMP`, `TIFF`, `GIF`, and `ICO` (auto-capped to ≤ 256×256).
- **Quality & Compression**: Quality slider (`10–100%`), quick presets (`Small`, `Balanced`, `High`, `Max`), **Auto-fit under target size** (`100 KB`, `250 KB`, `500 KB`, `1 MB`, `2 MB`), PNG compression levels, and alpha matte (`White` / `Black`).
- **Resolution / Resize**: Presets (`Orig`, `75%`, `50%`, `25%`, `4K`, `2K`, `1080p`, `720p`, `480p`), custom `W × H` with aspect-ratio lock, upscale toggle, and resampling filter (`Sharp`, `Balanced`, `Fast`).
- **Live Output Size Preview**: Debounced background encoder displays the exact output size, percentage saved/added, and savings bar — and caches the encoded bytes so saving is instant. Includes an optional **Preview converted result on canvas** toggle.

---

## Install (Recommended)

1. Download **[Lipi-Gallery-Setup-0.1.0.exe](https://github.com/n2roy/Lipi-Gallery/releases/latest/download/Lipi-Gallery-Setup-0.1.0.exe)** from the [Releases](https://github.com/n2roy/Lipi-Gallery/releases) page.
2. Run the installer (installs per-user under `%LOCALAPPDATA%\Programs\Lipi Gallery` — no administrator prompt required).
3. Launch **Lipi Gallery** from the Start Menu or Desktop shortcut.

The installer includes:
- `Lipi-Gallery.exe`
- `lipi_thumb_handler.dll` (per-user Windows Explorer thumbnail provider for HEIC/HEIF/AVIF/RAW)
- Bundled `ffmpeg.exe` and `ffprobe.exe` codecs (FFmpeg 9.1 essentials build)

---

## Keyboard Shortcuts

| Context | Shortcut | Action |
| --- | --- | --- |
| Gallery | `Ctrl+F` | Focus search bar |
| Gallery | `Ctrl+Wheel` | Resize thumbnail tiles |
| Gallery | `Ctrl+A` | Select all visible items |
| Gallery | `F5` | Refresh library |
| Viewer | `Left` / `Right` | Previous / Next item |
| Viewer | `Mouse Wheel` | Smooth cursor-anchored zoom |
| Viewer | `0` / `+` / `-` | Reset / Zoom in / Zoom out |
| Viewer | `F` | Toggle favorite |
| Viewer | `R` / `Shift+R` | Rotate 90° CW / CCW |
| Viewer | `E` | Open Photo / Video Editor |
| Viewer | `C` | Open Image Converter |
| Viewer | `I` | Toggle EXIF & Media Info drawer |
| Viewer | `F11` | Toggle borderless fullscreen |
| Viewer | `Space` | Slideshow (images) / Play-Pause (videos) |
| Viewer | `J` / `L` / `,` / `.` / `M` | Seek -10s / +10s / Prev frame / Next frame / Mute |
| Viewer | `Delete` | Move to Recycle Bin |
| Editor | `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| General | `Esc` | Close active panel, viewer, or selection |

---

## Run From Source

### Prerequisites
- **Windows 10 / 11** (x64)
- **Rust** stable toolchain (`x86_64-pc-windows-msvc`) — install via [rustup.rs](https://rustup.rs/)

### Codecs Setup (Required for HEIC/HEIF/AVIF, RAW & Video)
> **Note:** `codecs/ffmpeg.exe` and `codecs/ffprobe.exe` are ~110 MB each, so they exceed GitHub's 100 MB file-size limit and are **not** stored in git. (The [Windows installer](https://github.com/n2roy/Lipi-Gallery/releases/latest) already bundles them.)

After cloning, run the automatic setup script (downloads the official [gyan.dev](https://www.gyan.dev/ffmpeg/builds/) FFmpeg essentials archive, verifies its SHA-256 checksum, extracts only `ffmpeg.exe` and `ffprobe.exe` into `codecs/`, and cleans up):

```powershell
git clone https://github.com/n2roy/Lipi-Gallery.git
cd Lipi-Gallery

# 1. Automatically download & verify FFmpeg codecs into codecs\
powershell -ExecutionPolicy Bypass -File .\scripts\setup-codecs.ps1

# 2. Run unit & integration tests
cargo test

# 3. Run the app in release mode
cargo run --release
```

**Or auto-fetch during build in one step:**

```powershell
$env:LIPI_AUTO_FETCH_CODECS = "1"
cargo run --release
```

If you build without `codecs/ffmpeg.exe` or FFmpeg on `PATH`, `build.rs` prints a reminder warning with the exact setup command. Standard formats (`JPG`, `PNG`, `GIF`, `BMP`, `TIFF`, lossless `WebP`, `ICO`) still work purely in Rust without FFmpeg.

> **For AI coding assistants & IDEs:** To run or test this repository completely from a fresh clone, execute `powershell -ExecutionPolicy Bypass -File .\scripts\setup-codecs.ps1` (or set `LIPI_AUTO_FETCH_CODECS=1`) before running `cargo test` or `cargo run --release`.

### Build the Workspace & NSIS Installer (Optional)

```powershell
# Builds Lipi-Gallery.exe and lipi_thumb_handler.dll
cargo build --release --workspace

# Stage FFmpeg codecs into target\release\codecs\ for the installer
powershell -ExecutionPolicy Bypass -File .\scripts\setup-codecs.ps1 -CopyToRelease

# Compile the installer with NSIS
& "C:\Program Files (x86)\NSIS\makensis.exe" installer\Lipi-Gallery.nsi
```

The installer is generated at `dist\Lipi-Gallery-Setup-0.1.0.exe`.

---

## Project Structure

```text
Lipi-Gallery/
├── src/
│   ├── main.rs          # Entry point, CLI file open, viewport setup
│   ├── app.rs           # Top bar, sidebar, settings modal, event orchestration
│   ├── config.rs        # Extensions, exclusions, drive discovery, atomic file saves
│   ├── db.rs            # SQLite WAL index & prioritized thumbnail queue queries
│   ├── decoder.rs       # Pure-Rust + FFmpeg/ffprobe HEIC/HEIF/RAW/video decoding
│   ├── thumbs.rs        # Multi-threaded thumbnail service & LRU cache
│   ├── scanner.rs       # Incremental multi-drive scanner & live notify watcher
│   ├── grid_view.rs     # Virtualized Material 3 gallery grid
│   ├── viewer.rs        # Fullscreen viewer, zoom/pan, floating pill toolbar
│   ├── filters.rs       # 73 mobile-style color filters & 3D .cube LUT exporter
│   ├── photo_editor.rs  # Pixel-style non-destructive Photo Editor
│   ├── video_editor.rs  # Timeline Video Editor with speed curves & FFmpeg export
│   ├── video_player.rs  # Audio-synced FFmpeg + cpal video player
│   ├── converter.rs     # Multi-format Image Converter with live size preview
│   ├── shell_ext.rs     # Per-user Windows Explorer thumbnail registration
│   ├── theme.rs         # Material You dark theme, vector icons & Win11 DWM titlebar
│   ├── models.rs        # Core data structures and formatting helpers
│   └── tests.rs         # Unit & integration tests
├── thumb_handler/       # Standalone pure-Rust COM IThumbnailProvider DLL crate
├── codecs/              # Placeholder README; setup-codecs.ps1 downloads ffmpeg/ffprobe here
├── scripts/
│   └── setup-codecs.ps1 # Auto-downloads & SHA-256 verifies FFmpeg 9.1 into codecs/
├── assets/              # Optimized app.ico & icon_128.png
├── Icon/                # App icon source & Preview.jpg
├── installer/           # NSIS Modern UI 2 installer script (Lipi-Gallery.nsi)
├── build.rs             # Embeds icon & PE metadata into Windows executable
└── Cargo.toml           # Workspace manifest
```

## Privacy

Lipi Gallery runs **100% locally** on your PC — no cloud uploads, telemetry, or external accounts. Your index and cached thumbnails stay in `%LOCALAPPDATA%\Lipi\Lipi-Gallery\data\`.
