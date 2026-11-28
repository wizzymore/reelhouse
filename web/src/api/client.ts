import { base } from "../platform";
import type { FsListing } from "./gen/FsListing";
import type { HomeResponse } from "./gen/HomeResponse";
import type { Job } from "./gen/Job";
import type { Library } from "./gen/Library";
import type { LibraryUpdate } from "./gen/LibraryUpdate";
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
  jobs: () => req<Job[]>("GET", "/api/jobs"),
  cancelJob: (id: number) => req<void>("POST", `/api/jobs/${id}/cancel`),
};

/** Subscribe to server events; reconnects automatically (EventSource does). */
export function events(on: (e: ServerEvent) => void): () => void {
  const es = new EventSource(url("/api/events"));
  es.onmessage = (m) => {
    try {
      on(JSON.parse(m.data));
    } catch {}
  };
  return () => es.close();
}
