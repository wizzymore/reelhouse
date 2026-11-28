<script lang="ts">
  import { api } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import MediaCard from "../components/MediaCard.svelte";
  import Thumb from "../components/Thumb.svelte";
  import MediaGrid from "../components/MediaGrid.svelte";
  import Albums from "../components/Albums.svelte";
  import { Badge, Input, Select } from "../lib/ui";
  import { href } from "../router.svelte";
  import { live } from "../store.svelte";

  let { id }: { id: number } = $props();

  let items = $state<MediaItem[]>([]);
  let loaded = $state(false);
  let sort = $state<"title" | "added" | "year">("title");
  let filter = $state("");

  const lib = $derived(live.libraries.find((l) => l.id === id));

  $effect(() => {
    void live.version;
    api.libraryItems(id).then((i) => {
      items = i;
      loaded = true;
    });
  });

  const visible = $derived.by(() => {
    const f = filter.toLowerCase();
    const list = items.filter(
      (i) =>
        !f ||
        [i.title, i.show_title, i.artist, i.album, i.album_artist].some((s) => s?.toLowerCase().includes(f)),
    );
    if (lib?.kind === "music" || lib?.kind === "audiobooks") return list; // grouped by <Albums>
    if (sort === "added") return [...list].sort((a, b) => b.added_at - a.added_at);
    if (sort === "year") return [...list].sort((a, b) => (b.year ?? 0) - (a.year ?? 0));
    return list;
  });

  type ShowGroup = { name: string; episodes: MediaItem[]; seasons: number; cover: MediaItem; unwatched: number };
  const shows = $derived.by(() => {
    const map = new Map<string, MediaItem[]>();
    for (const i of visible) {
      const k = i.show_title ?? "Unknown show";
      map.set(k, [...(map.get(k) ?? []), i]);
    }
    return [...map.entries()]
      .map(([name, episodes]): ShowGroup => ({
        name,
        episodes,
        seasons: new Set(episodes.map((e) => e.season)).size,
        cover: episodes.find((e) => e.has_thumbnail) ?? episodes[0],
        unwatched: episodes.filter((e) => !e.progress?.watched).length,
      }))
      .sort((a, b) =>
        sort === "added"
          ? Math.max(...b.episodes.map((e) => e.added_at)) - Math.max(...a.episodes.map((e) => e.added_at))
          : a.name.localeCompare(b.name),
      );
  });
</script>

<div class="mb-5 flex flex-wrap items-center gap-2.5">
  <h1 class="m-0">{lib?.name ?? "Library"}</h1>
  <span class="text-muted"
    >{lib?.kind === "shows"
      ? `${shows.length} show${shows.length === 1 ? "" : "s"}`
      : lib?.kind === "music"
        ? `${visible.length} songs`
        : lib?.kind === "audiobooks"
          ? `${new Set(visible.map((t) => `${t.album_artist}\u001f${t.album}`)).size} books`
        : `${visible.length} movies`}</span
  >
  <div class="flex-1"></div>
  <Input placeholder="Filter" bind:value={filter} />
  <Select bind:value={sort}>
    <option value="title">Title</option>
    <option value="added">Recently added</option>
    {#if lib?.kind !== "shows"}<option value="year">Year</option>{/if}
  </Select>
</div>

{#if loaded && items.length === 0}
  <p class="text-muted">Nothing here yet. If a scan is running, items will appear as they are found.</p>
{:else if lib?.kind === "music" || lib?.kind === "audiobooks"}
  <Albums tracks={visible} {sort} books={lib.kind === "audiobooks"} />
{:else if lib?.kind === "shows"}
  <MediaGrid>
    {#each shows as s (s.name)}
      <a class="group" href={href({ name: "show", library: id, show: s.name })}>
        <div class="relative aspect-video overflow-hidden rounded-[10px] border border-line bg-surface-3 group-hover:border-accent">
          {#if s.cover?.has_thumbnail}
            <Thumb item={s.cover} class="block size-full object-cover" loading="lazy" />
          {/if}
          {#if s.unwatched}
            <Badge variant="accent" class="absolute top-2 right-2 text-xs">{s.unwatched}</Badge>
          {/if}
        </div>
        <div class="mt-2 font-semibold">{s.name}</div>
        <div class="text-sm text-muted">{s.seasons} season{s.seasons > 1 ? "s" : ""} · {s.episodes.length} episodes</div>
      </a>
    {/each}
  </MediaGrid>
{:else}
  <MediaGrid>
    {#each visible as item (item.id)}
      <MediaCard {item} />
    {/each}
  </MediaGrid>
{/if}
