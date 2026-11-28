#!/usr/bin/env bash
# Package the server as "Reelhouse Server.app" (and optionally a .dmg), so it
# can be installed like Plex Media Server: drag it to Applications, open it,
# and it lives in the menu bar. Optional: the plain `reelhouse-server` binary
# keeps working as before.
#
#   scripts/bundle-macos-server.sh [options]
#     --dmg                          also build a .dmg with an Applications shortcut
#     --with-ffmpeg                  bundle static ffmpeg + ffprobe (no Homebrew needed)
#     --target aarch64-apple-darwin  Apple Silicon build   } default: this Mac's
#     --target x86_64-apple-darwin   Intel build           } architecture
#     --universal                    both in one binary (with --with-ffmpeg: ~270 MB)
#
# Output in target/release/bundle/: "Reelhouse Server.app", the .dmg, and the
# plain server (binary + web/ [+ ffmpeg]) in cli/.
#
# Signing: ad-hoc by default (other Macs block the first open: System
# Settings > Privacy & Security > Open Anyway). Set SIGN_IDENTITY="Developer ID Application: …" to sign with your
# certificate (then notarize the .dmg with `xcrun notarytool`).
set -euo pipefail

[[ "$(uname)" == "Darwin" ]] || { echo "macOS only" >&2; exit 1; }
cd "$(dirname "$0")/.."

make_dmg=false
with_ffmpeg=false
target=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dmg) make_dmg=true ;;
    --with-ffmpeg) with_ffmpeg=true ;;
    --universal) target=universal ;;
    --target) target=${2:?--target needs a value}; shift ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
out=target/release/bundle
app="$out/Reelhouse Server.app"
mkdir -p "$out"

# ffmpeg architecture names for a Rust target.
ff_arch() { [[ "$1" == aarch64-* ]] && echo arm64 || echo amd64; }

case "$target" in
  universal)
    echo "Building reelhouse-server $version (release, universal)…"
    for t in aarch64-apple-darwin x86_64-apple-darwin; do
      cargo build --release -p reelhouse-server --target "$t"
    done
    bin="$out/reelhouse-server-universal"
    lipo -create -output "$bin" \
      target/aarch64-apple-darwin/release/reelhouse-server \
      target/x86_64-apple-darwin/release/reelhouse-server
    web=target/aarch64-apple-darwin/release/web
    arch_label=universal
    ;;
  "")
    echo "Building reelhouse-server $version (release)…"
    cargo build --release -p reelhouse-server
    bin=target/release/reelhouse-server
    web=target/release/web
    arch_label=$(uname -m | sed 's/x86_64/intel/')
    ;;
  *)
    echo "Building reelhouse-server $version (release, $target)…"
    cargo build --release -p reelhouse-server --target "$target"
    bin="target/$target/release/reelhouse-server"
    web="target/$target/release/web"
    arch_label=$([[ "$target" == aarch64-* ]] && echo arm64 || echo intel)
    ;;
esac

# Static ffmpeg + ffprobe matching the binary's architecture(s).
ffdir=""
if $with_ffmpeg; then
  ffdir="$out/ffmpeg-$arch_label"
  rm -rf "$ffdir"
  if [[ "$target" == universal ]]; then
    scripts/fetch-ffmpeg-macos.sh arm64 "$ffdir/arm64"
    scripts/fetch-ffmpeg-macos.sh amd64 "$ffdir/amd64"
    for tool in ffmpeg ffprobe; do
      lipo -create -output "$ffdir/$tool" "$ffdir/arm64/$tool" "$ffdir/amd64/$tool"
    done
    rm -rf "$ffdir/arm64" "$ffdir/amd64"
  else
    host_or_target=${target:-$(uname -m | sed 's/arm64/aarch64/')}
    scripts/fetch-ffmpeg-macos.sh "$(ff_arch "$host_or_target")" "$ffdir"
  fi
fi

