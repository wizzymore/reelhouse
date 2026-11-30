import { base } from "../platform";
import type { FsListing } from "./gen/FsListing";
import type { HomeResponse } from "./gen/HomeResponse";
import type { Job } from "./gen/Job";
import type { Library } from "./gen/Library";
import type { LibraryUpdate } from "./gen/LibraryUpdate";
import type { MatchCandidate } from "./gen/MatchCandidate";
import type { MediaItem } from "./gen/MediaItem";
import type { NewLibrary } from "./gen/NewLibrary";
import type { OptimizeProfile } from "./gen/OptimizeProfile";
import type { PlaybackDecision } from "./gen/PlaybackDecision";
import type { PlaybackRequest } from "./gen/PlaybackRequest";
import type { ProgressUpdate } from "./gen/ProgressUpdate";
import type { SeekPoint } from "./gen/SeekPoint";
import type { TrackPrefs } from "./gen/TrackPrefs";
import type { UpdateStatus } from "./gen/UpdateStatus";
import type { ServerEvent } from "./gen/ServerEvent";
import type { ServerStatus } from "./gen/ServerStatus";
import type { SettingsUpdate } from "./gen/SettingsUpdate";

export class ApiError extends Error {}

async function req<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(base() + path, {
    method,
    headers: body === undefined ? {} : { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    try {
      msg = (await res.json()).error ?? msg;
    } catch {}
    throw new ApiError(msg);
  }
  if (res.status === 204 || res.status === 202) return undefined as T;
  return res.json();
}

export const url = (path: string) => base() + path;
export const thumbUrl = (id: number) => url(`/api/items/${id}/thumbnail`);
/** HDR thumbnail (AVIF) of an HDR video; the JPEG when there is none. */
export const hdrThumbUrl = (id: number) => url(`/api/items/${id}/thumbnail/hdr`);
/** A video's frame cropped to 2:3 around its subject; the plain thumbnail until it exists. */
export const portraitThumbUrl = (id: number) => url(`/api/items/${id}/thumbnail/portrait`);
/** A movie's poster, or a movie's backdrop / an episode's still (from TMDB). */
export const artUrl = (id: number, art: "poster" | "backdrop") => url(`/api/items/${id}/${art}`);
/** A TMDB picture (`/abc.jpg`), through the server's cache. */
export const tmdbImageUrl = (file: string, size: "w92" | "w185" | "h632" = "w185") =>
  url(`/api/tmdb/${size}${file}`);
/** A show's poster or backdrop, an album's or book's cover. */
export const groupArtUrl = (id: number, art: "poster" | "backdrop") =>
  url(`/api/groups/${id}/${art}`);

export const api = {
  status: () => req<ServerStatus>("GET", "/api/status"),
  updateSettings: (u: SettingsUpdate) => req<ServerStatus>("PUT", "/api/settings", u),
  home: () => req<HomeResponse>("GET", "/api/home"),
  search: (q: string) => req<MediaItem[]>("GET", `/api/search?q=${encodeURIComponent(q)}`),
  fs: (path?: string) =>
    req<FsListing>("GET", `/api/fs${path ? `?path=${encodeURIComponent(path)}` : ""}`),
  libraries: () => req<Library[]>("GET", "/api/libraries"),
  createLibrary: (l: NewLibrary) => req<Library>("POST", "/api/libraries", l),
  deleteLibrary: (id: number) => req<void>("DELETE", `/api/libraries/${id}`),
  updateLibrary: (id: number, u: LibraryUpdate) => req<Library>("PUT", `/api/libraries/${id}`, u),
  scanLibrary: (id: number) => req<void>("POST", `/api/libraries/${id}/scan`),
  libraryItems: (id: number) => req<MediaItem[]>("GET", `/api/libraries/${id}/items`),
  item: (id: number) => req<MediaItem>("GET", `/api/items/${id}`),
  /** The episode after this one in its show, or null. */
  nextEpisode: (id: number) => req<MediaItem | null>("GET", `/api/items/${id}/next`),
  playback: (id: number, r: PlaybackRequest) =>
    req<PlaybackDecision>("POST", `/api/items/${id}/playback`, r),
  seekPoint: (id: number, t: number) => req<SeekPoint>("GET", `/api/items/${id}/seek?t=${t}`),
  setTracks: (id: number, t: TrackPrefs) => req<void>("PUT", `/api/items/${id}/tracks`, t),
  progress: (id: number, p: ProgressUpdate) => req<void>("PUT", `/api/items/${id}/progress`, p),
  optimize: (id: number, profile?: OptimizeProfile) =>
    req<Job>("POST", `/api/items/${id}/optimize`, { profile: profile ?? null }),
  deleteOptimized: (id: number) => req<void>("DELETE", `/api/items/${id}/optimized`),
  updateStatus: () => req<UpdateStatus>("GET", "/api/update"),
  updateCheck: () => req<UpdateStatus>("POST", "/api/update/check"),
  updateInstall: () => req<void>("POST", "/api/update/install"),
  /** "Fix match" candidates: the movie, or the item's show / album / book. */
  matchSearch: (id: number, q: string, opts: { year?: number | null; creator?: string } = {}) => {
    const p = new URLSearchParams({ q });
    if (opts.year) p.set("year", String(opts.year));
    if (opts.creator) p.set("creator", opts.creator);
    return req<MatchCandidate[]>("GET", `/api/items/${id}/match?${p}`);
  },
  /** Movies in the libraries most like this one. */
  similar: (id: number) => req<MediaItem[]>("GET", `/api/items/${id}/similar`),
  setMatch: (id: number, matchId: string) =>
    req<MediaItem>("POST", `/api/items/${id}/match`, { id: matchId }),
  jobs: () => req<Job[]>("GET", "/api/jobs"),
  cancelJob: (id: number) => req<void>("POST", `/api/jobs/${id}/cancel`),
};

/** Subscribe to server events; reconnects automatically (EventSource does)
 *  and calls `reconnected` when it's back after a drop. */
export function events(on: (e: ServerEvent) => void, reconnected?: () => void): () => void {
  const es = new EventSource(url("/api/events"));
  let dropped = false;
  es.onerror = () => (dropped = true);
  es.onopen = () => {
    if (dropped) reconnected?.();
    dropped = false;
  };
  es.onmessage = (m) => {
    try {
      on(JSON.parse(m.data));
    } catch {}
  };
  return () => es.close();
}
