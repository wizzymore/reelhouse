<script lang="ts">
  import { createQuery } from "@tanstack/svelte-query";
  import { thumbUrl } from "../api/client";
  import { createSetWatched, queries } from "../api/queries";
  import type { MediaItem } from "../api/gen/MediaItem";
  import MatchDialog from "../components/MatchDialog.svelte";
  import { Badge, Button, Icon } from "../lib/ui";
  import { groupCoverUrl } from "../meta";
  import { href, morphKey } from "../router.svelte";
  import { duration, runtime } from "../format";
  import {
    albumOf,
    bookProgress,
    current,
    music,
    playBook,
    playTracks,
    seek,
    toggle,
  } from "../music.svelte";

  /** An album of a music library, or a book of an audiobook library. */
  let { library, artist, album }: { library: number; artist: string; album: string } = $props();
  const items = createQuery(() => queries.libraryItems(library));
  const libraries = createQuery(() => queries.libraries());
  const tracks = $derived(
    (items.data ?? []).filter((t) => {
      const a = albumOf(t);
      return a.artist === artist && a.album === album;
    }),
  );
  const loaded = $derived(items.isSuccess);
  const setWatched = createSetWatched();

  const book = $derived(libraries.data?.find((l) => l.id === library)?.kind === "audiobooks");

  const cover = $derived(tracks.find((t) => t.has_thumbnail));
  /** The album's or book's details, once looked up. */
  const info = $derived(tracks.find((t) => t.group)?.group ?? null);
  const year = $derived(tracks.find((t) => t.year)?.year ?? info?.year);
  let matching = $state(false);
  /** The cover and title move here from the album's card (router.svelte.ts). */
  const morph = $derived(morphKey({ name: "album", library, artist, album }));
  const total = $derived(tracks.reduce((s, t) => s + (t.info?.duration_secs ?? 0), 0));
  const discs = $derived(new Set(tracks.map((t) => t.disc ?? 1)).size);
  const playingHere = $derived(current() != null && tracks.some((t) => t.id === current()?.id));
  const progress = $derived(bookProgress(tracks));
  const started = $derived(book && progress.done > 0 && progress.done < progress.total);
  const finished = $derived(book && tracks.length > 0 && tracks.every((t) => t.progress?.watched));
  /** A one-file book: list its chapters instead of the single file. */
  const chapters = $derived(book && tracks.length === 1 ? (tracks[0].info?.chapters ?? []) : []);

  function partFraction(t: MediaItem) {
    const d = t.info?.duration_secs;
    if (t.progress?.watched) return 1;
    return d ? Math.min(1, (t.progress?.position_secs ?? 0) / d) : 0;
  }

  function playChapter(start: number) {
    if (playingHere) seek(start);
    else playTracks(tracks, 0, { book: true, start });
  }

  function markFinished(done: boolean) {
    setWatched.mutate({ items: tracks, watched: done });
  }
</script>

