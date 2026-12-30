# FFmpeg Codecs Directory

`ffmpeg.exe` and `ffprobe.exe` are **not** committed to Git because each binary is ~110 MB, which exceeds GitHub's 100 MB per-file limit.

> **Using the Windows Installer?** You can skip this — the [release installer](https://github.com/n2roy/Lipi-Gallery/releases/latest) already bundles both FFmpeg 9.1 binaries.

## Running From Source — Automatic Download

Run this from the repository root (PowerShell):

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\setup-codecs.ps1
```

Or let Cargo download them automatically during the build:

```powershell
$env:LIPI_AUTO_FETCH_CODECS = "1"
cargo run --release
```

The script downloads the official [gyan.dev FFmpeg release essentials](https://www.gyan.dev/ffmpeg/builds/) build, verifies its SHA-256 checksum, extracts only `ffmpeg.exe` and `ffprobe.exe` into this folder (`codecs/`), and removes the temporary archive.

## What Requires FFmpeg?
- **HEIC / HEIF / AVIF / RAW** image decoding & thumbnails
- **Video** playback, thumbnail extraction, and video editing/export
- **Image Converter** output for `HEIC`, `AVIF`, and lossy `WebP`

Standard image formats (`JPG`, `PNG`, `GIF`, `BMP`, `TIFF`, `WebP` lossless, `ICO`, etc.) work purely in Rust even without FFmpeg.
