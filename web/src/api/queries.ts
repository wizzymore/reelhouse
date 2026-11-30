// Every query the UI makes: its cache key and how to fetch it, in one place,
// so views, prefetching and the server event stream (src/live.ts) agree on
// keys. Use them as `createQuery(() => queries.item(id))`.
import { createMutation, queryOptions } from "@tanstack/svelte-query";
import { detectCaps } from "../caps";
import { queryClient } from "../query";
import { api } from "./client";
import type { MediaItem } from "./gen/MediaItem";

export const keys = {
  status: ["status"] as const,
  home: ["home"] as const,
  libraries: ["libraries"] as const,
  jobs: ["jobs"] as const,
  update: ["update"] as const,
  /** Everything about libraries' contents (items lists). */
  allLibraries: ["library"] as const,
  libraryItems: (id: number) => ["library", id, "items"] as const,
  /** Everything about items (details, next, similar, playback). */
  allItems: ["item"] as const,
  item: (id: number) => ["item", id] as const,
  next: (id: number) => ["item", id, "next"] as const,
  similar: (id: number) => ["item", id, "similar"] as const,
  playback: (id: number) => ["item", id, "playback"] as const,
  allSearches: ["search"] as const,
  search: (q: string) => ["search", q] as const,
  fs: (path: string | undefined) => ["fs", path ?? ""] as const,
  match: (id: number, q: string, year: number | null, creator: string) =>
    ["match", id, q, year, creator] as const,
};

export const queries = {
  status: () => queryOptions({ queryKey: keys.status, queryFn: api.status }),
  home: () => queryOptions({ queryKey: keys.home, queryFn: api.home }),
  libraries: () => queryOptions({ queryKey: keys.libraries, queryFn: api.libraries }),
  jobs: () => queryOptions({ queryKey: keys.jobs, queryFn: api.jobs, staleTime: Infinity }),
  libraryItems: (id: number) =>
    queryOptions({ queryKey: keys.libraryItems(id), queryFn: () => api.libraryItems(id) }),
  item: (id: number) => queryOptions({ queryKey: keys.item(id), queryFn: () => api.item(id) }),
  next: (id: number) =>
    queryOptions({ queryKey: keys.next(id), queryFn: () => api.nextEpisode(id) }),
  similar: (id: number) =>
    queryOptions({ queryKey: keys.similar(id), queryFn: () => api.similar(id) }),
  /** How *this* device would play the item (shown on its page). */
  playback: (id: number) =>
    queryOptions({
      queryKey: keys.playback(id),
      queryFn: () =>
        api.playback(id, { caps: detectCaps(), audio_track: null, force_transcode: false }),
    }),
  search: (q: string) => queryOptions({ queryKey: keys.search(q), queryFn: () => api.search(q) }),
  fs: (path: string | undefined) =>
    queryOptions({ queryKey: keys.fs(path), queryFn: () => api.fs(path) }),
  match: (id: number, q: string, year: number | null, creator: string) =>
    queryOptions({
      queryKey: keys.match(id, q, year, creator),
      queryFn: () => api.matchSearch(id, q, { year, creator }),
      staleTime: 5 * 60_000,
      retry: false,
    }),
};

/** An item's page opens instantly when its data is already here (cards
 *  call this on hover). */
export function prefetchItem(id: number) {
  void queryClient.prefetchQuery(queries.item(id));
  void queryClient.prefetchQuery(queries.similar(id));
}

/** After watch progress changed (player, music player): the item, its
 *  library's lists and Home (Continue) are out of date. */
export function progressChanged(item: Pick<MediaItem, "id" | "library_id">) {
  void queryClient.invalidateQueries({ queryKey: keys.item(item.id) });
  void queryClient.invalidateQueries({ queryKey: keys.libraryItems(item.library_id) });
  void queryClient.invalidateQueries({ queryKey: keys.home });
}

/** The item with its watched state set, as the server will store it. */
function withWatched(i: MediaItem, watched: boolean): MediaItem {
  return {
    ...i,
    progress: { position_secs: 0, watched, updated_at: Math.floor(Date.now() / 1000) },
  };
}

/** Mark items watched or unwatched. The page shows it at once; the cache is
 *  put back if the server refuses, and refreshed from it either way. Call
 *  during component setup. */
export function createSetWatched() {
  return createMutation(() => ({
    mutationFn: ({ items, watched }: { items: MediaItem[]; watched: boolean }) =>
      Promise.all(
        items.map((i) => api.progress(i.id, { position_secs: 0, duration_secs: null, watched })),
      ),
    onMutate: async ({ items, watched }) => {
      const ids = new Set(items.map((i) => i.id));
      const libs = [...new Set(items.map((i) => i.library_id))];
      const touched = [...libs.map(keys.libraryItems), ...items.map((i) => keys.item(i.id))];
      await Promise.all(
        touched.map((queryKey) => queryClient.cancelQueries({ queryKey, exact: true })),
      );
      const before = touched.map((k) => [k, queryClient.getQueryData(k)] as const);
      for (const lib of libs)
        queryClient.setQueryData<MediaItem[]>(keys.libraryItems(lib), (list) =>
          list?.map((i) => (ids.has(i.id) ? withWatched(i, watched) : i)),
        );
      for (const i of items)
        queryClient.setQueryData<MediaItem>(keys.item(i.id), (cur) =>
          cur ? withWatched(cur, watched) : cur,
        );
      return { before };
    },
    onError: (_e, _v, ctx) => {
      for (const [k, data] of ctx?.before ?? []) queryClient.setQueryData(k, data);
    },
    onSettled: (_d, _e, { items }) => {
      for (const i of items) progressChanged(i);
    },
  }));
}
