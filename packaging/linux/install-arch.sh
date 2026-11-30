#!/usr/bin/env bash
# Install the newest Arch packages built in packaging/linux/arch (server) and
# packaging/linux/arch-client (desktop app) with pacman, then restart the
# background server so it runs the new version. Build them first with
# `makepkg -f` in each folder (raise pkgrel when rebuilding the same version).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"

newest() {
  ls -t "$here/$1"/"$2"-[0-9]*.pkg.tar.zst 2>/dev/null | head -n1
}

server="$(newest arch reelhouse-server)"
client="$(newest arch-client reelhouse)"
if [[ -z "$server" || -z "$client" ]]; then
  echo "No packages found: run makepkg -f in packaging/linux/arch and packaging/linux/arch-client first." >&2
  exit 1
fi

echo "Installing $(basename "$server") and $(basename "$client")"
sudo pacman -U "$server" "$client"
reelhouse-server restart
