// Skip intro and "Next episode": where an episode's intro and credits are,
// from its chapter names, and this device's autoplay settings.
import type { Chapter } from "./api/gen/Chapter";
import type { MediaItem } from "./api/gen/MediaItem";

const INTRO = /^(intro|introduction|opening|opening credits|opening titles|op|title sequence)$/i;
const CREDITS = /^(credits|end credits|closing credits|ending|ending credits|outro|ed|end)$/i;

const name = (c: Chapter) => (c.title ?? "").trim().replace(/[\s_-]+/g, " ");

/** The intro chapter, if the file names one in its first quarter. */
export function introRange(item: MediaItem): { start: number; end: number } | null {
  const total = item.info?.duration_secs ?? 0;
  const c = item.info?.chapters.find((c) => INTRO.test(name(c)));
  if (!c || !total || c.start_secs > total / 4 || c.end_secs - c.start_secs < 5) return null;
  return { start: c.start_secs, end: c.end_secs };
}

/** Where the credits start: the last chapter named like them, if it's in
 *  the last quarter; else null. */
export function creditsStart(item: MediaItem): number | null {
  const total = item.info?.duration_secs ?? 0;
  const c = [...(item.info?.chapters ?? [])].reverse().find((c) => CREDITS.test(name(c)));
  if (!c || !total || c.start_secs < total * 0.75) return null;
  return c.start_secs;
}

/** Without a credits chapter, "Next episode" shows for the last this many seconds. */
export const FALLBACK_SECS = 30;

const AUTOPLAY_KEY = "reelhouse.autoplayNext";
const COUNTDOWN_KEY = "reelhouse.nextCountdown";

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Storage unavailable: the setting lasts for this session only.
  }
}

/** Play the next episode by itself after a countdown (this device). */
export const autoplayNext = () => read(AUTOPLAY_KEY) !== "0";
export const setAutoplayNext = (on: boolean) => write(AUTOPLAY_KEY, on ? "1" : "0");

export const COUNTDOWNS = [5, 10, 15] as const;
/** Seconds of countdown before the next episode plays. */
export function nextCountdown(): number {
  const n = Number(read(COUNTDOWN_KEY));
  return (COUNTDOWNS as readonly number[]).includes(n) ? n : 10;
}
export const setNextCountdown = (secs: number) => write(COUNTDOWN_KEY, String(secs));
