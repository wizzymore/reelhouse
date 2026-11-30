# Reelhouse

A local-network media server written in Rust, with a desktop client that finds the server on its own, and a
browser UI that is the same app.

```
┌──────────────────────────── server PC ────────────────────────────┐
│ reelhouse-server (axum)                                            │
│  ├─ library scanner + file watcher ──► SQLite                      │
│  ├─ ffprobe / ffmpeg: probe, thumbnails, remux, transcode, optimize│
│  ├─ HTTP API, range requests, live fMP4/WebM streams, WebVTT       │
│  ├─ serves the web UI at http://reelhouse-<id>.local:7480          │
│  └─ announces itself: mDNS (_reelhouse._tcp) + UDP broadcast reply │
└────────────────────────────────────────────────────────────────────┘
         ▲ discovery                       ▲ HTTP
┌────────┴──────── any PC ─────┐  ┌────────┴──── any browser ───┐
│ Reelhouse desktop app        │  │ the same web UI, served by   │
│ Tauri 3 + system webview,    │  │ the server                   │
│ same web UI bundled          │  └──────────────────────────────┘
└──────────────────────────────┘
```

## Layout

| Path               | What                                                                         |
| ------------------ | ---------------------------------------------------------------------------- |
| `crates/api-types` | Types shared by server, client and UI (TypeScript generated with ts-rs)      |
| `crates/discovery` | mDNS announce/browse + UDP broadcast fallback                                |
| `crates/media`     | ffprobe parsing, playback decisions, ffmpeg command lines, encoder detection |
| `crates/library`   | SQLite storage, file-name parsing, folder scanning                           |
| `crates/server`    | The `reelhouse-server` binary                                                |
| `web/`             | Svelte 5 UI, used by both the browser and the desktop app                    |
| `client/`          | Tauri 3 desktop app using the system webview                                 |

The UI is identical everywhere. `web/src/platform.ts` is the only place that knows whether it runs in a browser
(talk to the origin that served the page) or the desktop app (discover and remember a server).

## Requirements

- Rust 1.95+, Node 20+ and pnpm
- **ffmpeg and ffprobe** on the server's `PATH` (`brew install ffmpeg`, `apt install ffmpeg`, …) when running
  from source. Packaged builds (below) include them.
- For the desktop app on Linux: the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/#linux)
  (WebKitGTK 4.1 dev packages) to build, and the GStreamer plugins below to play video.

## Run the server

```sh
cargo build --release -p reelhouse-server
./target/release/reelhouse-server          # start in the background, then return
```

Like Plex, the server runs in the background with a menu bar / tray icon:

| Command                              | What it does                                                                                                                                     |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `reelhouse-server` (or `start`)      | Starts the background server and returns; you can close the terminal. The first start also turns on start at login. `--no-autostart` skips that. |
| `reelhouse-server stop` / `status`   | Stop it / show whether it's running, its URL, the login setting and the log path.                                                                |
| `reelhouse-server autostart on\|off` | Start at login (macOS LaunchAgent, Windows per-user Run key via `reelhouse-launcher.exe`, Linux XDG autostart).                                  |
| `reelhouse-server run`               | Run in this terminal until Ctrl+C: no tray icon, no login item. Use this for development, Docker or systemd.                                     |

The tray menu has **Open Reelhouse** (the web UI in your browser), **Start at Login** and **Quit Reelhouse**.
On macOS it lives only in the menu bar (no Dock icon). On Linux it uses StatusNotifierItem over D-Bus (no GTK);
without a desktop session the server simply runs without a tray. The background server logs to
`reelhouse.log` in the data directory, and only accepts `stop` from the server machine itself. The login item
points at the binary you ran `start` (or `autostart on`) with, so run it from the build you intend to keep.

**After changing the code**, rebuild and restart the background server in one go:

```sh
pnpm server:restart     # cargo build --release, then `reelhouse-server restart` (stop if running, start)
```

### Optional: install as a macOS app

```sh
pnpm server:bundle      # target/release/bundle/Reelhouse Server.app
pnpm server:dmg         # …plus a .dmg with an Applications shortcut
scripts/bundle-macos-server.sh --with-ffmpeg --dmg   # self-contained: bundles static ffmpeg + ffprobe
```