# Copy the server (and ffmpeg) into a folder: binaries side by side, where
# the server looks for ffmpeg first.
put_binaries() {
  local dir=$1
  cp "$bin" "$dir/reelhouse-server"
  if [[ -n "$ffdir" ]]; then
    cp "$ffdir/ffmpeg" "$ffdir/ffprobe" "$dir/"
  fi
}

echo "Assembling $app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
put_binaries "$app/Contents/MacOS"
cp -R "$web" "$app/Contents/Resources/web"
cp client/src-tauri/icons/icon.icns "$app/Contents/Resources/AppIcon.icns"
[[ -n "$ffdir" ]] && cp licenses/FFMPEG.md "$app/Contents/Resources/FFMPEG-LICENSE.md"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Reelhouse Server</string>
  <key>CFBundleDisplayName</key><string>Reelhouse Server</string>
  <key>CFBundleIdentifier</key><string>app.reelhouse.server</string>
  <key>CFBundleExecutable</key><string>reelhouse-server</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <!-- Menu bar only: no Dock icon, no app switcher entry. -->
  <key>LSUIElement</key><true/>
  <!-- macOS asks for Local Network access with this text (LAN discovery and streaming). -->
  <key>NSLocalNetworkUsageDescription</key>
  <string>Reelhouse Server shares your media with Reelhouse apps and browsers on your local network.</string>
  <key>NSBonjourServices</key>
  <array><string>_reelhouse._tcp</string></array>
</dict>
</plist>
PLIST

if [[ -n "${SIGN_IDENTITY:-}" ]]; then
  echo "Signing with $SIGN_IDENTITY (hardened runtime)"
  codesign --force --deep --options runtime --timestamp --sign "$SIGN_IDENTITY" "$app"
else
  echo "Signing ad-hoc"
  codesign --force --deep --sign - "$app"
fi
codesign --verify --deep --strict "$app"

# The plain server too (for `reelhouse-server` from a terminal).
rm -rf "$out/cli"
mkdir -p "$out/cli"
put_binaries "$out/cli"
cp -R "$web" "$out/cli/web"
[[ -n "$ffdir" ]] && cp licenses/FFMPEG.md "$out/cli/FFMPEG-LICENSE.md"
for b in "$out"/cli/reelhouse-server "$out"/cli/ff*; do
  [[ -f "$b" && -x "$b" ]] && codesign --force --sign "${SIGN_IDENTITY:--}" "$b"
done

dmg=""
if $make_dmg; then
  dmg="$out/Reelhouse-Server-$version-macos-$arch_label.dmg"
  staging=$(mktemp -d)
  trap 'rm -rf "$staging"' EXIT
  cp -R "$app" "$staging/"
  ln -s /Applications "$staging/Applications"
  rm -f "$dmg"
  # hdiutil sometimes fails with "Resource busy" right after the app is
  # copied (e.g. while it's being scanned, common on CI runners): retry.
  for attempt in 1 2 3 4 5; do
    hdiutil create -volname "Reelhouse Server" -srcfolder "$staging" -ov -format UDZO "$dmg" && break
    [[ $attempt == 5 ]] && { echo "hdiutil create failed $attempt times" >&2; exit 1; }
    echo "hdiutil create failed (attempt $attempt), retrying in $((attempt * 5)) s…" >&2
    sleep $((attempt * 5))
  done
  [[ -n "${SIGN_IDENTITY:-}" ]] && codesign --force --sign "$SIGN_IDENTITY" "$dmg"
fi

echo
echo "Done ($arch_label${ffdir:+, ffmpeg bundled}): $app"
[[ -n "$dmg" ]] && echo "Disk image: $dmg"
echo "Plain server: $out/cli"
echo "Install: drag it to /Applications (or open the .dmg and drag it onto Applications), then open it."
echo "It appears in the menu bar. The first launch turns on Start at Login (toggle it in the menu)."
[[ -z "$ffdir" ]] && echo "ffmpeg is not bundled: install it (brew install ffmpeg) or rebuild with --with-ffmpeg."
exit 0
