<script lang="ts">
  import { thumbUrl } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import { albumHref, albumOf, bookProgress, playBook, playTracks } from "../music.svelte";
  // Cover and title move to the album's page (router.svelte.ts).
  import { morphKey } from "../router.svelte";
  import MediaGrid from "./MediaGrid.svelte";
  import { Icon } from "../lib/ui";
  import { groupCoverUrl } from "../meta";

  /** Tracks of a music library, in album order (as the server sends them). */
  let {
    tracks,
    sort,
    books = false,
  }: { tracks: MediaItem[]; sort: "title" | "added" | "year"; books?: boolean } = $props();

  function fraction(parts: MediaItem[]) {
    const p = bookProgress(parts);
    return p.total ? p.done / p.total : 0;
  }

  type Album = { key: string; artist: string; album: string; year: number | null; tracks: MediaItem[]; cover?: MediaItem; added: number };

  const albums = $derived.by(() => {
    const map = new Map<string, Album>();
    for (const t of tracks) {
      const { artist, album } = albumOf(t);
      const key = `${artist}\u001f${album}`;
      let a = map.get(key);
      if (!a) map.set(key, (a = { key, artist, album, year: null, tracks: [], added: 0 }));
      a.tracks.push(t);
      a.year ??= t.group?.year ?? t.year;
      a.added = Math.max(a.added, t.added_at);
      if (!a.cover && t.has_thumbnail) a.cover = t;
    }
    const list = [...map.values()];
    if (sort === "added") list.sort((a, b) => b.added - a.added);
    if (sort === "year") list.sort((a, b) => (b.year ?? 0) - (a.year ?? 0));
    return list;
  });
</script>

<MediaGrid>
  {#each albums as a (a.key)}
    <div class="group min-w-0" data-morph-card>
      <a
        class="relative block aspect-square overflow-hidden rounded-[10px] border border-line bg-surface-3 transition group-hover:border-accent"
        href={albumHref(a.tracks[0])}
        data-morph="poster"
        data-morph-id={morphKey({ name: "album", library: a.tracks[0].library_id, artist: a.artist, album: a.album })}
      >
        {#if a.cover}
          <img class="block size-full object-cover" src={thumbUrl(a.cover.id)} alt="" loading="lazy" />
        {:else if groupCoverUrl(a.tracks[0])}
          <!-- No cover in the files: the one looked up online. -->
          <img class="block size-full object-cover" src={groupCoverUrl(a.tracks[0])} alt="" loading="lazy" />
        {:else}
          <div class="grid h-full place-content-center text-5xl text-muted">{books ? "📖" : "♪"}</div>
        {/if}
        {#if books && fraction(a.tracks) > 0}
          <div class="absolute inset-x-0 bottom-0 h-1 bg-black/50">
            <div class="h-full bg-accent" style:width="{fraction(a.tracks) * 100}%"></div>
          </div>
        {/if}
      </a>
      <div class="mt-2 flex items-start gap-2">
        <a class="min-w-0 flex-1" href={albumHref(a.tracks[0])}>
          <div class="truncate font-semibold" title={a.album}>
            <span
              class="inline-block max-w-full truncate align-top"
              data-morph="title"
              data-morph-id={morphKey({ name: "album", library: a.tracks[0].library_id, artist: a.artist, album: a.album })}
              >{a.tracks[0].group?.title ?? a.album}</span
            >
          </div>
          <div class="truncate text-sm text-muted" title={a.artist}>{a.tracks[0].group?.creator ?? a.artist}{a.year ? ` · ${a.year}` : ""}</div>
        </a>
        <button
          class="grid size-8 shrink-0 cursor-pointer place-content-center rounded-full bg-accent text-sm text-accent-ink opacity-0 transition group-hover:opacity-100 focus:opacity-100"
          title={books ? "Listen" : "Play album"}
          onclick={() => (books ? playBook(a.tracks) : playTracks(a.tracks))}><Icon name="play" class="size-4" /></button
        >
      </div>
    </div>
  {/each}
</MediaGrid>
