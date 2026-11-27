<script lang="ts">
  import type { MediaItem } from "../api/gen/MediaItem";
  import { thumbUrl } from "../api/client";
  import { href } from "../router.svelte";
  import { albumHref } from "../music.svelte";
  import { displayTitle, episodeLabel, progressFraction, runtime } from "../format";

  let { item, link }: { item: MediaItem; link?: string } = $props();
  const progress = $derived(progressFraction(item));
</script>

<a class="group block min-w-0" href={link ?? (item.kind === "track" ? albumHref(item) : href({ name: "item", id: item.id }))}>
  <div
    class="relative aspect-video overflow-hidden rounded-[10px] border border-line bg-surface-3 transition group-hover:-translate-y-0.5 group-hover:border-accent"
  >
    {#if item.has_thumbnail}
      <img class="block size-full object-cover" src={thumbUrl(item.id)} alt="" loading="lazy" />
    {:else}
      <div class="grid h-full place-content-center text-4xl text-muted">{item.title.slice(0, 1)}</div>
    {/if}
    {#if item.progress?.watched}
      <span
        class="absolute top-2 right-2 grid size-[22px] place-content-center rounded-full bg-accent text-xs font-bold text-accent-ink"
        title="Watched">✓</span
      >
    {/if}
    {#if progress > 0}
      <div class="absolute inset-x-0 bottom-0 h-1 bg-black/50">
        <div class="h-full bg-accent" style:width="{progress * 100}%"></div>
      </div>
    {/if}
  </div>
  <div class="mt-2 truncate font-semibold">{item.kind === "episode" ? displayTitle(item) : item.title}</div>
  <div class="truncate text-sm text-muted">
    {item.kind === "episode" ? item.title : item.kind === "track" ? `${item.artist ?? ""} · ${item.album ?? ""}` : episodeLabel(item)}
    {#if item.info?.duration_secs} · {runtime(item.info.duration_secs)}{/if}
  </div>
</a>
