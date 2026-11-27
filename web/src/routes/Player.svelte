<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { api, url } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import type { PlaybackDecision } from "../api/gen/PlaybackDecision";
  import { detectCaps } from "../caps";
  import { displayTitle, duration as fmt } from "../format";
  import { go } from "../router.svelte";

  let { id, from = null }: { id: number; from?: number | null } = $props();

  let video = $state<HTMLVideoElement>();
  let root = $state<HTMLDivElement>();
  let item = $state<MediaItem | null>(null);
  let decision = $state<PlaybackDecision | null>(null);
  let error = $state("");

  // For live (remux/transcode) streams the video element's clock starts at 0
  // at `offset`; the real position is offset + currentTime.
  let offset = $state(0);
  let cur = $state(0);
  let paused = $state(true);
  let volume = $state(Number(localStorage.getItem("reelhouse.volume") ?? "1"));
  let muted = $state(false);
  let buffering = $state(true);
  let controls = $state(true);
  let menu = $state<"subs" | "audio" | "info" | null>(null);
  let subIndex = $state<number | null>(null);
  /** Lines of the subtitle cues showing right now (we render them ourselves). */
  let cueLines = $state<string[]>([]);

  // Load the track "hidden" so the browser parses and times the cues but
  // doesn't draw them: native rendering sits at the bottom of the video,
  // under our controls. We draw them in an overlay that moves above the controls.
  function subtitleTrack(el: HTMLTrackElement) {
    const track = el.track;
    const update = () => {
      cueLines = Array.from(track.activeCues ?? []).flatMap((c) =>
        (c as VTTCue).text
          .replace(/<[^>]+>/g, "")
          .split("\n")
          .filter((l) => l.trim()),
      );
    };
    track.mode = "hidden";
    track.addEventListener("cuechange", update);
    el.addEventListener("load", () => (track.mode = "hidden"));
    return {
      destroy() {
        track.removeEventListener("cuechange", update);
        cueLines = [];
      },
    };
  }
  let audioTrack = $state<number | null>(null);
  let scrub = $state<number | null>(null);
  let fallbackTried = false;
  let hideTimer: ReturnType<typeof setTimeout> | undefined;
  let saveTimer: ReturnType<typeof setInterval> | undefined;

  const position = $derived(offset + cur);
  const total = $derived(decision?.duration_secs ?? item?.info?.duration_secs ?? 0);
  const subtitle = $derived(decision?.subtitles.find((s) => s.index === subIndex) ?? null);
  const subSrc = $derived(subtitle ? url(subtitle.url) + (decision?.native_seek ? "" : `?start=${offset.toFixed(2)}`) : "");

  async function load(startAt: number, force = false) {
    error = "";
    buffering = true;
    decision = await api.playback(id, { caps: detectCaps(), audio_track: audioTrack, force_transcode: force });
    audioTrack = decision.audio_track;
    setSource(startAt);
  }

  function setSource(t: number) {
    if (!video || !decision) return;
    buffering = true;
    if (decision.native_seek) {
      offset = 0;
      video.src = url(decision.url);
      if (t > 0) video.addEventListener("loadedmetadata", () => video && (video.currentTime = t), { once: true });
    } else {
      offset = t;
      video.src = url(decision.url) + `&start=${t.toFixed(2)}`;
    }
    video.play().catch(() => {});
  }

  function seek(t: number) {
    if (!video || !decision) return;
    t = Math.max(0, Math.min(t, (total || Infinity) - 1));
    if (decision.native_seek) video.currentTime = t;
    else setSource(t);
  }

  function toggle() {
    if (!video) return;
    if (video.paused) video.play().catch(() => {});
    else video.pause();
  }

  function fullscreen() {
    if (document.fullscreenElement) document.exitFullscreen();
    else root?.requestFullscreen();
  }

  function poke() {
    controls = true;
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => {
      if (!paused && !menu) controls = false;
    }, 3000);
  }

  async function saveProgress() {
    if (!item || !total || position < 1) return;
    await api.progress(id, { position_secs: position, duration_secs: total, watched: null }).catch(() => {});
  }

  function back() {
    saveProgress();
    if (history.length > 1) history.back();
    else go({ name: "item", id });
  }

  async function switchAudio(index: number) {
    audioTrack = index;
    menu = null;
    await load(position);
  }

  function onError() {
    // The client claimed support but couldn't play it (e.g. an odd profile):
    // retry once with a full server-side transcode.
    if (!fallbackTried && decision?.mode !== "transcode") {
      fallbackTried = true;
      load(position, true);
    } else {
      error = video?.error?.message || "This video could not be played.";
      buffering = false;
    }
  }

  async function onEnded() {
    await api.progress(id, { position_secs: 0, duration_secs: total, watched: true }).catch(() => {});
    if (item?.kind === "episode") {
      const eps = (await api.libraryItems(item.library_id)).filter((e) => e.show_title === item!.show_title);
      const i = eps.findIndex((e) => e.id === id);
      if (i >= 0 && eps[i + 1]) {
        go({ name: "play", id: eps[i + 1].id, from: 0 });
        return;
      }
    }
    back();
  }

  function onKey(e: KeyboardEvent) {
    if ((e.target as HTMLElement)?.tagName === "INPUT" && (e.target as HTMLInputElement).type !== "range") return;
    poke();
    switch (e.key) {
      case " ":
      case "k":
        e.preventDefault();
        toggle();
        break;
      case "ArrowLeft":
        seek(position - 10);
        break;
      case "ArrowRight":
        seek(position + 30);
        break;
      case "ArrowUp":
        volume = Math.min(1, volume + 0.1);
        break;
      case "ArrowDown":
        volume = Math.max(0, volume - 0.1);
        break;
      case "f":
        fullscreen();
        break;
      case "m":
        muted = !muted;
        break;
      case "Escape":
        if (menu) menu = null;
        else if (!document.fullscreenElement) back();
        break;
    }
  }

  $effect(() => {
    localStorage.setItem("reelhouse.volume", String(volume));
  });

  onMount(async () => {
    try {
      item = await api.item(id);
      const resume = item.progress && !item.progress.watched ? item.progress.position_secs : 0;
      const startAt = from ?? (resume > 30 ? resume - 3 : 0);
      const defSub = item.info?.subtitle_tracks.find((s) => s.text_based && (s.forced || s.default));
      subIndex = defSub?.index ?? null;
      await load(Math.max(0, startAt));
    } catch (e) {
      error = String(e);
    }
    saveTimer = setInterval(() => !paused && saveProgress(), 10_000);
    poke();
  });

  onDestroy(() => {
    clearInterval(saveTimer);
    clearTimeout(hideTimer);
    saveProgress();
    if (video) {
      video.removeAttribute("src");
      video.load(); // closes the HTTP stream so the server stops ffmpeg
    }
  });

  const modeLabel: Record<string, string> = {
    direct: "Direct play",
    remux: "Remux",
    audio_transcode: "Audio conversion",
    transcode: "Transcode",
  };
