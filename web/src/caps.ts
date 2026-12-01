// Ask the player engine what it can decode, instead of guessing from the user
// agent. Stock Chromium/CEF builds lack H.264/AAC; Chrome, Edge and Safari
// have them. The server picks direct play / remux / transcode from this.

import type { ClientCaps } from "./api/gen/ClientCaps";

const video = document.createElement("video");
const audio = document.createElement("audio");

function supports(type: string): boolean {
  if (typeof MediaSource !== "undefined" && MediaSource.isTypeSupported?.(type)) return true;
  return video.canPlayType(type) === "probably";
}

const VIDEO: Record<string, string[]> = {
  h264: ['video/mp4; codecs="avc1.640028"'],
  hevc: ['video/mp4; codecs="hvc1.1.6.L120.90"', 'video/mp4; codecs="hev1.1.6.L120.90"'],
  av1: ['video/mp4; codecs="av01.0.08M.08"', 'video/webm; codecs="av01.0.08M.08"'],
  vp9: ['video/webm; codecs="vp9"', 'video/webm; codecs="vp09.00.40.08"'],
  vp8: ['video/webm; codecs="vp8"'],
};

const AUDIO: Record<string, string[]> = {
  aac: ['audio/mp4; codecs="mp4a.40.2"'],
  mp3: ["audio/mpeg", 'audio/mp4; codecs="mp4a.69"'],
  opus: ['audio/webm; codecs="opus"', 'audio/mp4; codecs="opus"'],
  vorbis: ['audio/webm; codecs="vorbis"'],
  flac: ['audio/mp4; codecs="flac"', "audio/flac"],
  alac: ['audio/mp4; codecs="alac"'],
  ac3: ['audio/mp4; codecs="ac-3"'],
  eac3: ['audio/mp4; codecs="ec-3"'],
};

const TEN_BIT = [
  'video/mp4; codecs="hvc1.2.4.L153.B0"',
  'video/mp4; codecs="av01.0.08M.10"',
  'video/webm; codecs="vp09.02.10.10"',
];

/** The browser plays HLS itself. Recent Chromium also answers canPlayType
 *  for HLS, but fails on our streams (DEMUXER_ERROR_COULD_NOT_PARSE), so it
 *  goes through hls.js instead. The one place we look at the user agent. */
export function nativeHls(): boolean {
  return document.createElement("video").canPlayType("application/vnd.apple.mpegurl") !== "" && !isChromium();
}

/** hls.js can play our fMP4 HLS here (Media Source Extensions). */
function mseHls(): boolean {
  const ms = (window as { ManagedMediaSource?: typeof MediaSource }).ManagedMediaSource ?? window.MediaSource;
  return !!ms?.isTypeSupported?.('video/mp4; codecs="avc1.42E01E,mp4a.40.2"');
}

/** WebKitGTK (the Linux desktop app, Epiphany). Its GStreamer player can't seek within a Media Source stream:
 *  hls.js fails with mediaSourceRequiresReset, and sometimes the seek deadlocks GStreamer with the page's main
 *  thread, freezing the whole window. Seeks there restart the stream at the new point instead. */
export function webKitGtk(): boolean {
  const ua = navigator.userAgent;
  return /\bLinux\b/.test(ua) && /AppleWebKit/.test(ua) && !/Android/.test(ua) && !isChromium();
}

function isChromium(): boolean {
  // `userAgentData` only exists in Chromium; the UA check covers older versions.
  return "userAgentData" in navigator || /\b(Chrome|Chromium)\//.test(navigator.userAgent);
}

// Audio-only files the <audio> element opens directly (music). "maybe" is the
// usual answer for these, so anything but "" counts.
const AUDIO_CONTAINERS: Record<string, string[]> = {
  mp3: ["audio/mpeg"],
  flac: ["audio/flac", "audio/x-flac"],
  ogg: ['audio/ogg; codecs="vorbis"', 'audio/ogg; codecs="opus"'],
  wav: ["audio/wav", "audio/wave"],
  mp4: ["audio/mp4", "audio/x-m4a"],
  aac: ["audio/aac"],
  aiff: ["audio/aiff", "audio/x-aiff"],
};

let cached: ClientCaps | null = null;

export function detectCaps(): ClientCaps {
  if (cached) return cached;
  const video_codecs = Object.keys(VIDEO).filter((c) => VIDEO[c].some(supports));
  const audio_codecs = Object.keys(AUDIO).filter((c) => AUDIO[c].some(supports));
  const containers: string[] = [];
  if (
    Object.values(VIDEO)
      .flat()
      .some((t) => t.startsWith("video/mp4") && supports(t))
  )
    containers.push("mp4");
  if (
    Object.values(VIDEO)
      .flat()
      .some((t) => t.startsWith("video/webm") && supports(t))
  )
    containers.push("webm");
  const maxHeight = Number(localStorage.getItem("reelhouse.maxHeight") ?? "0");
  cached = {
    containers,
    video_codecs,
    audio_codecs,
    audio_containers: Object.keys(AUDIO_CONTAINERS).filter((c) =>
      AUDIO_CONTAINERS[c].some((t) => audio.canPlayType(t) !== ""),
    ),
    ten_bit: TEN_BIT.some(supports),
    max_height: maxHeight > 0 ? maxHeight : null,
    // HLS for live streams: natively (Safari, WKWebView, WebKitGTK; Apple's
    // player rejects progressive live streams), else through hls.js (Media
    // Source Extensions), which keeps ~30 s buffered; a progressive stream
    // gets only what the browser decides to read ahead (Chrome: ~2 s).
    hls: nativeHls() || mseHls(),
  };
  return cached;
}

export function setMaxHeight(h: number) {
  localStorage.setItem("reelhouse.maxHeight", String(h));
  cached = null;
}
