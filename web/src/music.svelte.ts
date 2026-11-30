// The music and audiobook player: one <audio> element that lives for the
// whole app, so it keeps playing while you browse. The queue is a list of
// tracks (songs, or the parts of a book). Books also save the listening
// position, resume, and have chapters, speed and a sleep timer.

import { SKIP_SECS } from "./lib/skip";
import { api, thumbUrl, url } from "./api/client";
import type { Chapter } from "./api/gen/Chapter";
import type { MediaItem } from "./api/gen/MediaItem";
import type { PlaybackDecision } from "./api/gen/PlaybackDecision";
import { detectCaps } from "./caps";
import { href } from "./router.svelte";
import { progressChanged } from "./api/queries";

export const music = $state({
  queue: [] as MediaItem[],
  index: -1,
  playing: false,
  /** Position in the song, seconds. */
  time: 0,
  duration: 0,
  loading: false,
  /** Playing an audiobook. */
  book: false,
  /** Audiobook speed. */
  rate: Number(localStorage.getItem("reelhouse.bookRate") ?? "1") || 1,
  /** Sleep timer: pause at this time (ms), or at the end of the chapter. */
  sleepAt: null as number | null,
  sleepEndOfChapter: false,
});

const audio = new Audio();
audio.preload = "auto";
let decision: PlaybackDecision | null = null;
/** Live (converted) streams start at `offset`; position = offset + currentTime. */
let offset = 0;
/** Fallbacks already tried for the current track. */
let retried = false;

export const current = () => music.queue[music.index] ?? null;

export function albumOf(t: MediaItem) {
  return { artist: t.album_artist ?? t.artist ?? "", album: t.album ?? "" };
}

export function albumHref(t: MediaItem): string {
  return href({ name: "album", library: t.library_id, ...albumOf(t) });
}

async function load(start = 0, fallback = false) {
  const track = current();
  if (!track) return;
  music.time = start;
  music.loading = true;
  const caps = { ...detectCaps(), hls: detectCaps().hls && !fallback };
  decision = await api.playback(track.id, { caps, audio_track: null, force_transcode: fallback });
  if (current()?.id !== track.id) return; // skipped meanwhile
  music.duration = decision.duration_secs ?? track.info?.duration_secs ?? 0;
  if (decision.native_seek || start <= 0) {
    offset = 0;
    audio.src = url(decision.url);
    if (start > 0) audio.currentTime = start;
  } else {
    offset = start;
    audio.src = url(decision.url) + `&start=${start.toFixed(2)}`;
  }
  audio.defaultPlaybackRate = audio.playbackRate = music.book ? music.rate : 1;
  mediaSession(track);
  await audio.play().catch(() => {});
}

/** Play `tracks` from `index`, at `start` seconds into it. */
export function playTracks(
  tracks: MediaItem[],
  index = 0,
  opts: { book?: boolean; start?: number } = {},
) {
  if (music.book) void saveProgress();
  music.queue = tracks;
  music.index = index;
  music.book = opts.book ?? false;
  retried = false;
  void load(opts.start ?? 0);
}

/** Where to resume a book: the first unfinished part, at its saved position. */
export function resumePoint(parts: MediaItem[]): { index: number; start: number } {
  const index = parts.findIndex((p) => !p.progress?.watched);
  if (index < 0) return { index: 0, start: 0 };
  return { index, start: parts[index].progress?.position_secs ?? 0 };
}

export function playBook(parts: MediaItem[]) {
  const r = resumePoint(parts);
  playTracks(parts, r.index, { book: true, start: r.start });
}

/** Progress in a book: listened seconds and total. */
export function bookProgress(parts: MediaItem[]): { done: number; total: number } {
  let done = 0;
  let total = 0;
  for (const p of parts) {
    const d = p.info?.duration_secs ?? 0;
    total += d;
    done += p.progress?.watched ? d : Math.min(d, p.progress?.position_secs ?? 0);
  }
  return { done, total };
}

// ---- audiobook extras ----

let lastSave = 0;
async function saveProgress(watched: boolean | null = null) {
  const t = current();
  if (!music.book || !t) return;
  lastSave = Date.now();
  const position_secs = watched ? 0 : music.time;
  await api
    .progress(t.id, { position_secs, duration_secs: music.duration || null, watched })
    .catch(() => {});
  // Keep the queue's copy current, for resume and progress bars.
  t.progress = {
    position_secs,
    watched: watched ?? false,
    updated_at: Math.floor(Date.now() / 1000),
  };
  progressChanged(t);
}

export function setRate(r: number) {
  music.rate = r;
  localStorage.setItem("reelhouse.bookRate", String(r));
  if (music.book) audio.playbackRate = r;
}

export function skip(secs: number) {
  seek(music.time + secs);
}

export function chapters(): Chapter[] {
  return current()?.info?.chapters ?? [];
}

