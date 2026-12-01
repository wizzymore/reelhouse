<script lang="ts">
  import { createQuery } from "@tanstack/svelte-query";
  import { artUrl, groupArtUrl } from "../api/client";
  import { createSetWatched, queries } from "../api/queries";
  import Thumb from "../components/Thumb.svelte";
  import MatchDialog from "../components/MatchDialog.svelte";
  import Cast from "../components/Cast.svelte";
  import type { MediaItem } from "../api/gen/MediaItem";
  import { href, morphKey } from "../router.svelte";
  import { Badge, Button, Select } from "../lib/ui";
  import { itemTitle, rating } from "../meta";
  import { progressFraction, runtime } from "../format";

  let { library, show }: { library: number; show: string } = $props();
  const items = createQuery(() => queries.libraryItems(library));
  const episodes = $derived((items.data ?? []).filter((i) => (i.show_title ?? "Unknown show") === show));
  const loaded = $derived(items.isSuccess);
  const setWatched = createSetWatched();
  /** The poster and name move here from the show's card (router.svelte.ts). */
  const morph = $derived(morphKey({ name: "show", library, show }));

  const seasons = $derived.by(() => {
    const map = new Map<number, MediaItem[]>();
    for (const e of episodes) map.set(e.season ?? 0, [...(map.get(e.season ?? 0) ?? []), e]);
    for (const eps of map.values()) eps.sort((a, b) => (a.episode ?? 0) - (b.episode ?? 0));
    // Specials (season 0) last.
    return [...map.entries()].sort((a, b) => (a[0] || Infinity) - (b[0] || Infinity));
  });
  /** Every episode in watching order. */
  const ordered = $derived(seasons.flatMap(([, eps]) => eps));

  /** Where you are in the show: the episode watched or marked most recently — itself if it's
   *  unfinished, otherwise the first unwatched one after it. With no history (or everything after it
   *  watched), the first unwatched episode. */
  const next = $derived.by(() => {
    let last = -1;
    for (const [i, e] of ordered.entries()) {
      if (e.progress && (last < 0 || e.progress.updated_at > ordered[last].progress!.updated_at)) last = i;
    }
    if (last >= 0 && !ordered[last].progress!.watched) return ordered[last];
    return ordered.slice(last + 1).find((e) => !e.progress?.watched) ?? ordered.find((e) => !e.progress?.watched);
  });

  /** The season picked in the select; until then, the one you're on. */
  let picked = $state<{ show: string; season: number } | null>(null);
  const season = $derived(
    (picked?.show === show ? picked.season : null) ?? next?.season ?? seasons[0]?.[0] ?? 0,
  );
  const seasonEpisodes = $derived(seasons.find(([s]) => s === season)?.[1] ?? []);
  /** The show's details, once looked up (every episode carries them). */
  const info = $derived(episodes.find((e) => e.group)?.group ?? null);
  let matching = $state(false);

  function toggleWatched(e: MediaItem) {
    setWatched.mutate({ items: [e], watched: !e.progress?.watched });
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
  {#if seasons.length}
    <section>
      <div class="mb-4 flex items-center gap-3">
        {#if seasons.length > 1}
          <Select
            class="text-lg font-semibold"
            title="Season"
            value={season}
            onchange={(ev) => (picked = { show, season: Number(ev.currentTarget.value) })}
          >
            {#each seasons as [s, eps] (s)}
              <option value={s}>{s === 0 ? "Specials" : `Season ${s}`} ({eps.length})</option>
            {/each}
          </Select>
        {:else}
          <h2 class="m-0">{season === 0 ? "Specials" : `Season ${season}`}</h2>
        {/if}
      </div>
      <div class="grid gap-2.5">
        {#each seasonEpisodes as e (e.id)}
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
  {/if}
</div>
