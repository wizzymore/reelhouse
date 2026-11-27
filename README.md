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
│ Tauri 3: system webview on   │  │ the server                   │
│ macOS/Windows, Chromium on   │
│ Linux; same web UI bundled   │  └──────────────────────────────┘
└──────────────────────────────┘
```

## Layout

| Path               | What                                                                          |
| ------------------ | ----------------------------------------------------------------------------- |
| `crates/api-types` | Types shared by server, client and UI (TypeScript generated with ts-rs)       |
| `crates/discovery` | mDNS announce/browse + UDP broadcast fallback                                 |
| `crates/media`     | ffprobe parsing, playback decisions, ffmpeg command lines, encoder detection  |
| `crates/library`   | SQLite storage, file-name parsing, folder scanning                            |
| `crates/server`    | The `reelhouse-server` binary                                                 |
| `web/`             | Svelte 5 UI, used by both the browser and the desktop app                     |
| `client/`          | Tauri 3 desktop app: system webview on macOS/Windows, CEF (Chromium) on Linux |

The UI is identical everywhere. `web/src/platform.ts` is the only place that knows whether it runs in a browser
(talk to the origin that served the page) or the desktop app (discover and remember a server).

## Requirements

- Rust 1.95+, Node 20+ and pnpm
- **ffmpeg and ffprobe** on the server's `PATH` (`brew install ffmpeg`, `apt install ffmpeg`, …)
- For the desktop app on Linux: the first build downloads the CEF (Chromium) binary distribution (~1 GB) into
  `~/.cache/tauri-cef`. macOS and Windows use the system webview and need nothing extra.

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
| `reelhouse-server autostart on\|off` | Start at login (macOS LaunchAgent, Windows per-user Run key, Linux XDG autostart).                                                               |
| `reelhouse-server run`               | Run in this terminal until Ctrl+C: no tray icon, no login item. Use this for development, Docker or systemd.                                     |

The tray menu has **Open Reelhouse** (the web UI in your browser), **Start at Login** and **Quit Reelhouse**.
On macOS it lives only in the menu bar (no Dock icon). On Linux it uses StatusNotifierItem over D-Bus (no GTK);
without a desktop session the server simply runs without a tray. The background server logs to
`reelhouse.log` in the data directory, and only accepts `stop` from the server machine itself. The login item
points at the binary you ran `start` (or `autostart on`) with, so run it from the build you intend to keep.

The server's build script builds the web UI (running `pnpm install` first if needed) and puts it in
`target/<profile>/web`, next to the binary, which is where the server serves it from. To ship the server, copy the
binary together with that `web/` folder. Set `REELHOUSE_SKIP_WEB_BUILD=1` to build without Node; `--web-dir`
serves a UI from any other folder.

Open the URL it prints (`http://reelhouse-<id>.local:7480`), go to **Settings → Add library** and pick a folder
on the server. Options (also as `REELHOUSE_*` environment variables): `--port`, `--name`, `--data-dir`,
`--web-dir`, `--hwaccel auto|none|videotoolbox|nvenc|qsv|vaapi`, `--no-discovery`.

Data (database, thumbnails, optimized copies) lives in the platform data directory, e.g.
`~/Library/Application Support/reelhouse` on macOS.

### Firewall

| Port      | Use                          |
| --------- | ---------------------------- |
| TCP 7480  | HTTP API, UI and streams     |
| UDP 5353  | mDNS discovery               |
| UDP 47481 | Broadcast discovery fallback |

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
| Linux    | Bundled Chromium (CEF)                 | **No.** Stock CEF is built without proprietary codecs             |

On Linux the server therefore transcodes H.264/HEVC live to **VP9/Opus WebM** (libvpx-vp9 manages ~13× realtime
at 720p on an M-series Mac; 4K will struggle). **Optimize with AV1/Opus** gives files the Linux app plays
directly. Building CEF with `proprietary_codecs=true ffmpeg_branding=Chrome` and pointing `CEF_PATH` at it
also fixes it, at the cost of a multi-hour Chromium build and taking on codec licensing yourself.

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
- The desktop app is on **Tauri 3 alpha**, since the CEF runtime (used on Linux) only exists there.
