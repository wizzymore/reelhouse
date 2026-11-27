<script lang="ts">
  import type { MediaItem } from "../api/gen/MediaItem";
  import { thumbUrl } from "../api/client";
  import { href } from "../router.svelte";
  import { displayTitle, episodeLabel, progressFraction, runtime } from "../format";

  let { item, link }: { item: MediaItem; link?: string } = $props();
  const progress = $derived(progressFraction(item));
</script>

<a class="card" href={link ?? href({ name: "item", id: item.id })}>
  <div class="thumb">
    {#if item.has_thumbnail}
      <img src={thumbUrl(item.id)} alt="" loading="lazy" />
    {:else}
      <div class="placeholder">{item.title.slice(0, 1)}</div>
    {/if}
    {#if item.progress?.watched}<span class="watched" title="Watched">✓</span>{/if}
    {#if progress > 0}<div class="bar"><div style:width="{progress * 100}%"></div></div>{/if}
  </div>
  <div class="title">{item.kind === "episode" ? displayTitle(item) : item.title}</div>
  <div class="meta muted small">
    {item.kind === "episode" ? item.title : episodeLabel(item)}
    {#if item.info?.duration_secs} · {runtime(item.info.duration_secs)}{/if}
  </div>
</a>

<style>
  .card { display: block; min-width: 0; }
  .thumb {
    position: relative;
    aspect-ratio: 16 / 9;
    border-radius: var(--radius);
    overflow: hidden;
    background: var(--bg-3);
    border: 1px solid var(--line);
    transition: transform 0.15s, border-color 0.15s;
  }
  .card:hover .thumb { transform: translateY(-2px); border-color: var(--accent); }
  img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .placeholder { display: grid; place-content: center; height: 100%; font-size: 2.5rem; color: var(--muted); }
  .watched {
    position: absolute; top: 8px; right: 8px; width: 22px; height: 22px; border-radius: 50%;
    background: var(--accent); color: var(--accent-ink); display: grid; place-content: center; font-size: 0.8rem; font-weight: 700;
  }
  .bar { position: absolute; left: 0; right: 0; bottom: 0; height: 4px; background: #0008; }
  .bar div { height: 100%; background: var(--accent); }
  .title { margin-top: 8px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .meta { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
</style>
