<script lang="ts">
  import type { MediaItem } from "../api/gen/MediaItem";
  import Thumb from "./Thumb.svelte";
  import Poster from "./Poster.svelte";
  import { href, morphKey } from "../router.svelte";
  import { albumHref } from "../music.svelte";
  import { episodeLabel, progressFraction, runtime } from "../format";
  import { artUrl, groupArtUrl } from "../api/client";
  import { itemTitle, itemYear, showTitle } from "../meta";
  import { prefetchItem } from "../api/queries";

  let { item, link }: { item: MediaItem; link?: string } = $props();
  /** Its page (or player) opens instantly: load it while the pointer is here. */
  const preload = () => item.kind !== "track" && prefetchItem(item.id);
  const progress = $derived(progressFraction(item));
  // Movies: a tall poster card. Episodes: their own picture (TMDB still, else
  // a frame of the video), two poster columns wide and as tall as a poster,
  // so a shelf of both stays lined up. Songs and audiobook parts keep their
  // wide picture.
  const episode = $derived(item.kind === "episode");
  const tall = $derived(item.kind !== "track" && !episode);
  const still = $derived(item.meta?.has_backdrop ? artUrl(item.id, "backdrop") : null);
  const showArt = $derived(
    item.group?.has_backdrop
      ? groupArtUrl(item.group.id, "backdrop")
      : item.group?.has_poster
        ? groupArtUrl(item.group.id, "poster")
        : null,
  );
  const title = $derived(item.kind === "episode" ? showTitle(item) : itemTitle(item));
  const year = $derived(itemYear(item));
  // A movie's poster, title and year move to its page (router.svelte.ts).
  // Not episodes: their card shows the show, their page the episode.
  const morph = $derived(item.kind === "movie" && !link ? morphKey({ name: "item", id: item.id }) : null);
</script>

<a
  class={["group block min-w-0", episode && "col-span-2"]}
  data-morph-card
  href={link ?? (item.kind === "track" ? albumHref(item) : href({ name: "item", id: item.id }))}
  onmouseenter={preload}
  onfocus={preload}
>
  <div
    data-morph={morph ? "poster" : undefined}
    data-morph-id={morph}
    class={[
      "relative overflow-hidden rounded-[10px] border border-line bg-surface-3 transition group-hover:-translate-y-0.5 group-hover:border-accent",
      tall ? "aspect-[2/3]" : episode ? "aspect-[7/5]" : "aspect-video",
    ]}
  >
    {#if tall}
      <Poster {item} loading="lazy" />
    {:else if episode && still}
      <img class="block size-full object-cover" src={still} alt="" loading="lazy" />
    {:else if episode && !item.has_thumbnail && showArt}
      <img class="block size-full object-cover" src={showArt} alt="" loading="lazy" />
    {:else if item.has_thumbnail}
      <Thumb {item} class="block size-full object-cover" loading="lazy" />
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
  <div class="mt-2 truncate font-semibold" {title}>
    <span class="inline-block max-w-full truncate align-top" data-morph={morph ? "title" : undefined} data-morph-id={morph}
      >{title}</span
    >
  </div>
  <div class="truncate text-sm text-muted" data-morph={morph ? "meta" : undefined} data-morph-id={morph}>
    {#if item.kind === "episode"}
      {episodeLabel(item)} · {itemTitle(item)}
    {:else if item.kind === "track"}
      {item.artist ?? ""} · {item.album ?? ""}
    {:else}
      {year ?? ""}{#if year && item.info?.duration_secs}{" · "}{/if}{#if item.info?.duration_secs}{runtime(item.info.duration_secs)}{/if}
    {/if}
  </div>
</a>
