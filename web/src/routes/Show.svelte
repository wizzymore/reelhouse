<script lang="ts">
  import { api, thumbUrl } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import { href } from "../router.svelte";
  import { live } from "../store.svelte";
  import { progressFraction, runtime } from "../format";

  let { library, show }: { library: number; show: string } = $props();
  let episodes = $state<MediaItem[]>([]);

  $effect(() => {
    live.version;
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

<div class="row head">
  <h1>{show}</h1>
  <div class="spacer"></div>
  {#if next}
    <a class="button primary" href={href({ name: "play", id: next.id })}>
      ▶ Play S{String(next.season ?? 0).padStart(2, "0")}E{String(next.episode ?? 0).padStart(2, "0")}
    </a>
  {/if}
</div>

{#each seasons as [season, eps] (season)}
  <section>
    <h2>Season {season}</h2>
    <div class="episodes">
      {#each eps as e (e.id)}
        <div class="ep">
          <a class="thumb" href={href({ name: "play", id: e.id })}>
            {#if e.has_thumbnail}<img src={thumbUrl(e.id)} alt="" loading="lazy" />{/if}
            <span class="play">▶</span>
            {#if progressFraction(e) > 0}<div class="bar"><div style:width="{progressFraction(e) * 100}%"></div></div>{/if}
          </a>
          <div class="info">
            <a href={href({ name: "item", id: e.id })}>
              <strong>{e.episode != null ? `${e.episode}. ` : ""}{e.title}</strong>
            </a>
            <div class="muted small">{runtime(e.info?.duration_secs)} · {e.file_name}</div>
          </div>
          <button class="ghost small" onclick={() => toggleWatched(e)} title="Toggle watched">
            {e.progress?.watched ? "✓ Watched" : "Mark watched"}
          </button>
        </div>
      {/each}
    </div>
  </section>
{/each}

<style>
  .head { margin-bottom: 16px; }
  .head h1 { margin: 0; }
  .episodes { display: grid; gap: 10px; }
  .ep { display: grid; grid-template-columns: 200px 1fr auto; gap: 16px; align-items: center; padding: 8px; border-radius: var(--radius); }
  .ep:hover { background: var(--bg-2); }
  .thumb { position: relative; aspect-ratio: 16/9; border-radius: 8px; overflow: hidden; background: var(--bg-3); }
  img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .play { position: absolute; inset: 0; display: grid; place-content: center; font-size: 1.6rem; opacity: 0; background: #0007; transition: opacity 0.15s; }
  .thumb:hover .play { opacity: 1; }
  .bar { position: absolute; left: 0; right: 0; bottom: 0; height: 4px; background: #0008; }
  .bar div { height: 100%; background: var(--accent); }
  .info { min-width: 0; }
  .info .small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
</style>
