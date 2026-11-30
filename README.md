# Reelhouse

A media server for your home network, written in Rust. Point it at your movies, TV shows, music and
audiobooks, and watch them in any browser, in the desktop app, or on your TV.

[![Latest release](https://img.shields.io/github/v/release/wizzymore/reelhouse)](https://github.com/wizzymore/reelhouse/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

## Features

- **Movies, TV shows, music and audiobooks**, with posters and details from TMDB, MusicBrainz and Open Library
- **Plays anything:** direct play when the device can, otherwise remuxed or transcoded on the fly (hardware
  encoding with VideoToolbox, NVENC, QSV or VAAPI); 4K HDR stays 4K HDR, or is tone-mapped on the GPU
- **Resume anywhere:** progress, subtitle and audio choices follow you across devices; shows remember your
  subtitles from episode to episode
- **Desktop app** for macOS, Windows and Linux that finds the server on its own
- **DLNA server**: TVs and consoles see it with nothing to install, and play the original file
- **Runs quietly** in the menu bar / tray, starts at login, and updates itself

## Install

Download the server and (optionally) the desktop app from the
[latest release](https://github.com/wizzymore/reelhouse/releases/latest).

| Platform   | Server                                                               | Desktop app                           |
| ---------- | -------------------------------------------------------------------- | ------------------------------------- |
| macOS      | `Reelhouse-Server-…-macos-arm64.dmg` (Apple Silicon) or `-intel.dmg` | `Reelhouse_…-macos-universal.dmg`     |
| Windows    | `Reelhouse-Server-…-windows-x64-setup.exe`                           | `Reelhouse_…_x64-setup.exe` or `.msi` |
| Arch Linux | `reelhouse-server` from the pacman repository (below)                | `reelhouse` from the same repository  |

The server packages include ffmpeg. Nothing is code-signed yet: macOS blocks the first open (**System Settings
→ Privacy & Security → Open Anyway**), and Windows SmartScreen needs **More info → Run anyway**.

**Arch Linux:** every release is also a pacman repository. Add it to `/etc/pacman.conf` once:

```ini
[reelhouse]
SigLevel = Optional TrustAll
Server = https://github.com/wizzymore/reelhouse/releases/latest/download
```

```sh
sudo pacman -Sy reelhouse-server reelhouse
```

The packages aren't signed; pacman trusts what it downloads over HTTPS from GitHub.

## Getting started

1. Start the server: open **Reelhouse Server** (or run `reelhouse-server`). It lives in the menu bar / tray and
   starts at login from then on.
2. Open the web UI from the tray (**Open Reelhouse**), or go to `http://reelhouse-<id>.local:7480`.
3. **Settings → Add library**, and pick a folder on the server.

Name your files like this (tags inside the files win when present):

| Library    | Layout                                                    |
| ---------- | --------------------------------------------------------- |
| Movies     | `Title (Year).mkv`, any folders                           |
| TV shows   | `Show/Season 1/Show S01E02.mkv`                           |
| Music      | `Artist/Album/[CD2/]01 - Title.flac`                      |
| Audiobooks | `Author/Book.m4b`, `Author/Book/Part 01.mp3`, or `Book/…` |

The desktop app finds servers on the network by itself and remembers yours even if its address changes.

### Command line

| Command                              | What it does                                                       |
| ------------------------------------ | ------------------------------------------------------------------ |
| `reelhouse-server`                   | Start in the background (first start also turns on start at login) |
| `reelhouse-server stop` / `status`   | Stop it / show its URL, login setting and log path                 |
| `reelhouse-server restart`           | Restart, e.g. after an upgrade on Linux                            |
| `reelhouse-server autostart on\|off` | Start at login or not                                              |
| `reelhouse-server update [--check]`  | Install (or check for) a newer release                             |
| `reelhouse-server run`               | Run in the terminal, without tray or login item (Docker, systemd)  |

Options, also as `REELHOUSE_*` environment variables: `--port`, `--name`, `--data-dir`,
`--hwaccel auto|none|videotoolbox|nvenc|qsv|vaapi`, `--no-discovery`, `--no-dlna`.

## Updates

The server checks once a day and shows **Install Update** in the tray and in Settings; the desktop app offers
**Install & restart** in Settings. Nothing installs without asking. On Arch Linux, pacman owns the files, so
`sudo pacman -Syu` upgrades Reelhouse (then `reelhouse-server restart`).

## Watching on a TV

Reelhouse is also a DLNA media server. TVs (LG, Samsung, Sony…) and consoles list it as a source, e.g. LG's
**Home → Media Player**. They get the original file and play it with their own decoder, so 4K, HDR and Dolby
formats work as well as the TV supports them. Turn it off with `--no-dlna`.

## Network

| Port      | Use                          |
| --------- | ---------------------------- |
| TCP 7480  | Web UI, API and streams      |
| UDP 5353  | mDNS discovery               |
| UDP 47481 | Broadcast discovery fallback |
| UDP 1900  | DLNA discovery               |

## Limitations

- **No login.** Anyone on your network can use the server, and it can list the server's folders. Don't expose
  port 7480 to the internet.
- Image subtitles (PGS, VobSub) are listed but not shown yet.
- Dolby Vision and HDR10+ play as plain HDR10 when transcoded.

## Building from source

You need Rust, Node 20+ with pnpm, and ffmpeg on your `PATH`.

```sh
cargo build --release -p reelhouse-server
./target/release/reelhouse-server
```

See [docs/development.md](docs/development.md) for the desktop app, UI development and how it all works, and
[docs/releasing.md](docs/releasing.md) for packaging and releases.

## License

[MIT](LICENSE). The ffmpeg builds bundled with the server are GPL; see [licenses/FFMPEG.md](licenses/FFMPEG.md).
