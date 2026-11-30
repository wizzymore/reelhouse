<script lang="ts">
  import { thumbUrl } from "../api/client";
  import { SKIP_SECS } from "../lib/skip";
  import { Icon } from "../lib/ui";
  import { duration } from "../format";
  import {
    albumHref,
    chapterIndex,
    chapters,
    current,
    music,
    next,
    nextChapter,
    prev,
    prevChapter,
    seek,
    setRate,
    setSleep,
    skip,
    stop,
    toggle,
  } from "../music.svelte";

  const track = $derived(current());
  // While dragging, show the drag position instead of the playing one.
  let dragging = $state<number | null>(null);
  const shown = $derived(dragging ?? music.time);
  const chapter = $derived(music.book ? (chapters()[chapterIndex()] ?? null) : null);

  const RATES = [0.75, 1, 1.1, 1.25, 1.5, 1.75, 2];
  // Re-render the sleep countdown every few seconds.
  let now = $state(Date.now());
  $effect(() => {
    if (!music.sleepAt) return;
    const t = setInterval(() => (now = Date.now()), 5000);
    return () => clearInterval(t);
  });
  const sleepLeft = $derived(music.sleepAt ? Math.max(0, Math.ceil((music.sleepAt - now) / 60_000)) : 0);

  const btn =
    "grid size-9 cursor-pointer place-content-center rounded-full hover:bg-surface-3 disabled:cursor-default disabled:opacity-40";
  const small = "cursor-pointer rounded-md border border-line bg-surface-3 px-1.5 py-1 text-xs text-fg";
</script>

{#if track}
  <div
    class="fixed inset-x-0 bottom-0 z-40 grid grid-cols-[minmax(0,1fr)_minmax(0,2fr)_minmax(0,1fr)] items-center gap-4 border-t border-line bg-surface-2/95 px-4 py-2.5 backdrop-blur"
  >
    <a class="flex min-w-0 items-center gap-3" href={albumHref(track)}>
      <div class="size-12 shrink-0 overflow-hidden rounded-md bg-surface-3">
        {#if track.has_thumbnail}
          <img class="block size-full object-cover" src={thumbUrl(track.id)} alt="" />
        {:else}
          <div class="grid h-full place-content-center text-muted">{music.book ? "📖" : "♪"}</div>
        {/if}
      </div>
      <div class="min-w-0">
        {#if music.book}
          <div class="truncate font-semibold">{track.album ?? track.title}</div>
          <div class="truncate text-sm text-muted">
            {chapter?.title ?? (music.queue.length > 1 ? track.title : (track.artist ?? ""))}
          </div>
        {:else}
          <div class="truncate font-semibold">{track.title}</div>
          <div class="truncate text-sm text-muted">{track.artist ?? ""}{track.album ? ` · ${track.album}` : ""}</div>
        {/if}
      </div>
    </a>

    <div class="grid justify-items-center gap-1">
      <div class="flex items-center gap-2">
        {#if music.book}
          <button class={btn} title="Previous chapter" onclick={prevChapter}><Icon name="previous" class="size-5" /></button>
          <button class={btn} title="Back {SKIP_SECS} seconds" onclick={() => skip(-SKIP_SECS)}><Icon name="back10" /></button>
        {:else}
          <button class={btn} title="Previous" onclick={prev}><Icon name="previous" class="size-5" /></button>
        {/if}
        <button
          class="grid size-10 cursor-pointer place-content-center rounded-full bg-fg text-surface"
          title={music.playing ? "Pause" : "Play"}
          onclick={toggle}><Icon name={music.playing ? "pause" : "play"} class="size-5" /></button
        >
        {#if music.book}
          <button class={btn} title="Forward {SKIP_SECS} seconds" onclick={() => skip(SKIP_SECS)}><Icon name="forward10" /></button>
          <button
            class={btn}
            title="Next chapter"
            disabled={chapterIndex() >= chapters().length - 1 && music.index >= music.queue.length - 1}
            onclick={nextChapter}><Icon name="next" class="size-5" /></button
          >
        {:else}
          <button class={btn} title="Next" disabled={music.index >= music.queue.length - 1} onclick={next}><Icon name="next" class="size-5" /></button>
        {/if}
      </div>
      <div class="flex w-full items-center gap-2 text-xs text-muted tabular-nums">
        <span class="w-14 text-right">{duration(shown)}</span>
        <input
          class="flex-1 accent-accent"
          type="range"
          min="0"
          max={music.duration || 1}
          step="0.1"
          value={shown}
          oninput={(e) => (dragging = Number(e.currentTarget.value))}
          onchange={(e) => {
            seek(Number(e.currentTarget.value));
            dragging = null;
          }}
        />
        <span class="w-14">{music.book ? `-${duration(Math.max(0, music.duration - shown))}` : duration(music.duration)}</span>
      </div>
    </div>

    <div class="flex items-center justify-end gap-2 text-sm text-muted">
      {#if music.loading && music.playing}<span>Loading…</span>{/if}
      {#if music.book}
        <select
          class={small}
          title="Speed"
          value={music.rate}
          onchange={(e) => setRate(Number(e.currentTarget.value))}
        >
          {#each RATES as r (r)}<option value={r}>{r}×</option>{/each}
        </select>
        <select
          class={small}
          title="Sleep timer"
          value={music.sleepEndOfChapter ? "chapter" : music.sleepAt ? "on" : ""}
          onchange={(e) => {
            const v = e.currentTarget.value;
            setSleep(v === "" ? null : v === "chapter" ? "chapter" : Number(v));
          }}
        >
          <option value="">{music.sleepAt ? `☾ ${sleepLeft} min` : "☾ Off"}</option>
          {#if music.sleepAt}<option value="on" hidden>☾ {sleepLeft} min</option>{/if}
          {#each [5, 15, 30, 45, 60] as m (m)}<option value={m}>{m} min</option>{/each}
          <option value="chapter">End of chapter</option>
        </select>
      {:else}
        <span>{music.index + 1} / {music.queue.length}</span>
      {/if}
      <button class={btn} title="Stop" onclick={stop}><Icon name="close" class="size-5" /></button>
    </div>
  </div>
{/if}
