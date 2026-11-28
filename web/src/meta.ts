// Names and pictures from online metadata (TMDB, MusicBrainz, Open Library),
// falling back to what the file names and tags say.
import { artUrl, groupArtUrl } from "./api/client";
import type { MediaItem } from "./api/gen/MediaItem";

/** Movie title, or episode name. */
export const itemTitle = (i: MediaItem) => i.meta?.title ?? i.title;

/** An episode's show. */
export const showTitle = (i: MediaItem) => i.group?.title ?? i.show_title ?? "Unknown show";

export const itemYear = (i: MediaItem) => i.meta?.year ?? i.year;

/** Portrait poster: the movie's, or the episode's show's. */
export function posterUrl(i: MediaItem): string | null {
  if (i.meta?.has_poster) return artUrl(i.id, "poster");
  if (i.kind === "episode" && i.group?.has_poster) return groupArtUrl(i.group.id, "poster");
  return null;
}

/** Landscape picture: the movie's backdrop or the episode's still. */
export function backdropUrl(i: MediaItem): string | null {
  if (i.meta?.has_backdrop) return artUrl(i.id, "backdrop");
  if (i.kind === "episode" && i.group?.has_backdrop) return groupArtUrl(i.group.id, "backdrop");
  return null;
}

/** An album's or book's cover from MusicBrainz / Open Library. */
export function groupCoverUrl(i: MediaItem | undefined): string | null {
  return i?.group?.has_poster ? groupArtUrl(i.group.id, "poster") : null;
}

/** "8.4" */
export const rating = (r: number | null | undefined) => (r ? r.toFixed(1) : "");