More options: `--target aarch64-apple-darwin|x86_64-apple-darwin`, `--universal` (see the script's header).

Drag **Reelhouse Server.app** to Applications and open it: it starts the server in the menu bar (no Dock icon,
no terminal) and, on first launch, turns on start at login. Opening it again while it runs opens the web UI. The
bundle carries the web UI and the Local Network permission text; with `--with-ffmpeg` it also carries ffmpeg
(otherwise it uses the system's, e.g. `brew install ffmpeg`). The server always prefers an ffmpeg sitting next
to its own binary. It is ad-hoc signed, so on other Macs the first open is blocked ("Not Opened"): click **Done**, then **System
Settings → Privacy & Security → Open Anyway**. Set
`SIGN_IDENTITY="Developer ID Application: …"` to sign it properly (then notarize the .dmg). The CLI commands
above work on the bundled binary too: `"/Applications/Reelhouse Server.app/Contents/MacOS/reelhouse-server" status`.

### Optional: Windows installer

```powershell
scripts/package-windows-server.ps1               # build, fetch ffmpeg, zip + installer in dist/
scripts/package-windows-server.ps1 -NoInstaller  # only the zip
```

The installer needs [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`);
the script is `packaging/windows/reelhouse-server.iss`. It installs for the current user, without admin rights,
into `%LOCALAPPDATA%\Programs\Reelhouse Server` (so self-update can replace the files), adds a Start Menu
shortcut, and starts the server when it finishes. Upgrading stops the running server first; uninstalling also
removes the login item but keeps the library and settings (`%APPDATA%\reelhouse`).

`reelhouse-server.exe` is a console program so the CLI works in a terminal. The Start Menu shortcut and the login
item use `reelhouse-launcher.exe` instead, which starts it without a terminal window (or opens the web UI when
it's already running). All ffmpeg/ffprobe processes are started with `CREATE_NO_WINDOW` (`media::command`).

### Arch Linux: install from the Reelhouse repository

Every release is also a pacman repository (`reelhouse.db` next to the packages), and GitHub's
`releases/latest/download` address always points at the latest _published_ release. Add it to
`/etc/pacman.conf` once:

```ini
[reelhouse]
SigLevel = Optional TrustAll
Server = https://github.com/wizzymore/reelhouse/releases/latest/download
```

```sh
sudo pacman -Sy reelhouse-server reelhouse   # install
sudo pacman -Syu                             # upgrade, along with the rest of the system
reelhouse-server restart                     # after an upgrade: run the new server
```

The packages aren't signed (hence `SigLevel = Optional TrustAll`): pacman trusts what it downloads over HTTPS
from GitHub. A copy built from a checkout (below) is replaced by the repository's once that has a newer version.

### Optional: Arch Linux packages from a checkout

`packaging/linux/` has a `PKGBUILD` for the server and one for the desktop app. They build from this checkout
(not from a release download), so clone the repository first. Besides `base-devel` you need Rust (`cargo`), and
Node 20+ with pnpm on your `PATH`; they aren't declared as build dependencies because they're often installed
outside pacman (e.g. Vite+).

```sh
cd packaging/linux/arch          && makepkg -si   # server: reelhouse-server
cd packaging/linux/arch-client   && makepkg -si   # desktop app: reelhouse
```

`makepkg` runs the PKGBUILD's `build()` (cargo / `tauri build --no-bundle`, into the package's own `src/`
folder, so development builds in `target/` aren't touched), stages the files under `pkg/`, writes
`<name>-<version>-<rel>-x86_64.pkg.tar.zst` and, with `-i`, installs it with pacman (which asks for sudo and pulls
in the runtime dependencies). `-s` installs missing build dependencies first.

| Package            | Installs                                                                                    | Depends on                                                   |
| ------------------ | ------------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| `reelhouse-server` | `/usr/lib/reelhouse/` (binary + `web/`), `/usr/bin/reelhouse-server`, app-menu entry, icons | `ffmpeg`                                                     |
| `reelhouse`        | `/usr/bin/reelhouse`, app-menu entry, icons                                                 | `webkit2gtk-4.1`, `gst-plugins-{base,good,bad}`, `gst-libav` |

After installing, start the server once with `reelhouse-server` (or **Reelhouse Server** in the app menu, which
also opens the web UI when it already runs). The first start turns on start at login; if a development build
started first, point it at the installed copy with `reelhouse-server autostart on`. Open **Reelhouse** from the
app menu for the desktop app.

Neither updates itself on Linux. To upgrade after pulling changes, rebuild and reinstall, then restart the server:

```sh
cd packaging/linux/arch        && makepkg -fsi && reelhouse-server restart
cd packaging/linux/arch-client && makepkg -fsi
```

`pkgver` comes from `Cargo.toml`. Rebuilding the same version: raise `pkgrel` in the PKGBUILD so pacman treats it
as an upgrade; set it back to 1 when the version changes. `sudo pacman -R reelhouse-server reelhouse`
uninstalls; the library and settings (`~/.local/share/reelhouse`) and the login item
(`~/.config/autostart/reelhouse-server.desktop`, remove it with `reelhouse-server autostart off` first) stay.

### Updates

Both the server and the desktop app update themselves from **releases.eptic.ro** (eptic-web's Worker, which
serves the latest _published_ GitHub release of this repo). Nothing installs without asking:

- **Server**: checks once a day. When there's a newer release, the tray shows **Install Update vX…**, the web UI's
  Settings shows it, and `reelhouse-server update` installs it (`--check` only checks). It downloads the package
  for its platform and install type (the `.app`, or the folder with the binary), verifies its SHA-256, swaps it in
  and restarts. Installing is accepted from the local network (not from public addresses). Development builds (run from a cargo
  `target/` folder) never update; `REELHOUSE_DISABLE_UPDATES=1` turns it off, `REELHOUSE_UPDATE_URL` points it
  elsewhere.
- **Desktop app**: Tauri's updater with signed packages. Settings shows **Install & restart** when there's a
  newer version. The public key is in `client/src-tauri/tauri.conf.json`; CI signs with the
  `TAURI_SIGNING_PRIVATE_KEY` secret.
- **Linux**: neither updates itself: pacman owns the installed files. With the Reelhouse repository in
  `pacman.conf` (above), `sudo pacman -Syu` upgrades both; otherwise install a newer Arch package from the
  release (or rebuild it) with `pacman -U`.

#### The updater signing key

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

### Release packages (GitHub Actions)

`.github/workflows/package.yml` builds installable packages for **macOS, Windows and Arch Linux**. Run it from
the Actions tab (**Package → Run workflow**) to get them as run artifacts, or push a tag (`git tag v0.2.0 && git
push origin v0.2.0`) to also get a **draft GitHub Release** with all of them:

| Package                                                      | Contents                                                    |
| ------------------------------------------------------------ | ----------------------------------------------------------- |
| `Reelhouse-Server-<v>-macos-arm64.dmg` / `-intel.dmg`        | Reelhouse Server.app with ffmpeg + ffprobe                  |
| `reelhouse-server-<v>-macos-arm64.tar.gz` / `-intel.tar.gz`  | CLI server, web UI, ffmpeg + ffprobe                        |
| `reelhouse-server-<v>-windows-x64.zip`                       | `reelhouse-server.exe` + launcher, web UI, ffmpeg + ffprobe |
| `Reelhouse-Server-<v>-windows-x64-setup.exe`                 | Installer with the same contents (see above)                |
| `Reelhouse_<v>-macos-universal.dmg`                          | Desktop app (Apple Silicon + Intel)                         |
| `Reelhouse_<v>_x64_en-US.msi`, `Reelhouse_<v>_x64-setup.exe` | Desktop app installers for Windows                          |
| `reelhouse-server-<v>-1-x86_64.pkg.tar.zst`                  | Arch server package (uses the system's ffmpeg)              |
| `reelhouse-<v>-1-x86_64.pkg.tar.zst`                         | Arch desktop app package                                    |
| `reelhouse.db`, `reelhouse.files`                            | pacman repository database for the two Arch packages        |

The server packages need nothing else installed. Windows binaries link the C runtime statically (no Visual C++
Redistributable needed); the Windows desktop installer sets up WebView2 if missing. HEVC playback in the Windows
app needs Microsoft's HEVC Video Extensions. The bundled ffmpeg builds are GPL; see `licenses/FFMPEG.md` (shipped
in the packages too). Nothing is code-signed yet.

The server's build script builds the web UI (running `pnpm install` first if needed) and puts it in
`target/<profile>/web`, next to the binary, which is where the server serves it from. To ship the server, copy the
binary together with that `web/` folder. Set `REELHOUSE_SKIP_WEB_BUILD=1` to build without Node; `--web-dir`
serves a UI from any other folder.

Open the URL it prints (`http://reelhouse-<id>.local:7480`), go to **Settings → Add library** and pick a folder
on the server. Options (also as `REELHOUSE_*` environment variables): `--port`, `--name`, `--data-dir`,
`--web-dir`, `--hwaccel auto|none|videotoolbox|nvenc|qsv|vaapi`, `--no-discovery`.

### Library types

| Type           | Folder layout (tags win when present)                     | In the UI                                   |
| -------------- | --------------------------------------------------------- | ------------------------------------------- |
| **Movies**     | `Title (Year).mkv`, any folders                           | Poster grid, player                         |
| **TV shows**   | `Show/Season 1/Show S01E02.mkv`                           | Show → seasons → episodes                   |
| **Music**      | `Artist/Album/[CD2/]01 - Title.flac`                      | Albums, track list, player bar with a queue |
| **Audiobooks** | `Author/Book.m4b`, `Author/Book/Part 01.mp3`, or `Book/…` | Books with progress, chapters, resume       |

Music and audiobooks read the files' tags (title, artist, album, album artist, track, disc, year) and use the
embedded cover, else `cover.jpg`/`folder.jpg` (or the only image) in the folder. Audio plays directly when the
browser handles the format (MP3, FLAC, AAC/M4A, Ogg/Opus, WAV…), otherwise it's converted to AAC or Opus on the
fly (ALAC in Chrome, WMA, APE…). The player bar keeps playing while you browse. Audiobooks also get chapter
navigation (from `.m4b` chapters), ±15/30 s skips, speed (0.75–2×), a sleep timer (minutes or end of chapter),
and save the listening position per part, so **Resume** continues where you left off on any device and books in
progress show under **Continue** on Home.

Data (database, thumbnails, optimized copies) lives in the platform data directory, e.g.
`~/Library/Application Support/reelhouse` on macOS.

The database (`reelhouse.db`, SQLite) is migrated on start by the versioned migrations in
`crates/library/src/migrations.rs` (how to add one is at the top of that file). Before migrating, the server saves
a copy as `reelhouse.db.backup-v<old version>`. A database written by a newer version is refused, so going back
to an older release means restoring that backup.

### Firewall

| Port      | Use                          |
| --------- | ---------------------------- |
| TCP 7480  | HTTP API, UI and streams     |
| UDP 5353  | mDNS discovery               |
| UDP 47481 | Broadcast discovery fallback |
| UDP 1900  | DLNA / SSDP discovery        |

## Watching on a TV (DLNA)

Reelhouse is also a **DLNA media server**, so TVs (LG, Samsung, Sony…), consoles and other DLNA players find it
on the network without installing anything. On an LG TV it shows up as a source (e.g. **Home → Media Player**, or
the input / connected-devices list) named after the server. Browse **Movies**, **Shows → show → season**,
**Music/Audiobooks → album or book** or **Recently Added**, and play. Audiobook parts are sent as UPnP
`audioBook` items with their author, so players that know audiobooks treat them as such. Some TVs list audio only
in their Music section, not under Videos or All.

TVs that subscribe to events (UPnP GENA) are told when the library changes (after a scan, a library edit or
removal) and when the server restarts, so they reload their folder lists instead of showing cached ones.

The TV gets the **original file**, untouched, with byte-range seeking, and plays it with its own decoder: 4K, HDR10,
Dolby Vision and Dolby Digital Plus work as well as the TV supports them. Subtitles inside the file are handled
by the TV's player. Playback position and subtitle choices are the TV's own (not synced with Reelhouse).

DLNA has no login: anyone on the network can browse it, as with the web UI. Turn it off with `--no-dlna` (or
`REELHOUSE_NO_DLNA=1`). The code is in `crates/server/src/dlna/`.

## Run the desktop app

```sh
pnpm install
pnpm client:dev     # development (starts the UI dev server too)
pnpm client:build   # installers / app bundles in client/src-tauri/target/release/bundle
```

On first launch the app searches the LAN. If it finds exactly one server it connects right away; otherwise you
pick one. It remembers the server's **id**, not its address, so a server that changes IP is found again
automatically. A manual address field exists for networks that block multicast and broadcast.

## UI development

```sh
cargo run -p reelhouse-server -- run # API on :7480, in this terminal
pnpm web:dev                         # UI on http://localhost:5480, /api proxied to :7480
pnpm check                           # Vite+ format/lint/type-check, then svelte-check
pnpm fix                             # apply formatting and lint fixes
cargo test -p api-types              # regenerate web/src/api/gen/*.ts after changing api-types
```

The JS toolchain is [Vite+](https://viteplus.dev) (`vp dev`, `vp build`, `vp check`), pinned through the pnpm
catalog in `pnpm-workspace.yaml`. Styling is Tailwind v4: theme colors are in `web/src/app.css`, and the
reusable pieces (`Button`, `Input`, `Select`, `Card`, `Badge`, `Menu`, …) are Svelte components in
`web/src/lib/ui`, with their class variants (class-variance-authority) in `web/src/lib/ui/variants.ts`.

## How playback is decided

The player reports what it can decode (`web/src/caps.ts`, using `MediaSource.isTypeSupported`). The server
then picks the cheapest option (`crates/media/src/decide.rs`):

1. **Direct play.** The file is served as-is with HTTP range requests and native seeking.
2. **Remux.** Streams are copied into fragmented MP4 or WebM (e.g. MKV → MP4). Players with native HLS
   (Safari, the macOS app) get it as HLS instead (`crates/server/src/hls.rs`), because Apple's player rejects
   progressive streams without byte ranges. HLS sessions are keyed by URL and stopped after 60 s idle.
3. **Audio conversion.** Video is copied and the audio is re-encoded (DTS/TrueHD/AC-3 → AAC or Opus).
4. **Transcode.** Video is encoded with hardware when available (VideoToolbox, NVENC, QSV, VAAPI), otherwise
   x264 / libvpx-vp9 / SVT-AV1. Seeking restarts the stream at the new position.

**Optimize** (per item) writes a browser-friendly copy in the background so later playback is always direct.
The two profiles are H.264/AAC MP4 and AV1/Opus WebM.

## Desktop app: which engine plays video

| Platform | Engine                                 | H.264 / HEVC / AAC                                                |
| -------- | -------------------------------------- | ----------------------------------------------------------------- |
| macOS    | WKWebView (system)                     | Yes, hardware decoding, HDR included. Live streams arrive as HLS. |
| Windows  | WebView2 (system, Chromium-based Edge) | H.264/AAC yes; HEVC if the HEVC Video Extensions are installed    |
| Linux    | WebKitGTK (system) via GStreamer       | Yes, with the GStreamer plugins below                             |

WebKitGTK plays video through GStreamer, so on Linux the codecs come from its plugin packages:

- **Debian / Ubuntu:** `gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav` (the `.deb`
  depends on them, so installing it pulls them in).
- **Arch:** `gst-plugins-good gst-plugins-bad gst-libav` (the `reelhouse` package depends on them).
- **Fedora:** `gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav`; Fedora's own builds
  leave out H.264/HEVC, so enable RPM Fusion for those.
- **AppImage:** bundles the GStreamer plugins of the machine it was built on.

Whatever is missing, the player reports it and the server transcodes instead.

The macOS app declares `NSLocalNetworkUsageDescription` and the `_reelhouse._tcp` Bonjour service
(`client/src-tauri/Info.plist`), so macOS asks once for Local Network access.

## Not done yet

- **No authentication.** Anyone on the LAN can use the server, including `/api/fs`, which lists the server's
  folders so you can pick library paths. Don't expose port 7480 to the internet.
- No online metadata (posters, descriptions). Titles come from file and folder names; thumbnails come from
  the video.
- Image subtitles (PGS/VobSub) are listed but not shown (that needs burn-in). HDR is converted to 8-bit
  without tone mapping when transcoding.
- No trickplay previews on the seek bar.
- Renaming the server updates the API immediately; mDNS picks the new name up on restart.
- The desktop app is on **Tauri 3 alpha** (chosen earlier for its bundled-Chromium runtime, no longer used).
