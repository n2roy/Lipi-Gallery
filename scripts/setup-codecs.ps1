<#
.SYNOPSIS
    Automatically downloads and extracts FFmpeg & FFprobe (Windows essentials build) into codecs\.

.DESCRIPTION
    Lipi Gallery requires ffmpeg.exe and ffprobe.exe for HEIC/HEIF/AVIF/RAW image decoding,
    video playback, video editing, and lossy WebP/HEIC/AVIF conversion. Because each binary
    exceeds GitHub's 100 MB file-size limit, they are not stored in the git repository.

    This script downloads the official gyan.dev FFmpeg release essentials archive, verifies
    its SHA-256 checksum, extracts only ffmpeg.exe and ffprobe.exe into codecs\, and deletes
    all temporary files.

.PARAMETER Force
    Re-download and overwrite existing codecs\ffmpeg.exe and codecs\ffprobe.exe.

.PARAMETER CopyToRelease
    Also copy ffmpeg.exe and ffprobe.exe into target\release\codecs\ (used when building the NSIS installer).
#>
[CmdletBinding()]
param(
    [switch]$Force,
    [switch]$CopyToRelease
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$repoRoot = Split-Path -Parent $PSScriptRoot
$codecsDir = Join-Path $repoRoot "codecs"
$ffmpegDst = Join-Path $codecsDir "ffmpeg.exe"
$ffprobeDst = Join-Path $codecsDir "ffprobe.exe"

if (-not $Force -and (Test-Path $ffmpegDst) -and (Test-Path $ffprobeDst)) {
    Write-Host "FFmpeg codecs already present in $codecsDir" -ForegroundColor Green
    if ($CopyToRelease) {
        $relCodecs = Join-Path $repoRoot "target\release\codecs"
        New-Item -ItemType Directory -Force -Path $relCodecs | Out-Null
        Copy-Item -Path $ffmpegDst, $ffprobeDst -Destination $relCodecs -Force
        Write-Host "Copied codecs to $relCodecs" -ForegroundColor Green
    }
    exit 0
}

$zipUrl = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip"
$shaUrl = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip.sha256"
$tmpZip = Join-Path ([System.IO.Path]::GetTempPath()) ("lipi-ffmpeg-" + [guid]::NewGuid().ToString("N") + ".zip")

try {
    New-Item -ItemType Directory -Force -Path $codecsDir | Out-Null

    Write-Host "Downloading FFmpeg essentials from $zipUrl ..." -ForegroundColor Cyan
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $zipUrl -OutFile $tmpZip -UseBasicParsing -MaximumRedirection 5

    Write-Host "Verifying SHA-256 checksum ..." -ForegroundColor Cyan
    try {
        $expectedRaw = (Invoke-WebRequest -Uri $shaUrl -UseBasicParsing -MaximumRedirection 5 -TimeoutSec 30).Content.Trim()
        $expectedHash = ($expectedRaw -split '\s+')[0].ToUpperInvariant()
        if ($expectedHash -match '^[0-9A-F]{64}$') {
            $actualHash = (Get-FileHash -Path $tmpZip -Algorithm SHA256).Hash.ToUpperInvariant()
            if ($actualHash -ne $expectedHash) {
                throw "SHA-256 mismatch! Expected $expectedHash, got $actualHash"
            }
            Write-Host "SHA-256 verified: $actualHash" -ForegroundColor Green
        } else {
            Write-Warning "Could not parse SHA-256 value from server response; continuing."
        }
    } catch {
        if ($_.Exception.Message -like "SHA-256 mismatch!*") {
            throw
        }
        Write-Warning "Checksum fetch skipped ($($_.Exception.Message))."
    }

    Write-Host "Extracting ffmpeg.exe and ffprobe.exe into $codecsDir ..." -ForegroundColor Cyan
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($tmpZip)
    try {
        $found = @{}
        foreach ($entry in $zip.Entries) {
            if ($entry.FullName -match '/bin/(ffmpeg|ffprobe)\.exe$') {
                $targetPath = Join-Path $codecsDir $entry.Name
                [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $targetPath, $true)
                $found[$entry.Name.ToLowerInvariant()] = $targetPath
            }
        }
        if (-not $found.ContainsKey("ffmpeg.exe") -or -not $found.ContainsKey("ffprobe.exe")) {
            throw "Archive did not contain both bin/ffmpeg.exe and bin/ffprobe.exe."
        }
    } finally {
        $zip.Dispose()
    }

    if ($CopyToRelease) {
        $relCodecs = Join-Path $repoRoot "target\release\codecs"
        New-Item -ItemType Directory -Force -Path $relCodecs | Out-Null
        Copy-Item -Path $ffmpegDst, $ffprobeDst -Destination $relCodecs -Force
        Write-Host "Copied codecs to $relCodecs" -ForegroundColor Green
    }

    Write-Host "Done! Codecs ready in $codecsDir" -ForegroundColor Green
    Get-Item $ffmpegDst, $ffprobeDst | Select-Object Name, @{N="MB";E={[math]::Round($_.Length/1MB,1)}}
} finally {
    if (Test-Path $tmpZip) {
        Remove-Item -Path $tmpZip -Force -ErrorAction SilentlyContinue
    }
}
