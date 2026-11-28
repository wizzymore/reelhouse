<script lang="ts">
  import { api } from "../api/client";
  import Thumb from "../components/Thumb.svelte";
  import type { MediaItem } from "../api/gen/MediaItem";
  import { href } from "../router.svelte";
  import { Button } from "../lib/ui";
  import { live } from "../store.svelte";
  import { progressFraction, runtime } from "../format";

  let { library, show }: { library: number; show: string } = $props();
  let episodes = $state<MediaItem[]>([]);

  $effect(() => {
    void live.version;
    api.libraryItems(library).then((items) => (episodes = items.filter((i) => (i.show_title ?? "Unknown show") === show)));
  });

  const seasons = $derived.by(() => {
    const map = new Map<number, MediaItem[]>();
    for (const e of episodes) map.set(e.season ?? 0, [...(map.get(e.season ?? 0) ?? []), e]);
    return [...map.entries()].sort((a, b) => a[0] - b[0]);
  });

  // First unwatched episode, in order.
  const next = $derived(episodes.find((e) => !e.progress?.watched));

  async function toggleWatched(e: MediaItem) {
    await api.progress(e.id, { position_secs: 0, duration_secs: null, watched: !e.progress?.watched });
    live.version++;
  }
</script>

<div class="mb-4 flex items-center gap-2.5">
  <h1 class="m-0">{show}</h1>
  <div class="flex-1"></div>
  {#if next}
    <Button variant="primary" href={href({ name: "play", id: next.id })}>
      ▶ Play S{String(next.season ?? 0).padStart(2, "0")}E{String(next.episode ?? 0).padStart(2, "0")}
    </Button>
  {/if}
</div>

<div class="space-y-8">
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
              {#if e.has_thumbnail}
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
                <strong>{e.episode != null ? `${e.episode}. ` : ""}{e.title}</strong>
              </a>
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
