<script lang="ts">
  import { api } from "../api/client";
  import Thumb from "../components/Thumb.svelte";
  import type { MediaItem } from "../api/gen/MediaItem";
  import type { OptimizeProfile } from "../api/gen/OptimizeProfile";
  import type { PlaybackDecision } from "../api/gen/PlaybackDecision";
  import { detectCaps } from "../caps";
  import { bytes, duration, episodeLabel, resolution, runtime } from "../format";
  import { href } from "../router.svelte";
  import { Badge, Button, Card, DescriptionList, Select } from "../lib/ui";
  import { live } from "../store.svelte";

  let { id }: { id: number } = $props();
  let item = $state<MediaItem | null>(null);
  let decision = $state<PlaybackDecision | null>(null);
  let error = $state("");
  let profile = $state<OptimizeProfile>("h264_aac");

  $effect(() => {
    void live.version;
    api.item(id).then(async (i) => {
      item = i;
      // Show how *this* client would play it.
      decision = await api.playback(id, { caps: detectCaps(), audio_track: null, force_transcode: false }).catch(() => null);
    }, (e) => (error = String(e)));
  });

  const job = $derived(live.jobs.find((j) => j.item_id === id && (j.status === "running" || j.status === "queued")));
  const resumeAt = $derived(item?.progress && !item.progress.watched && item.progress.position_secs > 30 ? item.progress.position_secs : 0);

  // Prefer a profile this client can play directly.
  $effect(() => {
    const caps = detectCaps();
    profile = caps.video_codecs.includes("h264") && caps.audio_codecs.includes("aac") ? "h264_aac" : "av1_opus";
  });

  async function optimize() {
    try {
      await api.optimize(id, profile);
    } catch (e) {
      error = String(e);
    }
  }

  async function removeOptimized() {
    await api.deleteOptimized(id);
    live.version++;
  }

  async function setWatched(watched: boolean) {
    await api.progress(id, { position_secs: 0, duration_secs: null, watched });
    live.version++;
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
  <div class="grid items-start gap-8 min-[900px]:grid-cols-[minmax(260px,480px)_1fr]">
    <div class="aspect-video overflow-hidden rounded-[10px] bg-surface-3">
      {#if item.has_thumbnail}<Thumb {item} class="block size-full object-cover" />{/if}
    </div>
    <div class="grid min-w-0 gap-3.5">
      {#if item.kind === "episode" && item.show_title}
        <a class="text-muted hover:text-fg" href={href({ name: "show", library: item.library_id, show: item.show_title })}>
          {item.show_title} · {episodeLabel(item)}
        </a>
      {/if}
      <h1 class="m-0">{item.title}</h1>
      <div class="flex flex-wrap items-center gap-2.5 text-muted">
        {#if item.year}<span>{item.year}</span>{/if}
        <span>{runtime(item.info?.duration_secs)}</span>
        {#if resolution(item)}<Badge>{resolution(item)}</Badge>{/if}
        {#if item.info?.video?.hdr}<Badge>HDR</Badge>{/if}
        {#if item.progress?.watched}<Badge>Watched</Badge>{/if}
      </div>

      <div class="my-1.5 flex flex-wrap items-center gap-2.5">
        {#if resumeAt}
          <Button variant="primary" href={href({ name: "play", id })}>▶ Resume from {duration(resumeAt)}</Button>
          <Button href={href({ name: "play", id, from: 0 })}>Start over</Button>
        {:else}
          <Button variant="primary" href={href({ name: "play", id })}>▶ Play</Button>
        {/if}
        <Button onclick={() => setWatched(!item?.progress?.watched)}>
          {item.progress?.watched ? "Mark unwatched" : "Mark watched"}
        </Button>
      </div>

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
{/if}
