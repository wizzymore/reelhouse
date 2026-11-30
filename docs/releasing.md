# Packaging and releases

## Making a release

1. Bump the version everywhere: `Cargo.toml` (`[workspace.package]`), `client/src-tauri/Cargo.toml`,
   `client/src-tauri/tauri.conf.json`, `client/package.json`, `web/package.json`, and `pkgver` in both
   `packaging/linux/*/PKGBUILD` (with `pkgrel=1`). Refresh the lockfiles: `cargo update -w`, also in
   `client/src-tauri`.
2. Commit as `Release X.Y.Z`, then tag and push: `git tag -a vX.Y.Z -m "Release X.Y.Z" && git push origin vX.Y.Z`.
3. `.github/workflows/package.yml` builds every package and creates a **draft** GitHub Release. A tag push drafts
   it only when every package job succeeded and every expected file is there.
4. Publish the draft. That makes it what the apps update to, what releases.eptic.ro offers, and what the Arch
   repository serves.

The workflow can also be run by hand (Actions → **Package → Run workflow**) to get the packages as run
artifacts, with any of them left out.

All jobs run on GitHub-hosted runners. The macOS jobs use Intel runners (`macos-26-intel`), because the Apple
Silicon pool is often full and jobs that wait 15 minutes for a runner are dropped. They cross-compile the arm64
server and the universal app. `ci.yml` builds on every push to `master` and saves the build caches the release
jobs restore (caches saved by a tag build can't be used by the next tag), so keep the two files in step.

## What a release contains

| File                                                                              | Contents                                                    |
| --------------------------------------------------------------------------------- | ----------------------------------------------------------- |
| `Reelhouse-Server-<v>-macos-arm64.dmg` / `-intel.dmg`                             | Reelhouse Server.app with ffmpeg + ffprobe                  |
| `Reelhouse-Server-<v>-macos-*.app.tar.gz`                                         | The same app, for self-update                               |
| `reelhouse-server-<v>-macos-arm64.tar.gz` / `-intel.tar.gz`                       | CLI server, web UI, ffmpeg + ffprobe                        |
| `reelhouse-server-<v>-windows-x64.zip`                                            | `reelhouse-server.exe` + launcher, web UI, ffmpeg + ffprobe |
| `Reelhouse-Server-<v>-windows-x64-setup.exe`                                      | Installer with the same contents                            |
| `Reelhouse_<v>-macos-universal.dmg` (+ `.app.tar.gz`, `.sig`)                     | Desktop app (Apple Silicon + Intel) and its signed update   |
| `Reelhouse_<v>_x64_en-US.msi`, `Reelhouse_<v>_x64-setup.exe` (+ `.sig`)           | Desktop app installers for Windows and their signatures     |
| `reelhouse-server-<v>-1-x86_64.pkg.tar.zst`, `reelhouse-<v>-1-x86_64.pkg.tar.zst` | Arch packages (server uses the system's ffmpeg)             |
| `reelhouse.db`, `reelhouse.files`                                                 | pacman repository database for the Arch packages            |
| `SHA256SUMS`                                                                      | Checksums, which the server's self-update verifies          |

Windows binaries link the C runtime statically (no Visual C++ Redistributable needed); the desktop installer
sets up WebView2 if missing. The bundled ffmpeg builds are GPL; see `licenses/FFMPEG.md`, shipped in the
packages too.

## How updates work

The server and the desktop app update from **releases.eptic.ro** (eptic-web's Worker, which serves the latest
_published_ GitHub release).

- **Server:** checks once a day. It downloads the package for its platform and install type (the `.app`, or the
  folder with the binary), verifies its SHA-256 against `SHA256SUMS`, swaps it in and restarts. Installing is
  accepted from the local network only. Development builds (run from a cargo `target/` folder) never update;
  `REELHOUSE_DISABLE_UPDATES=1` turns it off, `REELHOUSE_UPDATE_URL` points it elsewhere.
- **Desktop app:** Tauri's updater with signed packages. The public key is in `client/src-tauri/tauri.conf.json`;
  CI signs with the `TAURI_SIGNING_PRIVATE_KEY` secret.
- **Linux:** neither updates itself, since pacman owns the files. `releases/latest/download` always points at the
  latest published release, so each release's `reelhouse.db` makes it a pacman repository.

### The updater signing key

The desktop app only installs updates signed with the private key matching the public key it shipped with. **If
the key is lost, installed apps can never be updated again** (users would have to reinstall by hand), so it's
kept in three places, and never in this repository:

- 1Password: **Development** vault → **Reelhouse updater signing key (Tauri)**, with the `private key` and
  `public key` files attached. The key has an empty password.
- GitHub: the repository secret `TAURI_SIGNING_PRIVATE_KEY`, which CI uses. Secrets can't be read back, so this is
  not a backup.
- Locally: `~/.tauri/reelhouse-updater.key` (+ `.pub`). Only needed to sign updates outside CI.

Restore it from 1Password, or put it back into GitHub (e.g. for a new repository):

```sh
mkdir -p ~/.tauri
op read -n "op://Development/Reelhouse updater signing key (Tauri)/private key" > ~/.tauri/reelhouse-updater.key
op read -n "op://Development/Reelhouse updater signing key (Tauri)/public key" > ~/.tauri/reelhouse-updater.key.pub
gh secret set TAURI_SIGNING_PRIVATE_KEY -R wizzymore/reelhouse < ~/.tauri/reelhouse-updater.key
```

Don't generate a new key unless the old one is truly gone: apps signed against the old public key would reject
every update signed with a new one.

## Building packages locally

### macOS app

```sh
pnpm server:bundle                                   # target/release/bundle/Reelhouse Server.app
pnpm server:dmg                                      # …plus a .dmg with an Applications shortcut
scripts/bundle-macos-server.sh --with-ffmpeg --dmg   # self-contained: bundles static ffmpeg + ffprobe
```

More options: `--target aarch64-apple-darwin|x86_64-apple-darwin`, `--universal` (see the script's header). The app
starts the server in the menu bar (no Dock icon) and, on first launch, turns on start at login; opening it again
while it runs opens the web UI. It is ad-hoc signed; set `SIGN_IDENTITY="Developer ID Application: …"` to sign it
properly (then notarize the .dmg). The CLI works on the bundled binary too:
`"/Applications/Reelhouse Server.app/Contents/MacOS/reelhouse-server" status`.

### Windows installer

```powershell
scripts/package-windows-server.ps1               # build, fetch ffmpeg, zip + installer in dist/
scripts/package-windows-server.ps1 -NoInstaller  # only the zip
```

The installer needs [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`);
the script is `packaging/windows/reelhouse-server.iss`. It installs for the current user, without admin rights,
into `%LOCALAPPDATA%\Programs\Reelhouse Server` (so self-update can replace the files), adds a Start Menu
shortcut, and starts the server. Upgrading stops the running server first; uninstalling removes the login item but
keeps the library and settings (`%APPDATA%\reelhouse`).

`reelhouse-server.exe` is a console program so the CLI works in a terminal. The Start Menu shortcut and the login
item use `reelhouse-launcher.exe`, which starts it without a terminal window. All ffmpeg/ffprobe processes are
started with `CREATE_NO_WINDOW` (`media::command`).

### Arch Linux packages

`packaging/linux/` has a `PKGBUILD` for the server and one for the desktop app. They build from this checkout,
and need Rust (`cargo`) and Node 20+ with pnpm on your `PATH` besides `base-devel` (not declared, since they're
often installed outside pacman).

```sh
cd packaging/linux/arch        && makepkg -fsi && reelhouse-server restart   # server: reelhouse-server
cd packaging/linux/arch-client && makepkg -fsi                               # desktop app: reelhouse
```

Each builds into its own `src/` folder, so development builds in `target/` aren't touched. To rebuild the same
version, raise `pkgrel` so pacman treats it as an upgrade (back to 1 when the version changes). A package built
here is replaced by the repository's once that has a newer version.

| Package            | Installs                                                                                    | Depends on                                                   |
| ------------------ | ------------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| `reelhouse-server` | `/usr/lib/reelhouse/` (binary + `web/`), `/usr/bin/reelhouse-server`, app-menu entry, icons | `ffmpeg`                                                     |
| `reelhouse`        | `/usr/bin/reelhouse`, app-menu entry, icons                                                 | `webkit2gtk-4.1`, `gst-plugins-{base,good,bad}`, `gst-libav` |

`sudo pacman -R reelhouse-server reelhouse` uninstalls; the library and settings (`~/.local/share/reelhouse`) and
the login item (`~/.config/autostart/reelhouse-server.desktop`, remove it with `reelhouse-server autostart off`
first) stay.
