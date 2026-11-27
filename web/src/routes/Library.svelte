<script lang="ts">
  import { api, thumbUrl } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import Card from "../components/Card.svelte";
  import { href } from "../router.svelte";
  import { live } from "../store.svelte";

  let { id }: { id: number } = $props();

  let items = $state<MediaItem[]>([]);
  let loaded = $state(false);
  let sort = $state<"title" | "added" | "year">("title");
  let filter = $state("");

  const lib = $derived(live.libraries.find((l) => l.id === id));

  $effect(() => {
    live.version;
    api.libraryItems(id).then((i) => {
      items = i;
      loaded = true;
    });
  });

  const visible = $derived.by(() => {
    const f = filter.toLowerCase();
    const list = items.filter((i) => !f || i.title.toLowerCase().includes(f) || i.show_title?.toLowerCase().includes(f));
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

<div class="row head">
  <h1>{lib?.name ?? "Library"}</h1>
  <span class="muted">{lib?.kind === "shows" ? `${shows.length} shows` : `${visible.length} movies`}</span>
  <div class="spacer"></div>
  <input placeholder="Filter" bind:value={filter} />
  <select bind:value={sort}>
    <option value="title">Title</option>
    <option value="added">Recently added</option>
    {#if lib?.kind !== "shows"}<option value="year">Year</option>{/if}
  </select>
</div>

{#if loaded && items.length === 0}
  <p class="muted">Nothing here yet. If a scan is running, items will appear as they are found.</p>
{:else if lib?.kind === "shows"}
  <div class="grid">
    {#each shows as s (s.name)}
      <a class="show" href={href({ name: "show", library: id, show: s.name })}>
        <div class="thumb">
          {#if s.cover?.has_thumbnail}<img src={thumbUrl(s.cover.id)} alt="" loading="lazy" />{/if}
          {#if s.unwatched}<span class="count">{s.unwatched}</span>{/if}
        </div>
        <div class="title">{s.name}</div>
        <div class="muted small">{s.seasons} season{s.seasons > 1 ? "s" : ""} · {s.episodes.length} episodes</div>
      </a>
    {/each}
  </div>
{:else}
  <div class="grid">
    {#each visible as item (item.id)}
      <Card {item} />
    {/each}
  </div>
{/if}

<style>
  .head { margin-bottom: 20px; }
  .head h1 { margin: 0; }
  .thumb { position: relative; aspect-ratio: 16/9; border-radius: var(--radius); overflow: hidden; background: var(--bg-3); border: 1px solid var(--line); }
  .show:hover .thumb { border-color: var(--accent); }
  img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .count { position: absolute; top: 8px; right: 8px; background: var(--accent); color: var(--accent-ink); font-weight: 700; font-size: 0.75rem; padding: 2px 8px; border-radius: 999px; }
  .title { margin-top: 8px; font-weight: 600; }
</style>
