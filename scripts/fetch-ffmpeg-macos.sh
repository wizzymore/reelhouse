#!/usr/bin/env bash
# Download static ffmpeg + ffprobe for macOS into a folder, for bundling.
#
#   scripts/fetch-ffmpeg-macos.sh arm64 <dest>    # Apple Silicon
#   scripts/fetch-ffmpeg-macos.sh amd64 <dest>    # Intel
#
# Builds: Martin Riedl's FFmpeg build server (https://ffmpeg.martin-riedl.de),
# latest *release* (not snapshot). Static: they only link macOS system
# frameworks. GPL builds (x264/x265), see licenses/FFMPEG.md.
set -euo pipefail

arch=${1:?arch: arm64 or amd64}
dest=${2:?destination folder}
case "$arch" in arm64 | amd64) ;; *) echo "arch must be arm64 or amd64" >&2; exit 1 ;; esac

mkdir -p "$dest"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for tool in ffmpeg ffprobe; do
  url="https://ffmpeg.martin-riedl.de/redirect/latest/macos/$arch/release/$tool.zip"
  echo "Downloading $tool ($arch)…"
  curl -fsSL --retry 3 -o "$tmp/$tool.zip" "$url"
  unzip -q -o "$tmp/$tool.zip" -d "$tmp/$tool"
  install -m 755 "$tmp/$tool/$tool" "$dest/$tool"
done
# The runner may be the other architecture (Intel runners cross-build for
# Apple Silicon), so check the binaries' architecture rather than run them,
# and run them only when they're native.
want=$arch; [ "$arch" = amd64 ] && want=x86_64
for tool in ffmpeg ffprobe; do
  archs=$(lipo -archs "$dest/$tool")
  case " $archs " in *" $want "*) ;; *) echo "$tool is $archs, expected $want" >&2; exit 1 ;; esac
done
if [ "$(uname -m)" = "$want" ]; then
  "$dest/ffmpeg" -hide_banner -version | head -1
else
  echo "ffmpeg, ffprobe: $want (not run: host is $(uname -m))"
fi
