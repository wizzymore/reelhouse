<script lang="ts">
  // Streaming diagnostics over the video player (Ctrl+Alt+Shift+D): what the
  // server decided, what the element is doing, how much is buffered, frame
  // and byte counters, and the last media events. Read twice a second.
  import type { MediaItem } from "../api/gen/MediaItem";
  import type { PlaybackDecision } from "../api/gen/PlaybackDecision";
  import { detectCaps } from "../caps";

  let {
    video,
    item,
    decision,
    offset,
    subtitle,
    audioTrack,
    error,
    onclose,
  }: {
    video: HTMLVideoElement | undefined;
    item: MediaItem | null;
    decision: PlaybackDecision | null;
    /** Real time at the element's 0 (live streams start at the seek point). */
    offset: number;
    subtitle: number | null;
    audioTrack: number | null;
    error: string;
    onclose: () => void;
  } = $props();

  // WebKit (the macOS and Linux apps) counts decoded bytes; Chromium doesn't.
  type WebKitCounters = { webkitVideoDecodedByteCount?: number; webkitAudioDecodedByteCount?: number };

  const READY = ["HAVE_NOTHING", "HAVE_METADATA", "HAVE_CURRENT_DATA", "HAVE_FUTURE_DATA", "HAVE_ENOUGH_DATA"];
  const NETWORK = ["EMPTY", "IDLE", "LOADING", "NO_SOURCE"];
  const EVENTS = ["loadstart", "loadedmetadata", "canplay", "playing", "waiting", "stalled", "seeking", "seeked", "pause", "ended", "error", "emptied", "ratechange"];

  let lines = $state<[string, string][][]>([]);
  let log = $state<string[]>([]);
  let waits = 0;
  let stalls = 0;
  let last: { t: number; frames: number; bytes: number | null } | null = null;
  let fps = 0;
  let kbps: number | null = null;

  const secs = (n: number) => (Number.isFinite(n) ? n.toFixed(3) : String(n));
  const mb = (n: number) => `${(n / 1e6).toFixed(1)} MB`;

  // Event log (newest first), with stall counters.
  $effect(() => {
    const v = video;
    if (!v) return;
    const t0 = performance.now();
    const on = (e: Event) => {
      if (e.type === "waiting") waits++;
      if (e.type === "stalled") stalls++;
      const at = ((performance.now() - t0) / 1000).toFixed(1).padStart(6);
      log = [`${at}s  ${e.type}  t=${secs(offset + v.currentTime)}`, ...log].slice(0, 12);
    };
    for (const e of EVENTS) v.addEventListener(e, on);
    return () => EVENTS.forEach((e) => v.removeEventListener(e, on));
  });

  function sample() {
    const v = video;
    if (!v) return;
    const now = performance.now();
    const q = v.getVideoPlaybackQuality?.();
    const w = v as HTMLVideoElement & WebKitCounters;
    const bytes =
      w.webkitVideoDecodedByteCount != null ? w.webkitVideoDecodedByteCount + (w.webkitAudioDecodedByteCount ?? 0) : null;
    const frames = q?.totalVideoFrames ?? 0;
    if (last && now > last.t) {
      const dt = (now - last.t) / 1000;
      fps = Math.max(0, (frames - last.frames) / dt);
      kbps = bytes != null && last.bytes != null ? Math.max(0, ((bytes - last.bytes) * 8) / 1000 / dt) : null;
    }
    last = { t: now, frames, bytes };

    const pos = offset + v.currentTime;
    const ranges = Array.from({ length: v.buffered.length }, (_, i) => [offset + v.buffered.start(i), offset + v.buffered.end(i)]);
    const ahead = Math.max(0, (ranges.find(([a, b]) => a <= pos + 0.5 && pos < b)?.[1] ?? pos) - pos);
    const caps = detectCaps();
    const info = item?.info;
    const src = info?.video;

    lines = [
      [
        ["Item", item ? `${item.id} · ${item.title}` : "—"],
        ["File", item ? `${item.file_name} (${mb(item.size)})` : "—"],
        ["Source", info ? `${info.container} · ${src ? `${src.codec}${src.profile ? ` ${src.profile}` : ""} ${src.width}×${src.height}${src.frame_rate ? ` @ ${src.frame_rate.toFixed(3)}` : ""}${src.hdr ? " HDR" : ""}${src.bit_depth ? ` ${src.bit_depth}-bit` : ""}` : "no video"}${info.bitrate ? ` · ${Math.round(info.bitrate / 1000)} kbps` : ""}` : "—"],
      ],
      [
        ["Mode", decision ? `${decision.mode} — ${decision.reason}` : "—"],
        ["Stream", decision ? `${decision.mime} · ${decision.container} · ${decision.video_codec} / ${decision.audio_codec || "no audio"}` : "—"],
        ["Seeking", decision ? (decision.native_seek ? "native (whole file)" : `live, restarted at ${secs(offset)}`) : "—"],
        ["URL", decision?.url ?? "—"],
        ["Tracks", `audio ${audioTrack ?? decision?.audio_track ?? "—"} · subtitle ${subtitle ?? "off"}`],
      ],
      [
        ["Position", `${secs(pos)} / ${secs(decision?.duration_secs ?? info?.duration_secs ?? NaN)}  (element ${secs(v.currentTime)}, duration ${secs(v.duration)})`],
        ["State", `${v.paused ? "paused" : "playing"}${v.seeking ? ", seeking" : ""}${v.ended ? ", ended" : ""} · ready ${READY[v.readyState]} · network ${NETWORK[v.networkState]}`],
        ["Rate / volume", `${v.playbackRate}× · ${Math.round(v.volume * 100)}%${v.muted ? " (muted)" : ""}`],
        ["Buffered ahead", `${ahead.toFixed(1)} s`],
        ["Buffered ranges", ranges.length ? ranges.map(([a, b]) => `${secs(a)}–${secs(b)}`).join(", ") : "none"],
        ["Waiting / stalled", `${waits} / ${stalls}`],
      ],
      [
        ["Video size", `${v.videoWidth}×${v.videoHeight}`],
        ["Frames", q ? `${q.totalVideoFrames} total · ${q.droppedVideoFrames} dropped · ${q.corruptedVideoFrames ?? 0} corrupted · ${fps.toFixed(1)} fps` : "not reported"],
        ["Decoded", bytes != null ? `${mb(bytes)}${kbps != null ? ` · ${Math.round(kbps)} kbps` : ""}` : "not reported by this browser"],
      ],
      [
        ["Client", `${caps.video_codecs.join(", ")} / ${caps.audio_codecs.join(", ")}${caps.hls ? " · HLS" : ""}`],
        ["User agent", navigator.userAgent],
        ["Error", error || (v.error ? `${v.error.code} ${v.error.message}` : "none")],
      ],
    ];
  }

  $effect(() => {
    sample();
    const t = setInterval(sample, 500);
    return () => clearInterval(t);
  });
</script>

<div
  class="absolute top-3 left-3 z-30 max-h-[calc(100%-1.5rem)] w-[min(760px,calc(100%-1.5rem))] overflow-auto rounded-lg bg-black/75 p-4 font-mono text-xs leading-relaxed text-white select-text"
  role="dialog"
  aria-label="Streaming diagnostics"
>
  <div class="mb-2 flex items-center justify-between">
    <strong>Streaming diagnostics</strong>
    <button class="cursor-pointer px-2 text-white/60 hover:text-white" title="Close (Ctrl+Alt+Shift+D)" onclick={onclose}>✕</button>
  </div>
  {#each lines as group, i (i)}
    <dl class="mb-2 grid grid-cols-[9rem_1fr] gap-x-3">
      {#each group as [k, v] (k)}
        <dt class="text-white/55">{k}</dt>
        <dd class="m-0 break-all">{v}</dd>
      {/each}
    </dl>
  {/each}
  <div class="text-white/55">Events</div>
  <pre class="m-0 whitespace-pre-wrap">{log.join("\n") || "none yet"}</pre>
</div>
