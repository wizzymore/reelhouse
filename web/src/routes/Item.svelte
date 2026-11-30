<script lang="ts">
  import { createMutation, createQuery } from "@tanstack/svelte-query";
  import { api, artUrl } from "../api/client";
  import { createSetWatched, keys, queries } from "../api/queries";
  import { isActive } from "../live";
  import { queryClient } from "../query";
  import Thumb from "../components/Thumb.svelte";
  import Poster from "../components/Poster.svelte";
  import MatchDialog from "../components/MatchDialog.svelte";
  import Cast from "../components/Cast.svelte";
  import MediaCard from "../components/MediaCard.svelte";
  import Shelf from "../components/Shelf.svelte";
  import { backdropUrl, itemTitle, itemYear, rating, showTitle } from "../meta";
  import type { OptimizeProfile } from "../api/gen/OptimizeProfile";
  import { detectCaps } from "../caps";
  import { bytes, duration, episodeLabel, resolution, runtime } from "../format";
  // Movies: poster, title and year move here from their card (router.svelte.ts).
  import { href, morphKey } from "../router.svelte";
  import { Badge, Button, Card, DescriptionList, Icon, Select } from "../lib/ui";

  let { id }: { id: number } = $props();
  const itemQuery = createQuery(() => queries.item(id));
  const item = $derived(itemQuery.data ?? null);
  // How *this* device would play it, once the item is known.
  const playback = createQuery(() => ({ ...queries.playback(id), enabled: itemQuery.isSuccess }));
  const decision = $derived(playback.data ?? null);
  const similarQuery = createQuery(() => queries.similar(id));
  const similar = $derived(similarQuery.data ?? []);
  const jobs = createQuery(() => queries.jobs());
  let actionError = $state("");
  const error = $derived(itemQuery.error ? String(itemQuery.error) : actionError);
  let profile = $state<OptimizeProfile>("h264_aac");
  let matching = $state(false);

  const job = $derived(jobs.data?.find((j) => j.item_id === id && isActive(j)));
  const resumeAt = $derived(item?.progress && !item.progress.watched && item.progress.position_secs > 30 ? item.progress.position_secs : 0);

  // Prefer a profile this client can play directly.
  $effect(() => {
    const caps = detectCaps();
    profile = caps.video_codecs.includes("h264") && caps.audio_codecs.includes("aac") ? "h264_aac" : "av1_opus";
  });

  // The job shows up through the server's events (src/live.ts).
  const optimizeMutation = createMutation(() => ({
    mutationFn: () => api.optimize(id, profile),
    onError: (e) => (actionError = String(e)),
  }));
  const removeOptimizedMutation = createMutation(() => ({
    mutationFn: () => api.deleteOptimized(id),
    onSettled: () => queryClient.invalidateQueries({ queryKey: keys.item(id) }),
  }));
  const watchedMutation = createSetWatched();

  const optimize = () => optimizeMutation.mutate();
  const removeOptimized = () => removeOptimizedMutation.mutate();
  function setWatched(watched: boolean) {
    if (item) watchedMutation.mutate({ items: [item], watched });
  }

  const modeLabel: Record<string, string> = {
    direct: "Direct play",
    remux: "Remux",
    audio_transcode: "Audio conversion",
    transcode: "Transcode",
  };
</script>

