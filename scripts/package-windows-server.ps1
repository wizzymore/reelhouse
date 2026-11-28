# Package Reelhouse Server for Windows: a folder with the binaries, ffmpeg and
# the web UI, zipped (for self-update and manual installs), and an installer
# built with Inno Setup 6 (packaging/windows/reelhouse-server.iss).
#
#   scripts/package-windows-server.ps1                     # build, fetch ffmpeg, zip + installer
#   scripts/package-windows-server.ps1 -FfmpegDir C:\ff    # use ffmpeg.exe/ffprobe.exe from there
#   scripts/package-windows-server.ps1 -SkipBuild          # use the existing target\release build
#
# Output: dist\reelhouse-server-<version>-windows-x64.zip and
#         dist\Reelhouse-Server-<version>-windows-x64-setup.exe
param(
    [string]$FfmpegDir,
    # BtbN's static GPL builds, latest of this FFmpeg release branch (e.g.
    # "9.1"). Default: the newest release branch BtbN builds. They only keep
    # the newest few, so a pinned branch stops downloading when it's dropped.
    [string]$FfmpegBranch,
    [switch]$SkipBuild,
    [switch]$NoInstaller
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value

if (-not $SkipBuild) {
    # Windows PowerShell 5 turns a native program's stderr (cargo's progress)
    # into errors under "Stop".
    $ErrorActionPreference = "Continue"
    cargo build --release -p reelhouse-server
    $ErrorActionPreference = "Stop"
    if ($LASTEXITCODE) { throw "cargo build failed" }
}

if (-not $FfmpegDir) {
    if (-not $FfmpegBranch) {
        $assets = (Invoke-RestMethod "https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/tags/latest").assets.name
        $FfmpegBranch = $assets |
            ForEach-Object { if ($_ -match '^ffmpeg-n(\d+\.\d+)-latest-win64-gpl-\1\.zip$') { $Matches[1] } } |
            Sort-Object { [version]$_ } -Descending |
            Select-Object -First 1
        if (-not $FfmpegBranch) { throw "No win64-gpl release build found in BtbN/FFmpeg-Builds" }
    }
    $FfmpegDir = Join-Path $root "target\ffmpeg-$FfmpegBranch"
    if (-not (Test-Path "$FfmpegDir\ffmpeg.exe")) {
        $name = "ffmpeg-n$FfmpegBranch-latest-win64-gpl-$FfmpegBranch"
        $tmp = Join-Path $root "target\ffmpeg-download"
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
        New-Item -ItemType Directory -Force $tmp, $FfmpegDir | Out-Null
        Write-Host "Downloading $name"
        Invoke-WebRequest "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/$name.zip" -OutFile "$tmp\ffmpeg.zip"
        Expand-Archive "$tmp\ffmpeg.zip" -DestinationPath $tmp
        Copy-Item "$tmp\$name\bin\ffmpeg.exe", "$tmp\$name\bin\ffprobe.exe" $FfmpegDir
        Remove-Item -Recurse -Force $tmp
    }
}
& "$FfmpegDir\ffmpeg.exe" -hide_banner -version | Select-Object -First 1

$staging = Join-Path $root "target\windows-package"
$dist = Join-Path $root "dist"
Remove-Item -Recurse -Force $staging -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $staging, $dist | Out-Null
Copy-Item target\release\reelhouse-server.exe, target\release\reelhouse-launcher.exe, "$FfmpegDir\ffmpeg.exe", "$FfmpegDir\ffprobe.exe" $staging
Copy-Item -Recurse target\release\web "$staging\web"
Copy-Item licenses\FFMPEG.md "$staging\FFMPEG-LICENSE.md"

$zip = Join-Path $dist "reelhouse-server-$version-windows-x64.zip"
Remove-Item $zip -ErrorAction SilentlyContinue
Compress-Archive -Path "$staging\*" -DestinationPath $zip
Write-Host "Wrote $zip"

if ($NoInstaller) { return }
$iscc = @(
    (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source,
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) {
    throw "Inno Setup 6 not found. Install it (winget install JRSoftware.InnoSetup) or pass -NoInstaller."
}
& $iscc /Q "/DAppVersion=$version" "/DStagingDir=$staging" "/O$dist" packaging\windows\reelhouse-server.iss
if ($LASTEXITCODE) { throw "ISCC failed" }
Write-Host "Wrote $dist\Reelhouse-Server-$version-windows-x64-setup.exe"
