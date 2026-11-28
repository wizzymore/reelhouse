<script lang="ts">
  import { api, artUrl, groupArtUrl } from "../api/client";
  import Thumb from "../components/Thumb.svelte";
  import MatchDialog from "../components/MatchDialog.svelte";
  import Cast from "../components/Cast.svelte";
  import type { MediaItem } from "../api/gen/MediaItem";
  import { href, morphKey } from "../router.svelte";
  import { Badge, Button } from "../lib/ui";
  import { itemTitle, rating } from "../meta";
  import { live } from "../store.svelte";
  import { progressFraction, runtime } from "../format";

  let { library, show }: { library: number; show: string } = $props();
  let episodes = $state<MediaItem[]>([]);
  let loaded = $state(false);
  /** The poster and name move here from the show's card (router.svelte.ts). */
  const morph = $derived(morphKey({ name: "show", library, show }));

  $effect(() => {
    void live.version;
    api.libraryItems(library).then((items) => {
      episodes = items.filter((i) => (i.show_title ?? "Unknown show") === show);
      loaded = true;
    });
  });

  const seasons = $derived.by(() => {
    const map = new Map<number, MediaItem[]>();
    for (const e of episodes) map.set(e.season ?? 0, [...(map.get(e.season ?? 0) ?? []), e]);
    return [...map.entries()].sort((a, b) => a[0] - b[0]);
  });

  // First unwatched episode, in order.
  const next = $derived(episodes.find((e) => !e.progress?.watched));
  /** The show's details, once looked up (every episode carries them). */
  const info = $derived(episodes.find((e) => e.group)?.group ?? null);
  let matching = $state(false);

  async function toggleWatched(e: MediaItem) {
    await api.progress(e.id, { position_secs: 0, duration_secs: null, watched: !e.progress?.watched });
    live.version++;
  }
</script>

{#if loaded}<span data-ready hidden></span>{/if}
<div class="mb-8 flex flex-wrap items-end gap-6">
  {#if info?.has_poster}
    <img
      class="aspect-[2/3] w-44 shrink-0 rounded-xl border border-line object-cover"
      src={groupArtUrl(info.id, "poster")}
      alt=""
      data-morph="poster"
      data-morph-id={morph}
    />
  {/if}
  <div class="grid min-w-0 flex-1 gap-2.5">
    <h1 class="m-0"><span class="inline-block" data-morph="title" data-morph-id={morph}>{info?.title ?? show}</span></h1>
    <div class="flex flex-wrap items-center gap-2.5 text-muted">
      {#if info?.year}<span>{info.year}</span>{/if}
      <span>{seasons.length} season{seasons.length === 1 ? "" : "s"} · {episodes.length} episodes</span>
      {#if info?.rating}<span title="TMDB user score">★ {rating(info.rating)}</span>{/if}
    </div>
    {#if info?.genres.length}
      <div class="flex flex-wrap gap-1.5">
        {#each info.genres as g (g)}<Badge>{g}</Badge>{/each}
      </div>
    {/if}
    {#if info?.overview}<p class="m-0 max-w-[70ch] leading-relaxed">{info.overview}</p>{/if}
    <div class="flex flex-wrap gap-2.5">
      {#if next}
        <Button variant="primary" href={href({ name: "play", id: next.id })}>
          ▶ Play S{String(next.season ?? 0).padStart(2, "0")}E{String(next.episode ?? 0).padStart(2, "0")}
        </Button>
      {/if}
      {#if episodes[0]}
        <Button variant="ghost" onclick={() => (matching = true)}>Fix match</Button>
        <MatchDialog item={episodes[0]} bind:open={matching} />
      {/if}
    </div>
  </div>
</div>

<div class="space-y-8">
  <Cast cast={info?.cast ?? []} />
  {#each seasons as [season, eps] (season)}
    <section>
      <h2>Season {season}</h2>
      <div class="grid gap-2.5">
        {#each eps as e (e.id)}
          <div class="grid grid-cols-[200px_1fr_auto] items-center gap-4 rounded-[10px] p-2 hover:bg-surface-2">
            <a
              class="group relative aspect-video overflow-hidden rounded-lg bg-surface-3"
              href={href({ name: "play", id: e.id })}
            >
              {#if e.meta?.has_backdrop}
                <img class="block size-full object-cover" src={artUrl(e.id, "backdrop")} alt="" loading="lazy" />
              {:else if e.has_thumbnail}
                <Thumb item={e} class="block size-full object-cover" loading="lazy" />
              {/if}
              <span
                class="absolute inset-0 grid place-content-center bg-black/45 text-2xl opacity-0 transition-opacity group-hover:opacity-100"
                >▶</span
              >
              {#if progressFraction(e) > 0}
                <div class="absolute inset-x-0 bottom-0 h-1 bg-black/50">
                  <div class="h-full bg-accent" style:width="{progressFraction(e) * 100}%"></div>
                </div>
              {/if}
            </a>
            <div class="min-w-0">
              <a href={href({ name: "item", id: e.id })}>
                <strong>{e.episode != null ? `${e.episode}. ` : ""}{itemTitle(e)}</strong>
              </a>
              {#if e.meta?.overview}
                <div class="line-clamp-2 text-sm text-muted">{e.meta.overview}</div>
              {/if}
              <div class="truncate text-sm text-muted">{runtime(e.info?.duration_secs)} · {e.file_name}</div>
            </div>
            <Button variant="ghost" size="sm" onclick={() => toggleWatched(e)} title="Toggle watched">
              {e.progress?.watched ? "✓ Watched" : "Mark watched"}
            </Button>
          </div>
        {/each}
      </div>
    </section>
  {/each}
</div>
