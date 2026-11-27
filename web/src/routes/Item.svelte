<script lang="ts">
  import { api, thumbUrl } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import type { OptimizeProfile } from "../api/gen/OptimizeProfile";
  import type { PlaybackDecision } from "../api/gen/PlaybackDecision";
  import { detectCaps } from "../caps";
  import { bytes, duration, episodeLabel, resolution, runtime } from "../format";
  import { href } from "../router.svelte";
  import { live } from "../store.svelte";

  let { id }: { id: number } = $props();
  let item = $state<MediaItem | null>(null);
  let decision = $state<PlaybackDecision | null>(null);
  let error = $state("");
  let profile = $state<OptimizeProfile>("h264_aac");

  $effect(() => {
    live.version;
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

{#if error}<p class="error">{error}</p>{/if}
{#if item}
  <div class="layout">
    <div class="poster">
      {#if item.has_thumbnail}<img src={thumbUrl(item.id)} alt="" />{/if}
    </div>
    <div class="details">
      {#if item.kind === "episode" && item.show_title}
        <a class="muted" href={href({ name: "show", library: item.library_id, show: item.show_title })}>{item.show_title} · {episodeLabel(item)}</a>
      {/if}
      <h1>{item.title}</h1>
      <div class="row muted">
        {#if item.year}<span>{item.year}</span>{/if}
        <span>{runtime(item.info?.duration_secs)}</span>
        {#if resolution(item)}<span class="badge">{resolution(item)}</span>{/if}
        {#if item.info?.video?.hdr}<span class="badge">HDR</span>{/if}
        {#if item.progress?.watched}<span class="badge">Watched</span>{/if}
      </div>

      <div class="row actions">
        {#if resumeAt}
          <a class="button primary" href={href({ name: "play", id })}>▶ Resume from {duration(resumeAt)}</a>
          <a class="button" href={href({ name: "play", id, from: 0 })}>Start over</a>
        {:else}
          <a class="button primary" href={href({ name: "play", id })}>▶ Play</a>
        {/if}
        <button onclick={() => setWatched(!item?.progress?.watched)}>
          {item.progress?.watched ? "Mark unwatched" : "Mark watched"}
        </button>
      </div>

      {#if decision}
        <p class="small muted">
          On this device: <strong>{modeLabel[decision.mode]}</strong> — {decision.reason}
        </p>
      {/if}

      <div class="card">
        <h2>File</h2>
        <dl>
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
        </dl>
      </div>

      <div class="card">
        <h2>Optimized version</h2>
        <p class="muted small">
          A pre-converted copy that plays directly on any device, with no live transcoding. The original is untouched.
        </p>
        {#if item.optimized}
          <p>
            <span class="badge">{item.optimized.profile === "h264_aac" ? "H.264 / AAC" : "AV1 / Opus"}</span>
            {bytes(item.optimized.size)}
          </p>
          <button class="danger" onclick={removeOptimized}>Delete optimized copy</button>
        {:else if job}
          <div class="row">
            <progress max="1" value={job.progress}></progress>
            <span class="small">{Math.round(job.progress * 100)}% {job.status === "queued" ? "(queued)" : ""}</span>
            <button onclick={() => api.cancelJob(job.id)}>Cancel</button>
          </div>
        {:else}
          <div class="row">
            <select bind:value={profile}>
              <option value="h264_aac">H.264 / AAC (MP4): Chrome, Edge, Safari, Firefox</option>
              <option value="av1_opus">AV1 / Opus (WebM): any Chromium incl. desktop app, Firefox</option>
            </select>
            <button onclick={optimize}>Optimize</button>
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .layout { display: grid; grid-template-columns: minmax(260px, 480px) 1fr; gap: 32px; align-items: start; }
  @media (max-width: 900px) { .layout { grid-template-columns: 1fr; } }
  .poster { aspect-ratio: 16/9; border-radius: var(--radius); overflow: hidden; background: var(--bg-3); }
  .poster img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .details { display: grid; gap: 14px; min-width: 0; }
  .details h1 { margin: 0; }
  .actions { margin: 6px 0; }
  dl { display: grid; grid-template-columns: max-content 1fr; gap: 6px 16px; margin: 0; }
  dt { color: var(--muted); }
  dd { margin: 0; word-break: break-word; }
  progress { width: 240px; accent-color: var(--accent); }
</style>
