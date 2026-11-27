#!/usr/bin/env bash
# Package the server as "Reelhouse Server.app" (and optionally a .dmg), so it
# can be installed like Plex Media Server: drag it to Applications, open it,
# and it lives in the menu bar. Optional: the plain `reelhouse-server` binary
# keeps working as before.
#
#   scripts/bundle-macos-server.sh          # -> target/release/bundle/Reelhouse Server.app
#   scripts/bundle-macos-server.sh --dmg    # also Reelhouse-Server-<version>.dmg
#
# Signing: ad-hoc by default (runs on this Mac; other Macs need to right-click
# > Open the first time). Set SIGN_IDENTITY="Developer ID Application: …" to
# sign with your certificate (then notarize the .dmg with `xcrun notarytool`).
set -euo pipefail

[[ "$(uname)" == "Darwin" ]] || { echo "macOS only" >&2; exit 1; }
cd "$(dirname "$0")/.."

make_dmg=false
[[ "${1:-}" == "--dmg" ]] && make_dmg=true

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
out=target/release/bundle
app="$out/Reelhouse Server.app"

echo "Building reelhouse-server $version (release)…"
cargo build --release -p reelhouse-server

echo "Assembling $app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/reelhouse-server "$app/Contents/MacOS/reelhouse-server"
cp -R target/release/web "$app/Contents/Resources/web"
cp client/src-tauri/icons/icon.icns "$app/Contents/Resources/AppIcon.icns"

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

if $make_dmg; then
  dmg="$out/Reelhouse-Server-$version.dmg"
  staging=$(mktemp -d)
  trap 'rm -rf "$staging"' EXIT
  cp -R "$app" "$staging/"
  ln -s /Applications "$staging/Applications"
  rm -f "$dmg"
  hdiutil create -quiet -volname "Reelhouse Server" -srcfolder "$staging" -ov -format UDZO "$dmg"
  [[ -n "${SIGN_IDENTITY:-}" ]] && codesign --force --sign "$SIGN_IDENTITY" "$dmg"
  echo "Disk image: $dmg"
fi

cat <<EOF

Done: $app
Install: drag it to /Applications (or open the .dmg and drag it onto Applications), then open it.
It appears in the menu bar. The first launch turns on Start at Login (toggle it in the menu).
Requires ffmpeg on the Mac (brew install ffmpeg).
EOF
