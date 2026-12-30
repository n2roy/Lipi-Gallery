use std::path::Path;
use std::process::Command;

fn has_exe_on_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(name).is_file())
}

fn check_or_fetch_codecs() {
    println!("cargo:rerun-if-changed=codecs/ffmpeg.exe");
    println!("cargo:rerun-if-changed=codecs/ffprobe.exe");
    println!("cargo:rerun-if-env-changed=LIPI_AUTO_FETCH_CODECS");

    let has_local =
        Path::new("codecs/ffmpeg.exe").is_file() && Path::new("codecs/ffprobe.exe").is_file();
    if has_local {
        return;
    }

    let auto_fetch = std::env::var("LIPI_AUTO_FETCH_CODECS")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);

    if auto_fetch {
        let script = Path::new("scripts/setup-codecs.ps1");
        if script.is_file() {
            println!("cargo:warning=Downloading FFmpeg codecs via scripts/setup-codecs.ps1 ...");
            let status = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    "scripts/setup-codecs.ps1",
                ])
                .status();
            match status {
                Ok(s) if s.success() => return,
                Ok(s) => println!(
                    "cargo:warning=scripts/setup-codecs.ps1 exited with {s}; run it manually to enable HEIC/HEIF/AVIF and video."
                ),
                Err(e) => println!(
                    "cargo:warning=Could not run scripts/setup-codecs.ps1 ({e}); run it manually to enable HEIC/HEIF/AVIF and video."
                ),
            }
        }
    }

    if !has_exe_on_path("ffmpeg.exe") || !has_exe_on_path("ffprobe.exe") {
        println!(
            "cargo:warning=FFmpeg codecs not found in codecs/. Standard images work, but HEIC/HEIF/AVIF and video need FFmpeg. Run: powershell -ExecutionPolicy Bypass -File scripts/setup-codecs.ps1  (or set LIPI_AUTO_FETCH_CODECS=1)"
        );
    }
}

fn main() {
    #[cfg(windows)]
    {
        check_or_fetch_codecs();
        println!("cargo:rerun-if-changed=assets/app.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "Lipi Gallery");
        res.set("FileDescription", "Lipi Gallery - Fast Photo & Video Viewer");
        res.set("InternalName", "Lipi-Gallery");
        res.compile().expect("failed to embed Windows icon resource");
    }
}