{#if loaded}<span data-ready hidden></span>{/if}
<!-- Like a movie page: the cover fills its column, the details sit beside it. -->
<div class="mb-8 grid items-start gap-8 min-[760px]:grid-cols-[minmax(200px,320px)_minmax(0,1fr)]">
  <div
    class="aspect-square w-full max-w-[320px] overflow-hidden rounded-xl border border-line bg-surface-3"
    data-morph="poster"
    data-morph-id={morph}
  >
    {#if cover}
      <img class="block size-full object-cover" src={thumbUrl(cover.id)} alt="" />
    {:else if groupCoverUrl(tracks[0])}
      <img class="block size-full object-cover" src={groupCoverUrl(tracks[0])} alt="" />
    {:else}
      <div class="grid h-full place-content-center text-6xl text-muted">{book ? "📖" : "♪"}</div>
    {/if}
  </div>
  <div class="min-w-0">
    <div class="text-sm text-muted uppercase">{book ? "Audiobook" : "Album"}</div>
    <h1 class="my-1" title={album}>
      <span class="inline-block" data-morph="title" data-morph-id={morph}>{info?.title ?? album}</span>
    </h1>
    <div class="text-muted">
      <span title={artist}>{book ? "by " : ""}{info?.creator ?? artist}</span>{year ? ` · ${year}` : ""}
      {#if book}
        · {runtime(total)}{chapters.length ? ` · ${chapters.length} chapters` : tracks.length > 1 ? ` · ${tracks.length} parts` : ""}
      {:else}
        · {tracks.length} songs{total ? ` · ${runtime(total)}` : ""}
      {/if}
    </div>
    {#if book && info}
      <div class="mt-1 grid gap-0.5 text-sm text-muted">
        {#if info.subtitle}<div class="text-fg/80 italic">{info.subtitle}</div>{/if}
        {#if info.narrators.length}<div>Narrated by <span class="text-fg">{info.narrators.join(", ")}</span></div>{/if}
        {#if info.series}
          <div>{info.series_position ? `Book ${info.series_position} of ` : ""}<span class="text-fg">{info.series}</span></div>
        {/if}
        {#if info.publisher || info.rating}
          <div>
            {info.publisher ?? ""}{#if info.publisher && info.rating}{" · "}{/if}{#if info.rating}<span title="Audible rating, out of 5">★ {info.rating.toFixed(1)}</span>{/if}
          </div>
        {/if}
      </div>
    {/if}
    {#if info?.genres.length}
      <div class="mt-2 flex flex-wrap gap-1.5">
        {#each info.genres as g (g)}<Badge>{g}</Badge>{/each}
      </div>
    {/if}
    {#if info?.overview}
      <p class="mt-3 mb-0 line-clamp-4 max-w-[70ch] leading-relaxed" title={info.overview}>{info.overview}</p>
    {/if}
    {#if started}
      <div class="mt-3 flex max-w-sm items-center gap-2 text-sm text-muted">
        <div class="h-1 flex-1 rounded bg-surface-3">
          <div class="h-full rounded bg-accent" style:width="{(progress.done / progress.total) * 100}%"></div>
        </div>
        {progress.total - progress.done < 60 ? "Almost done" : `${runtime(progress.total - progress.done)} left`}
      </div>
    {/if}
    <div class="mt-4 flex flex-wrap gap-2.5">
      {#if playingHere}
        <Button variant="primary" onclick={toggle}><Icon name={music.playing ? "pause" : "play"} class="size-4" />{music.playing ? "Pause" : "Resume"}</Button>
      {:else if book}
        <Button variant="primary" disabled={!tracks.length} onclick={() => playBook(tracks)}>
          <Icon name="play" class="size-4" />{started ? "Resume" : finished ? "Listen again" : "Listen"}
        </Button>
      {:else}
        <Button variant="primary" disabled={!tracks.length} onclick={() => playTracks(tracks)}><Icon name="play" class="size-4" />Play</Button>
      {/if}
      {#if book}
        {#if started && !playingHere}
          <Button onclick={() => playTracks(tracks, 0, { book: true })}>Start over</Button>
        {/if}
        <Button variant="ghost" disabled={!tracks.length} onclick={() => markFinished(!finished)}>
          {finished ? "Mark unfinished" : "Mark finished"}
        </Button>
      {:else}
        <Button
          disabled={!tracks.length}
          onclick={() => playTracks([...tracks].sort(() => Math.random() - 0.5))}>⤮ Shuffle</Button
        >
      {/if}
      <Button variant="ghost" href={href({ name: "library", id: library })}>{book ? "All books" : "All albums"}</Button>
      {#if tracks[0]}
        <Button variant="ghost" onclick={() => (matching = true)}>Fix match</Button>
        <MatchDialog item={tracks[0]} books={book} bind:open={matching} />
      {/if}
    </div>
  </div>
</div>

{#if loaded && tracks.length === 0}
  <p class="text-muted">Nothing here.</p>
{/if}

{#if chapters.length}
  <h2>Chapters</h2>
  <div class="grid">
    {#each chapters as c, i (i)}
      {@const active = playingHere && music.time >= c.start_secs && music.time < c.end_secs}
      <button
        class="grid cursor-pointer grid-cols-[2.5rem_1fr_auto] items-center gap-3 rounded-lg px-2 py-2 text-left hover:bg-surface-2 {active
          ? 'text-accent'
          : ''}"
        onclick={() => playChapter(c.start_secs)}
      >
        <span class="text-right text-muted tabular-nums">{active && music.playing ? "♪" : i + 1}</span>
        <span class="truncate">{c.title ?? `Chapter ${i + 1}`}</span>
        <span class="text-sm text-muted tabular-nums">{duration(c.end_secs - c.start_secs)}</span>
      </button>
    {/each}
  </div>
{:else}
  <div class="grid">
    {#each tracks as t, i (t.id)}
      {#if discs > 1 && (i === 0 || (tracks[i - 1].disc ?? 1) !== (t.disc ?? 1))}
        <h3 class="mt-4 mb-1 text-sm text-muted">Disc {t.disc ?? 1}</h3>
      {/if}
      {@const active = current()?.id === t.id}
      <button
        class="grid cursor-pointer grid-cols-[2.5rem_1fr_auto] items-center gap-3 rounded-lg px-2 py-2 text-left hover:bg-surface-2 {active
          ? 'text-accent'
          : ''}"
        onclick={() =>
          active
            ? toggle()
            : book
              ? playTracks(tracks, i, { book: true, start: t.progress?.watched ? 0 : (t.progress?.position_secs ?? 0) })
              : playTracks(tracks, i)}
      >
        <span class="text-right text-muted tabular-nums">{active && music.playing ? "♪" : (t.track ?? i + 1)}</span>
        <span class="min-w-0">
          <span class="block truncate">{t.title}</span>
          {#if t.artist && t.artist !== artist}<span class="block truncate text-sm text-muted">{t.artist}</span>{/if}
          {#if book && partFraction(t) > 0 && partFraction(t) < 1}
            <span class="mt-1 block h-0.5 max-w-48 rounded bg-surface-3">
              <span class="block h-full rounded bg-accent" style:width="{partFraction(t) * 100}%"></span>
            </span>
          {/if}
        </span>
        <span class="text-sm text-muted tabular-nums">
          {book && t.progress?.watched ? "✓ " : ""}{duration(t.info?.duration_secs)}
        </span>
      </button>
    {/each}
  </div>
{/if}