{#if error}<p class="text-danger">{error}</p>{/if}
{#if item}
  <span data-ready hidden></span>
  {@const backdrop = item.kind === "movie" ? backdropUrl(item) : null}
  {@const still = item.kind === "episode" && item.meta?.has_backdrop ? artUrl(item.id, "backdrop") : null}
  {@const morph = item.kind === "movie" ? morphKey({ name: "item", id: item.id }) : null}
  <div
    class={[
      "relative isolate grid items-start gap-8",
      item.kind === "movie" ? "min-[900px]:grid-cols-[minmax(200px,300px)_1fr]" : "min-[900px]:grid-cols-[minmax(260px,480px)_1fr]",
    ]}
  >
    {#if backdrop}
      <!-- The movie's backdrop, faded behind the header (to the page edges). -->
      <div class="pointer-events-none absolute -inset-x-8 -top-6 -z-10 h-[460px] overflow-hidden">
        <img class="size-full object-cover opacity-25" src={backdrop} alt="" />
        <div class="absolute inset-0 bg-gradient-to-b from-transparent to-surface"></div>
      </div>
    {/if}
    <div
      class={["overflow-hidden rounded-[10px] bg-surface-3", item.kind === "movie" ? "aspect-[2/3]" : "aspect-video"]}
      data-morph={morph ? "poster" : undefined}
      data-morph-id={morph}
    >
      {#if item.kind === "movie"}
        <Poster {item} />
      {:else if still}
        <img class="block size-full object-cover" src={still} alt="" />
      {:else if item.has_thumbnail}
        <Thumb {item} class="block size-full object-cover" />
      {/if}
    </div>
    <div class="grid min-w-0 gap-3.5">
      {#if item.kind === "episode" && item.show_title}
        <a class="text-muted hover:text-fg" href={href({ name: "show", library: item.library_id, show: item.show_title })}>
          {showTitle(item)} · {episodeLabel(item)}
        </a>
      {/if}
      <h1 class="m-0">
        <span class="inline-block" data-morph={morph ? "title" : undefined} data-morph-id={morph}>{itemTitle(item)}</span>
      </h1>
      {#if item.meta?.tagline}<p class="m-0 text-muted italic">{item.meta.tagline}</p>{/if}
      <div class="flex flex-wrap items-center gap-2.5 text-muted">
        <span class="inline-flex gap-2.5" data-morph={morph ? "meta" : undefined} data-morph-id={morph}>
          {#if itemYear(item)}<span>{itemYear(item)}</span>{/if}
          <span>{runtime(item.info?.duration_secs)}</span>
        </span>
        {#if item.meta?.rating}<span title="TMDB user score">★ {rating(item.meta.rating)}</span>{/if}
        {#if resolution(item)}<Badge>{resolution(item)}</Badge>{/if}
        {#if item.info?.video?.hdr}<Badge>HDR</Badge>{/if}
        {#if item.progress?.watched}<Badge>Watched</Badge>{/if}
      </div>
      {#if item.meta?.genres.length}
        <div class="flex flex-wrap gap-1.5">
          {#each item.meta.genres as g (g)}<Badge>{g}</Badge>{/each}
        </div>
      {/if}
      {#if item.meta?.overview}<p class="m-0 max-w-[70ch] leading-relaxed">{item.meta.overview}</p>{/if}
      {#if item.meta?.directors.length || item.meta?.collection}
        <div class="text-sm text-muted">
          {#if item.meta.directors.length}Directed by <span class="text-fg">{item.meta.directors.join(", ")}</span>{/if}
          {#if item.meta.directors.length && item.meta.collection}{" · "}{/if}
          {#if item.meta.collection}{item.meta.collection}{/if}
        </div>
      {/if}

      <div class="my-1.5 flex flex-wrap items-center gap-2.5">
        {#if resumeAt}
          <Button variant="primary" href={href({ name: "play", id })}><Icon name="play" class="size-4" />Resume from {duration(resumeAt)}</Button>
          <Button href={href({ name: "play", id, from: 0 })}>Start over</Button>
        {:else}
          <Button variant="primary" href={href({ name: "play", id })}><Icon name="play" class="size-4" />Play</Button>
        {/if}
        <Button onclick={() => setWatched(!item?.progress?.watched)}>
          {item.progress?.watched ? "Mark unwatched" : "Mark watched"}
        </Button>
        <Button variant="ghost" onclick={() => (matching = true)}>
          {item.kind === "episode" ? "Fix show match" : "Fix match"}
        </Button>
      </div>
      <MatchDialog {item} bind:open={matching} />

      {#if decision}
        <p class="text-sm text-muted">
          On this device: <strong>{modeLabel[decision.mode]}</strong> — {decision.reason}
        </p>
      {/if}

      <Card>
        <h2>File</h2>
        <DescriptionList>
          <dt>Name</dt><dd>{item.file_name}</dd>
          <dt>Size</dt><dd>{bytes(item.size)}</dd>
          {#if item.info}
            <dt>Container</dt><dd>{item.info.container}</dd>
            {#if item.info.video}
              <dt>Video</dt>
              <dd>
                {item.info.video.codec}{item.info.video.profile ? ` (${item.info.video.profile})` : ""} ·
                {item.info.video.width}×{item.info.video.height}
                {#if item.info.video.bit_depth}· {item.info.video.bit_depth}-bit{/if}
                {#if item.info.video.frame_rate}· {item.info.video.frame_rate.toFixed(3)} fps{/if}
              </dd>
            {/if}
            <dt>Audio</dt>
            <dd>
              {#each item.info.audio_tracks as a (a.index)}
                <div>{a.language ?? "und"} · {a.codec} · {a.channels}ch {a.title ? `· ${a.title}` : ""}</div>
              {:else}none{/each}
            </dd>
            <dt>Subtitles</dt>
            <dd>
              {#each item.info.subtitle_tracks as s (s.index)}
                <div>{s.language ?? "und"} · {s.codec}{s.text_based ? "" : " (image, not shown in player)"}{s.forced ? " · forced" : ""}</div>
              {:else}none{/each}
            </dd>
          {/if}
        </DescriptionList>
      </Card>

      <Card class="grid justify-items-start gap-2.5">
        <h2 class="m-0">Optimized version</h2>
        <p class="text-sm text-muted">
          A pre-converted copy that plays directly on any device, with no live transcoding. The original is untouched.
        </p>
        {#if item.optimized}
          <p class="flex items-center gap-2">
            <Badge>{item.optimized.profile === "h264_aac" ? "H.264 / AAC" : "AV1 / Opus"}</Badge>
            {bytes(item.optimized.size)}
          </p>
          <Button variant="danger" onclick={removeOptimized}>Delete optimized copy</Button>
        {:else if job}
          <div class="flex flex-wrap items-center gap-2.5">
            <progress class="w-60" max="1" value={job.progress}></progress>
            <span class="text-sm">{Math.round(job.progress * 100)}% {job.status === "queued" ? "(queued)" : ""}</span>
            <Button onclick={() => api.cancelJob(job.id)}>Cancel</Button>
          </div>
        {:else}
          <div class="flex flex-wrap items-center gap-2.5">
            <Select bind:value={profile}>
              <option value="h264_aac">H.264 / AAC (MP4): Chrome, Edge, Safari, Firefox</option>
              <option value="av1_opus">AV1 / Opus (WebM): any Chromium incl. desktop app, Firefox</option>
            </Select>
            <Button onclick={optimize}>Optimize</Button>
          </div>
        {/if}
      </Card>
    </div>
  </div>

  <div class="mt-10 space-y-8">
    <Cast cast={item.meta?.cast ?? []} />
    {#if similar.length}
      <Shelf title="More like this" posters>
        {#each similar as s (s.id)}<MediaCard item={s} />{/each}
      </Shelf>
    {/if}
  </div>
{/if}
