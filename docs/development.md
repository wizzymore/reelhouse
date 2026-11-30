# Development

```
┌──────────────────────────── server PC ────────────────────────────┐
│ reelhouse-server (axum)                                            │
│  ├─ library scanner + file watcher ──► SQLite                      │
│  ├─ ffprobe / ffmpeg: probe, thumbnails, remux, transcode, optimize│
│  ├─ HTTP API, range requests, live fMP4/WebM streams, HLS, WebVTT  │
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

| Path               | What                                                                         |
| ------------------ | ---------------------------------------------------------------------------- |
| `crates/api-types` | Types shared by server, client and UI (TypeScript generated with ts-rs)      |
| `crates/discovery` | mDNS announce/browse + UDP broadcast fallback                                |
| `crates/media`     | ffprobe parsing, playback decisions, ffmpeg command lines, encoder detection |
| `crates/library`   | SQLite storage, file-name parsing, folder scanning, migrations               |
| `crates/server`    | The `reelhouse-server` binary (API, streaming, HLS, DLNA, tray, updates)     |
| `web/`             | Svelte 5 UI, used by both the browser and the desktop app                    |
| `client/`          | Tauri 3 desktop app using the system webview                                 |

The UI is identical everywhere. `web/src/platform.ts` is the only place that knows whether it runs in a browser
(talk to the origin that served the page) or the desktop app (discover and remember a server).

## Requirements

- Rust 1.95+, Node 20+ and pnpm
- ffmpeg and ffprobe on the server's `PATH` (`brew install ffmpeg`, `apt install ffmpeg`, …). The server always
  prefers an ffmpeg next to its own binary, which is how the packages ship it.
- For the desktop app on Linux: the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/#linux)
  (WebKitGTK 4.1 dev packages), and the GStreamer plugins listed under [Video in the desktop
  app](#video-in-the-desktop-app).

## Server

```sh
cargo run -p reelhouse-server -- run   # in this terminal, no tray
pnpm server:restart                    # release build, then restart the background server
```

The server's build script builds the web UI (running `pnpm install` first if needed) into
`target/<profile>/web`, next to the binary, which is where it serves it from. `REELHOUSE_SKIP_WEB_BUILD=1` builds
without Node; `--web-dir` serves a UI from another folder.

The background server logs to `reelhouse.log` in its data directory (e.g. `~/Library/Application
Support/reelhouse`, `~/.local/share/reelhouse`, `%APPDATA%\reelhouse`) and only accepts `stop` from the machine
itself. The login item points at the binary you started, so start the build you intend to keep. On Linux the tray
uses StatusNotifierItem over D-Bus; without a desktop session the server runs without one.

### Database

`reelhouse.db` (SQLite) is migrated on start by the versioned migrations in `crates/library/src/migrations.rs`
(how to add one is at the top of that file). Before migrating, the server saves a copy as
`reelhouse.db.backup-v<old version>`. A database written by a newer version is refused, so going back to an older
release means restoring that backup.

## UI

```sh
cargo run -p reelhouse-server -- run   # API on :7480
pnpm web:dev                           # UI on http://localhost:5480, /api proxied to :7480
pnpm check                             # format, lint and type-check (Vite+, then svelte-check)
pnpm fix                               # apply formatting and lint fixes
cargo test -p api-types                # regenerate web/src/api/gen/*.ts after changing api-types
```

The JS toolchain is [Vite+](https://viteplus.dev), pinned through the pnpm catalog in `pnpm-workspace.yaml`.
Styling is Tailwind v4: theme colours are in `web/src/app.css`, and the reusable pieces (`Button`, `Icon`, `Menu`,
…) are in `web/src/lib/ui`, with their class variants in `web/src/lib/ui/variants.ts`.

In the video player, **Ctrl+Alt+Shift+D** shows streaming diagnostics: the server's playback decision, buffered
ranges, frame counters and the last media events.

## Desktop app

```sh
pnpm client:dev     # development (starts the UI dev server too)
pnpm client:build   # installers / app bundles in client/src-tauri/target/release/bundle
```

On first launch the app searches the LAN. If it finds exactly one server it connects right away; otherwise you
pick one. It remembers the server's **id**, not its address. A manual address field exists for networks that
block multicast and broadcast. The macOS app declares `NSLocalNetworkUsageDescription` and the `_reelhouse._tcp`
Bonjour service (`client/src-tauri/Info.plist`), so macOS asks once for Local Network access.

The app is on **Tauri 3 alpha** (chosen earlier for its bundled-Chromium runtime, no longer used).

### Video in the desktop app

| Platform | Engine                                 | H.264 / HEVC / AAC                                                |
| -------- | -------------------------------------- | ----------------------------------------------------------------- |
| macOS    | WKWebView (system)                     | Yes, hardware decoding, HDR included. Live streams arrive as HLS. |
| Windows  | WebView2 (system, Chromium-based Edge) | H.264/AAC yes; HEVC if the HEVC Video Extensions are installed    |
| Linux    | WebKitGTK (system) via GStreamer       | Yes, with the GStreamer plugins below                             |

On Linux the codecs come from GStreamer plugin packages:

- **Debian / Ubuntu:** `gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav`
- **Arch:** `gst-plugins-good gst-plugins-bad gst-libav` (the `reelhouse` package depends on them)
- **Fedora:** `gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav`; enable RPM Fusion
  for H.264/HEVC

Whatever is missing, the player reports it and the server transcodes instead.

## How playback is decided

The player reports what it can decode (`web/src/caps.ts`), and the server picks the cheapest option
(`crates/media/src/decide.rs`):

1. **Direct play.** The file is served as-is with HTTP range requests and native seeking.
2. **Remux.** Streams are copied into fragmented MP4 or WebM (e.g. MKV → MP4).
3. **Audio conversion.** Video is copied and the audio is re-encoded (DTS/TrueHD/AC-3/E-AC-3 → AAC or Opus).
4. **Transcode.** Video is encoded with hardware when available (VideoToolbox, NVENC, QSV, VAAPI), otherwise
   x264 / libvpx-vp9 / SVT-AV1.

Options 2–4 are live streams that start at the seek point. Players with HLS get them as HLS
(`crates/server/src/hls.rs`): natively in Safari and the macOS app (Apple's player rejects progressive streams
without byte ranges), through hls.js elsewhere, which keeps about 4 minutes buffered (a plain `<video src>` only
gets what the browser reads ahead, ~2 s in Chrome). Others get a progressive stream. Seeking within what's
buffered or already produced stays in the stream; further away, the stream restarts. HLS sessions are keyed by
URL and stopped after 60 s idle.

**HDR.** When an HDR video has to be encoded, it stays HDR as 10-bit AV1 if the player decodes AV1 and a
hardware AV1 encoder passed a 10-bit test at startup (colour tags written explicitly, PQ or HLG). Otherwise it
is tone-mapped to SDR (BT.709): on the GPU with libplacebo (Vulkan, BT.2390) if a test frame goes through it,
else on the CPU with zscale, capped at 1080p to stay real time. `decide::hdr_for` makes the choice, both when
deciding and when a stream URL is turned back into a plan. To see what a machine supports:
`cargo test -p media -- --ignored --nocapture detect`.

**Optimize** (per item) writes a browser-friendly copy in the background so later playback is always direct:
H.264/AAC MP4 or AV1/Opus WebM.

## DLNA

The server is also a DLNA media server (`crates/server/src/dlna/`). TVs get the original file, untouched, with
byte-range seeking. Audiobook parts are UPnP `audioBook` items with their author. TVs that subscribe to events
(UPnP GENA) are told when the library changes and when the server restarts, so they reload their folder lists.
Playback position and subtitle choices on a TV are the TV's own, not synced with Reelhouse.

## Not done yet

- No authentication (see the README's limitations).
- Image subtitles (PGS/VobSub) need burn-in. Dolby Vision and HDR10+ dynamic metadata are dropped when
  transcoding (they play as HDR10).
- No trickplay previews on the seek bar.
- Renaming the server updates the API immediately; mDNS picks the new name up on restart.