</script>

<svelte:window onkeydown={onKey} />

<div class="player" class:hide={!controls} bind:this={root} onmousemove={poke} role="application">
  <!-- svelte-ignore a11y_media_has_caption -->
  <video
    bind:this={video}
    bind:currentTime={cur}
    bind:paused
    bind:volume
    bind:muted
    crossorigin="anonymous"
    autoplay
    onclick={toggle}
    ondblclick={fullscreen}
    onwaiting={() => (buffering = true)}
    onplaying={() => (buffering = false)}
    oncanplay={() => (buffering = false)}
    onerror={onError}
    onended={onEnded}
    onpause={saveProgress}
  >
    {#key subSrc}
      {#if subSrc}<track kind="subtitles" src={subSrc} srclang={subtitle?.language ?? "und"} label={subtitle?.label} use:subtitleTrack />{/if}
    {/key}
  </video>

  {#if cueLines.length}
    <div class="subs" class:raised={controls} aria-live="polite">
      {#each cueLines as line, i (i)}<span>{line}</span>{/each}
    </div>
  {/if}

  {#if buffering && !error}<div class="spinner"></div>{/if}
  {#if error}
    <div class="error-box">
      <p>{error}</p>
      <button onclick={back}>Back</button>
    </div>
  {/if}

  <div class="top">
    <button class="ghost" onclick={back}>← Back</button>
    <div class="title">{item ? displayTitle(item) : ""}</div>
  </div>

  <div class="bottom">
    <div class="seek">
      <span>{fmt(scrub ?? position)}</span>
      <input
        type="range"
        min="0"
        max={total || 1}
        step="1"
        value={scrub ?? position}
        oninput={(e) => (scrub = Number(e.currentTarget.value))}
        onchange={(e) => {
          seek(Number(e.currentTarget.value));
          scrub = null;
        }}
      />
      <span>-{fmt(Math.max(0, total - (scrub ?? position)))}</span>
    </div>
    <div class="row">
      <button class="ghost big" onclick={toggle}>{paused ? "▶" : "❚❚"}</button>
      <button class="ghost" onclick={() => seek(position - 10)}>−10s</button>
      <button class="ghost" onclick={() => seek(position + 30)}>+30s</button>
      <button class="ghost" onclick={() => (muted = !muted)}>{muted || volume === 0 ? "🔇" : "🔊"}</button>
      <input class="vol" type="range" min="0" max="1" step="0.05" bind:value={volume} />
      <div class="spacer"></div>

      <div class="menu-wrap">
        <button class="ghost" onclick={() => (menu = menu === "subs" ? null : "subs")}>Subtitles</button>
        {#if menu === "subs"}
          <div class="menu">
            <button class:on={subIndex === null} onclick={() => ((subIndex = null), (menu = null))}>Off</button>
            {#each decision?.subtitles ?? [] as s (s.index)}
              <button class:on={subIndex === s.index} onclick={() => ((subIndex = s.index), (menu = null))}>{s.label}</button>
            {/each}
          </div>
        {/if}
      </div>

      {#if (item?.info?.audio_tracks.length ?? 0) > 1}
        <div class="menu-wrap">
          <button class="ghost" onclick={() => (menu = menu === "audio" ? null : "audio")}>Audio</button>
          {#if menu === "audio"}
            <div class="menu">
              {#each item?.info?.audio_tracks ?? [] as a (a.index)}
                <button class:on={audioTrack === a.index} onclick={() => switchAudio(a.index)}>
                  {a.title ?? a.language ?? `Track ${a.index + 1}`} · {a.codec} {a.channels}ch
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}

      <div class="menu-wrap">
        <button class="ghost" onclick={() => (menu = menu === "info" ? null : "info")}>Info</button>
        {#if menu === "info" && decision}
          <div class="menu info">
            <strong>{modeLabel[decision.mode]}</strong>
            <span>{decision.reason}</span>
            <span>{decision.container} · {decision.video_codec} · {decision.audio_codec || "no audio"}</span>
            <span class="muted">Client decodes: {detectCaps().video_codecs.join(", ")} / {detectCaps().audio_codecs.join(", ")}</span>
          </div>
        {/if}
      </div>

      <button class="ghost" onclick={fullscreen}>⛶</button>
    </div>
  </div>
</div>

<style>
  .player { position: fixed; inset: 0; background: #000; color: #fff; overflow: hidden; }
  .player.hide { cursor: none; }
  video { width: 100%; height: 100%; display: block; background: #000; }
  .subs {
    position: absolute; left: 5%; right: 5%; bottom: 6%;
    display: flex; flex-direction: column; align-items: center; gap: 0.15em;
    font-size: clamp(18px, 2.6vw, 44px); line-height: 1.25; text-align: center;
    pointer-events: none; transition: bottom 0.25s;
  }
  /* Clear the seek bar and buttons while they're visible. */
  .subs.raised { bottom: 130px; }
  .subs span {
    background: #000b; color: #fff; padding: 0.05em 0.4em; border-radius: 4px;
    text-shadow: 0 1px 2px #000;
  }

  .top, .bottom { position: absolute; left: 0; right: 0; padding: 16px 24px; transition: opacity 0.25s; }
  .hide .top, .hide .bottom { opacity: 0; pointer-events: none; }
  .top { top: 0; display: flex; align-items: center; gap: 16px; background: linear-gradient(#000c, transparent); }
  .title { font-weight: 600; font-size: 1.1rem; }
  .bottom { bottom: 0; background: linear-gradient(transparent, #000d); display: grid; gap: 6px; }
  .seek { display: flex; align-items: center; gap: 12px; font-variant-numeric: tabular-nums; font-size: 0.9rem; }
  .seek input { flex: 1; accent-color: var(--accent); }
  .vol { width: 100px; accent-color: var(--accent); }
  button.ghost { color: #fff; }
  button.ghost:hover { background: #fff2; }
  .big { font-size: 1.2rem; width: 48px; justify-content: center; }

  .menu-wrap { position: relative; }
  .menu {
    position: absolute; bottom: 44px; right: 0; min-width: 220px; max-height: 50vh; overflow: auto;
    display: grid; gap: 2px; padding: 6px; background: #15171ccc; backdrop-filter: blur(10px);
    border: 1px solid #ffffff22; border-radius: 10px;
  }
  .menu button { background: transparent; border: none; color: #fff; justify-content: flex-start; text-align: left; }
  .menu button:hover { background: #fff2; }
  .menu button.on { color: var(--accent); font-weight: 600; }
  .menu.info { padding: 12px; gap: 6px; min-width: 320px; font-size: 0.85rem; }

  .spinner {
    position: absolute; top: 50%; left: 50%; width: 48px; height: 48px; margin: -24px;
    border: 4px solid #fff3; border-top-color: var(--accent); border-radius: 50%; animation: spin 0.8s linear infinite;
    pointer-events: none;
  }
  @keyframes spin { to { transform: rotate(360deg); } }
  .error-box { position: absolute; inset: 0; display: grid; place-content: center; gap: 12px; text-align: center; background: #000a; }
</style>
