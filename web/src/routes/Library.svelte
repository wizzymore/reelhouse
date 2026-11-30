<script lang="ts">
  import { createQuery } from "@tanstack/svelte-query";
  import { queries } from "../api/queries";
  import type { MediaItem } from "../api/gen/MediaItem";
  import MediaCard from "../components/MediaCard.svelte";
  import Poster from "../components/Poster.svelte";
  import { itemTitle, showTitle } from "../meta";
  import MediaGrid from "../components/MediaGrid.svelte";
  import Albums from "../components/Albums.svelte";
  import { Badge, Input, Select } from "../lib/ui";
  import { href, morphKey } from "../router.svelte";

  let { id }: { id: number } = $props();

  const itemsQuery = createQuery(() => queries.libraryItems(id));
  const libraries = createQuery(() => queries.libraries());
  const items = $derived(itemsQuery.data ?? []);
  const loaded = $derived(itemsQuery.isSuccess);
  let sort = $state<"title" | "added" | "year">("title");
  let filter = $state("");

  const lib = $derived(libraries.data?.find((l) => l.id === id));

  const visible = $derived.by(() => {
    const f = filter.toLowerCase();
    const list = items.filter(
      (i) =>
        !f ||
        [i.title, i.meta?.title, i.show_title, i.group?.title, i.artist, i.album, i.album_artist].some((s) =>
          s?.toLowerCase().includes(f),
        ),
    );
    if (lib?.kind === "music" || lib?.kind === "audiobooks") return list; // grouped by <Albums>
    if (sort === "added") return [...list].sort((a, b) => b.added_at - a.added_at);
    if (sort === "year") return [...list].sort((a, b) => (b.meta?.year ?? b.year ?? 0) - (a.meta?.year ?? a.year ?? 0));
    // Official titles once looked up; episodes stay in the server's order.
    if (lib?.kind === "movies") return [...list].sort((a, b) => itemTitle(a).localeCompare(itemTitle(b)));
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
        // The show's poster once looked up (every episode has it), else a frame.
        cover: episodes.find((e) => e.group?.has_poster) ?? episodes.find((e) => e.has_thumbnail) ?? episodes[0],
        unwatched: episodes.filter((e) => !e.progress?.watched).length,
      }))
      .sort((a, b) =>
        sort === "added"
          ? Math.max(...b.episodes.map((e) => e.added_at)) - Math.max(...a.episodes.map((e) => e.added_at))
          : showTitle(a.cover).localeCompare(showTitle(b.cover)),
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

{#if loaded}<span data-ready hidden></span>{/if}
{#if loaded && items.length === 0}
  <p class="text-muted">Nothing here yet. If a scan is running, items will appear as they are found.</p>
{:else if lib?.kind === "music" || lib?.kind === "audiobooks"}
  <Albums tracks={visible} {sort} books={lib.kind === "audiobooks"} />
{:else if lib?.kind === "shows"}
  <MediaGrid posters>
    {#each shows as s (s.name)}
      {@const morph = morphKey({ name: "show", library: id, show: s.name })}
      <a class="group min-w-0" data-morph-card href={href({ name: "show", library: id, show: s.name })}>
        <div
          class="relative aspect-[2/3] overflow-hidden rounded-[10px] border border-line bg-surface-3 transition group-hover:-translate-y-0.5 group-hover:border-accent"
          data-morph={s.cover?.group?.has_poster ? "poster" : undefined}
          data-morph-id={morph}
        >
          {#if s.cover}
            <Poster item={s.cover} loading="lazy" />
          {/if}
          {#if s.unwatched}
            <Badge variant="accent" class="absolute top-2 right-2 text-xs">{s.unwatched}</Badge>
          {/if}
        </div>
        <div class="mt-2 truncate font-semibold">
          <span class="inline-block max-w-full truncate align-top" data-morph="title" data-morph-id={morph}
            >{s.cover ? showTitle(s.cover) : s.name}</span
          >
        </div>
        <div class="text-sm text-muted">{s.seasons} season{s.seasons > 1 ? "s" : ""} · {s.episodes.length} episodes</div>
      </a>
    {/each}
  </MediaGrid>
{:else}
  <MediaGrid posters>
    {#each visible as item (item.id)}
      <MediaCard {item} />
    {/each}
  </MediaGrid>
{/if}
