# FFmpeg

Packaged Reelhouse server builds include unmodified copies of the `ffmpeg` and
`ffprobe` programs. Reelhouse runs them as separate programs; it does not link
against FFmpeg's libraries.

These builds include GPL-licensed components (such as x264 and x265), so the
programs as distributed are licensed under the **GNU General Public License,
version 3** (or later). FFmpeg itself is licensed under the LGPL 2.1 or later,
with optional GPL parts. Full license texts:

- GPL v3: https://www.gnu.org/licenses/gpl-3.0.txt
- LGPL v2.1: https://www.gnu.org/licenses/old-licenses/lgpl-2.1.txt
- FFmpeg's licensing: https://ffmpeg.org/legal.html

## Where the builds come from, and their source code

| Platform                     | Build                                                                                   | Source and build scripts                                                                                              |
| ---------------------------- | --------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| macOS (Apple Silicon, Intel) | Martin Riedl's FFmpeg build server, latest release: https://ffmpeg.martin-riedl.de      | FFmpeg: https://ffmpeg.org/download.html · build script: https://git.martin-riedl.de/ffmpeg/build-script              |
| Windows (x64)                | BtbN's FFmpeg-Builds, `win64-gpl` release branch: https://github.com/BtbN/FFmpeg-Builds | FFmpeg: https://ffmpeg.org/download.html · build scripts and component sources: https://github.com/BtbN/FFmpeg-Builds |

Run `ffmpeg -version` and `ffmpeg -L` from the package to see the exact
version, configuration and license of the included build.

FFmpeg is a trademark of Fabrice Bellard, originator of the FFmpeg project.
Reelhouse is not affiliated with the FFmpeg project.
