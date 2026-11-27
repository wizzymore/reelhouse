import type { MediaItem } from "./api/gen/MediaItem";

export function duration(secs: number | null | undefined): string {
  if (secs == null || !isFinite(secs)) return "";
  const s = Math.max(0, Math.floor(secs));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

export function runtime(secs: number | null | undefined): string {
  if (!secs) return "";
  const m = Math.round(secs / 60);
  return m >= 60 ? `${Math.floor(m / 60)}h ${m % 60}m` : `${m}m`;
}

export function bytes(n: number): string {
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) {
    n /= 1024;
    i++;
  }
  return `${n.toFixed(i > 1 ? 1 : 0)} ${u[i]}`;
}

export function resolution(item: MediaItem): string {
  const h = item.info?.video?.height ?? 0;
  if (h >= 2000) return "4K";
  if (h >= 1400) return "1440p";
  if (h >= 1000) return "1080p";
  if (h >= 700) return "720p";
  return h ? `${h}p` : "";
}

export function episodeLabel(item: MediaItem): string {
  if (item.kind !== "episode") return item.year ? String(item.year) : "";
  const s = item.season != null ? `S${String(item.season).padStart(2, "0")}` : "";
  const e = item.episode != null ? `E${String(item.episode).padStart(2, "0")}` : "";
  return s + e;
}

export function displayTitle(item: MediaItem): string {
  return item.kind === "episode" && item.show_title
    ? `${item.show_title} · ${episodeLabel(item)}`
    : item.title;
}

export function progressFraction(item: MediaItem): number {
  const d = item.info?.duration_secs;
  const p = item.progress;
  if (!p || p.watched || !d) return 0;
  return Math.min(1, p.position_secs / d);
}