/** Index of the chapter playing now, or -1. */
export function chapterIndex(): number {
  const ch = chapters();
  for (let i = ch.length - 1; i >= 0; i--) if (music.time >= ch[i].start_secs) return i;
  return -1;
}

/** Next chapter, or the next part when there is none. */
export function nextChapter() {
  const ch = chapters();
  const i = chapterIndex();
  if (i >= 0 && i < ch.length - 1) seek(ch[i + 1].start_secs);
  else next();
}

export function prevChapter() {
  const ch = chapters();
  const i = chapterIndex();
  if (i < 0) return prev();
  if (music.time - ch[i].start_secs > 3 || i === 0) {
    if (i === 0 && music.time - ch[0].start_secs <= 3 && music.index > 0)
      return playAt(music.index - 1);
    seek(ch[i].start_secs);
  } else seek(ch[i - 1].start_secs);
}

/** Sleep timer: minutes, "chapter" (end of this chapter), or null (off). */
export function setSleep(v: number | "chapter" | null) {
  music.sleepAt = typeof v === "number" ? Date.now() + v * 60_000 : null;
  music.sleepEndOfChapter = v === "chapter";
}

function checkSleep() {
  if (music.sleepAt && Date.now() >= music.sleepAt) {
    setSleep(null);
    audio.pause();
  }
  if (music.sleepEndOfChapter) {
    const ch = chapters();
    const i = chapterIndex();
    const end = i >= 0 ? ch[i].end_secs : music.duration;
    if (end && music.time >= end - 0.5) {
      setSleep(null);
      audio.pause();
    }
  }
}

export function playAt(index: number) {
  if (index < 0 || index >= music.queue.length) return;
  if (music.book) void saveProgress();
  music.index = index;
  retried = false;
  void load();
}

export const next = () => playAt(music.index + 1);
export function prev() {
  // Like most players: restart the song unless it just began.
  if (music.time > 3 || music.index === 0) seek(0);
  else playAt(music.index - 1);
}

export function toggle() {
  if (!current()) return;
  if (audio.paused) void audio.play();
  else audio.pause();
}

export function pause() {
  audio.pause();
}

export function stop() {
  audio.pause();
  if (music.book) void saveProgress();
  setSleep(null);
  audio.removeAttribute("src");
  audio.load();
  music.queue = [];
  music.index = -1;
  music.time = 0;
  music.playing = false;
}

export function seek(t: number) {
  if (!decision) return;
  t = Math.max(0, Math.min(t, music.duration || t));
  if (decision.native_seek) audio.currentTime = t;
  else void load(t);
  music.time = t;
}

function mediaSession(t: MediaItem) {
  if (!("mediaSession" in navigator)) return;
  navigator.mediaSession.metadata = new MediaMetadata({
    title: t.title,
    artist: t.artist ?? "",
    album: t.album ?? "",
    artwork: t.has_thumbnail ? [{ src: thumbUrl(t.id), type: "image/jpeg" }] : [],
  });
}

/** The music player's media keys and system controls. The video player
 *  takes them over while it's open and gives them back with this. */
export function musicMediaSession() {
  if (!("mediaSession" in navigator)) return;
  const ms = navigator.mediaSession;
  ms.setActionHandler("play", () => void audio.play());
  ms.setActionHandler("pause", () => audio.pause());
  ms.setActionHandler("nexttrack", next);
  ms.setActionHandler("previoustrack", prev);
  ms.setActionHandler("seekto", (d) => d.seekTime != null && seek(d.seekTime));
  ms.setActionHandler("seekbackward", (d) => skip(-(d.seekOffset ?? SKIP_SECS)));
  ms.setActionHandler("seekforward", (d) => skip(d.seekOffset ?? SKIP_SECS));
  ms.setPositionState();
  ms.playbackState = "none";
  if (music.queue[music.index]) mediaSession(music.queue[music.index]);
  else ms.metadata = null;
}
musicMediaSession();

audio.addEventListener("timeupdate", () => {
  if (!audio.getAttribute("src")) return;
  music.time = offset + audio.currentTime;
  checkSleep();
  if (music.book && Date.now() - lastSave > 15_000) void saveProgress();
});
audio.addEventListener("playing", () => (music.loading = false));
audio.addEventListener("waiting", () => (music.loading = true));
audio.addEventListener("play", () => (music.playing = true));
audio.addEventListener("pause", () => {
  music.playing = false;
  if (music.book && !audio.ended) void saveProgress();
});
audio.addEventListener("ended", () => {
  if (music.book) void saveProgress(true);
  if (music.index < music.queue.length - 1) next();
});
audio.addEventListener("error", () => {
  if (!audio.getAttribute("src")) return;
  console.warn(
    `music playback failed (${decision?.mode}, ${decision?.url}): ${audio.error?.message ?? ""}`,
  );
  if (!retried) {
    // Converted, progressive stream: plays everywhere.
    retried = true;
    void load(music.time, true);
  } else if (music.index < music.queue.length - 1) {
    next();
  } else {
    music.playing = music.loading = false;
  }
});
