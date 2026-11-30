<script lang="ts" module>
  // Set while a player that was in picture in picture closes: the next
  // episode's player (mounted right after) takes the PiP window over;
  // otherwise PiP is closed rather than left showing a black frame.
  let pipHandoff = false;
</script>

<script lang="ts">
  import { musicMediaSession, pause as musicPause } from "../music.svelte";
  import { onDestroy, onMount, untrack } from "svelte";
  import { api, artUrl, thumbUrl, url } from "../api/client";
  import { progressChanged, queries } from "../api/queries";
  import { queryClient } from "../query";
  import type { MediaItem } from "../api/gen/MediaItem";
  import type { PlaybackDecision } from "../api/gen/PlaybackDecision";
  import { detectCaps } from "../caps";
  import { displayTitle, duration as fmt, episodeLabel } from "../format";
  import { autoplayNext, creditsStart, FALLBACK_SECS, introRange, nextCountdown } from "../episodes";
  import { itemTitle } from "../meta";
  import { go } from "../router.svelte";
  import { Button, Menu, MenuItem } from "../lib/ui";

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
  /** HLS failed once in this player: use progressive streams from now on. */
  let hlsFailed = false;
  let errorDetail = $state("");
  let hideTimer: ReturnType<typeof setTimeout> | undefined;
  let saveTimer: ReturnType<typeof setInterval> | undefined;

  const position = $derived(offset + cur);
  const total = $derived(decision?.duration_secs ?? item?.info?.duration_secs ?? 0);
  const subtitle = $derived(decision?.subtitles.find((s) => s.index === subIndex) ?? null);
  const subSrc = $derived(subtitle ? url(subtitle.url) + (decision?.native_seek ? "" : `?start=${offset.toFixed(3)}`) : "");

  async function load(startAt: number, force = false) {
    error = "";
    buffering = true;
    const caps = { ...detectCaps(), hls: detectCaps().hls && !hlsFailed };
    decision = await api.playback(id, { caps, audio_track: audioTrack, force_transcode: force });
    audioTrack = decision.audio_track;
    void setSource(startAt);
  }

  let sourceToken = 0;

  async function setSource(t: number) {
    if (!video || !decision) return;
    const token = ++sourceToken;
    buffering = true;
    if (decision.native_seek) {
      offset = 0;
      video.src = url(decision.url);
      if (t > 0) video.addEventListener("loadedmetadata", () => video && (video.currentTime = t), { once: true });
    } else {
      // Live stream restarted at `t`. When the video is copied (remux, audio
      // conversion) it can only begin on a keyframe, often seconds before `t`;
      // the server says which, and that is what the stream's time 0 is.
      const start = Math.round(t * 100) / 100;
      let zero = start;
      if (start > 0 && decision.mode !== "transcode") {
        zero = await api.seekPoint(id, start).then(
          (p) => p.start,
          () => start,
        );
        if (token !== sourceToken || !video) return; // a newer seek won
      }
      offset = zero;
      video.src = url(decision.url) + `&start=${start.toFixed(2)}`;
    }
    video.play().catch(() => {});
  }

  function seek(t: number) {
    if (!video || !decision) return;
    t = Math.max(0, Math.min(t, (total || Infinity) - 1));
    if (decision.native_seek) video.currentTime = t;
    else void setSource(t);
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

  // Picture in picture: the standard API (Chromium, WebView2, Safari) or
  // WebKit's presentation mode (WKWebView in the macOS app). WebKitGTK and
  // Firefox (which has its own PiP button on videos) offer neither.
  type WebKitVideo = HTMLVideoElement & {
    webkitSupportsPresentationMode?: (mode: string) => boolean;
    webkitSetPresentationMode?: (mode: string) => void;
    webkitPresentationMode?: string;
  };
  const canPip = $derived.by(() => {
    const v = video as WebKitVideo | undefined;
    if (!v) return false;
    if (document.pictureInPictureEnabled && !v.disablePictureInPicture) return true;
    return !!v.webkitSupportsPresentationMode?.("picture-in-picture");
  });
  let pip = $state(false);

  async function togglePip() {
    const v = video as WebKitVideo | undefined;
    if (!v || !canPip) return;
    try {
      if (document.pictureInPictureEnabled) {
        if (document.pictureInPictureElement) await document.exitPictureInPicture();
        else await v.requestPictureInPicture();
      } else {
        v.webkitSetPresentationMode?.(v.webkitPresentationMode === "picture-in-picture" ? "inline" : "picture-in-picture");
      }
    } catch {
      // Refused (e.g. no metadata yet); the button just does nothing.
    }
  }

  // Our subtitle overlay isn't part of the video, so in PiP let the browser
  // draw the cues itself (where it can), and hide them again on return.
  function onPipChange(on: boolean) {
    pip = on;
    for (const t of Array.from(video?.textTracks ?? [])) if (t.mode !== "disabled") t.mode = on ? "showing" : "hidden";
  }

  /** PiP events (not in Svelte's element types, so listened to here). */
  function pipEvents(v: HTMLVideoElement) {
    const enter = () => onPipChange(true);
    const leave = () => onPipChange(false);
    const webkit = () => onPipChange((v as WebKitVideo).webkitPresentationMode === "picture-in-picture");
    v.addEventListener("enterpictureinpicture", enter);
    v.addEventListener("leavepictureinpicture", leave);
    v.addEventListener("webkitpresentationmodechanged", webkit);
    return {
      destroy() {
        v.removeEventListener("enterpictureinpicture", enter);
        v.removeEventListener("leavepictureinpicture", leave);
        v.removeEventListener("webkitpresentationmodechanged", webkit);
      },
    };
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
    // Once the credits roll the episode counts as watched, however long they are.
    const watched = atEnd && item.kind === "episode" ? true : null;
    await api.progress(id, { position_secs: position, duration_secs: total, watched }).catch(() => {});
  }

  // Skip intro, and "Next episode" at the credits (from chapter names, else
  // the last 30 seconds) with a countdown that plays it by itself.
  let next = $state<MediaItem | null>(null);
  const intro = $derived(item ? introRange(item) : null);
  const endsAt = $derived(item ? (creditsStart(item) ?? Math.max(0, total - FALLBACK_SECS)) : Infinity);
  const inIntro = $derived(!!intro && position >= intro.start && position < intro.end - 1);
  const atEnd = $derived(!!total && position >= endsAt);
  /** "Watch credits" hides the card until the next seek back before them. */
  let creditsDismissed = $state(false);
  const showNext = $derived(!!next && atEnd && !creditsDismissed && !error);
  const autoplay = autoplayNext();
  let countdown = $state(nextCountdown());
  $effect(() => {
    if (!atEnd) {
      creditsDismissed = false;
      countdown = nextCountdown();
    }
  });
  $effect(() => {
    if (!showNext || !autoplay || paused || buffering) return;
    const t = setInterval(() => {
      countdown -= 1;
      if (countdown <= 0) playNext();
    }, 1000);
    return () => clearInterval(t);
  });
  $effect(() => {
    // Watched as soon as the credits start (not only at the very end).
    if (atEnd && item?.kind === "episode") untrack(() => void saveProgress());
  });

  // The next episode starts at once: load what its player needs while the
  // credits roll.
  $effect(() => {
    if (!showNext || !next) return;
    void queryClient.prefetchQuery(queries.item(next.id));
    void queryClient.prefetchQuery(queries.next(next.id));
  });

  function playNext() {
    if (!next) return;
    void saveProgress();
    // Instead of this episode in the history, so Back goes to the show.
    go({ name: "play", id: next.id, from: 0 }, { replace: true });
  }

  function back() {
    saveProgress();
    if (history.length > 1) history.back();
    else go({ name: "item", id });
  }

  /** Remember the chosen tracks for this video (server-side, so any device). */
  function saveTracks() {
    void api.setTracks(id, { subtitle: subIndex ?? -1, audio_track: audioTrack }).catch(() => {});
  }

  function chooseSubtitle(index: number | null) {
    subIndex = index;
    menu = null;
    saveTracks();
  }

  async function switchAudio(index: number) {
    audioTrack = index;
    saveTracks();
    menu = null;
    await load(position);
  }

  function onError() {
    const detail = video?.error?.message;
    if (detail) console.warn(`playback failed (${decision?.mode}, ${decision?.url}): ${detail}`);
    // 1. An HLS stream that won't play: same plan as a progressive stream.
    if (!hlsFailed && decision?.mime === "application/vnd.apple.mpegurl") {
      hlsFailed = true;
      void load(position);
    // 2. The client claimed support but couldn't play it (e.g. an odd
    //    profile): retry once with a full server-side transcode.
    } else if (!fallbackTried && decision?.mode !== "transcode") {
      fallbackTried = true;
      void load(position, true);
    } else {
      error = "This video could not be played on this device.";
      errorDetail = detail ?? "";
      buffering = false;
    }
  }

  async function onEnded() {
    await api.progress(id, { position_secs: 0, duration_secs: total, watched: true }).catch(() => {});
    if (next && autoplay) playNext();
    else back();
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
        seek(position + 10);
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
      case "n":
        if (next) playNext();
        break;
      case "Enter":
        if (showNext) {
          e.preventDefault();
          playNext();
        } else if (inIntro && intro) {
          e.preventDefault();
          seek(intro.end);
        }
        break;
      case "p":
        togglePip();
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

  // System media controls and the browser's picture-in-picture window. A
  // live (remux/transcode) stream's own timeline starts at the seek point
  // and only lasts as far as it has arrived, so tell them the real position
  // and length, and seek through our player instead of the element.
  const ms = "mediaSession" in navigator ? navigator.mediaSession : null;
  if (ms) {
    ms.setActionHandler("play", () => video?.play().catch(() => {}));
    ms.setActionHandler("pause", () => video?.pause());
    ms.setActionHandler("seekto", (d) => d.seekTime != null && seek(d.seekTime));
    ms.setActionHandler("seekbackward", (d) => seek(position - (d.seekOffset ?? 10)));
    ms.setActionHandler("seekforward", (d) => seek(position + (d.seekOffset ?? 10)));
    ms.setActionHandler("previoustrack", null);
    ms.setActionHandler("nexttrack", () => playNext());
  }
  $effect(() => {
    if (!ms || !item) return;
    ms.metadata = new MediaMetadata({
      title: displayTitle(item),
      artwork: item.has_thumbnail ? [{ src: thumbUrl(item.id), type: "image/jpeg" }] : [],
    });
  });
  // Paused too: with a position given by the page, the browser keeps
  // counting from it unless it's told playback stopped.
  $effect(() => {
    if (ms) ms.playbackState = paused ? "paused" : "playing";
  });
  $effect(() => {
    if (!ms || !total) return;
    void paused; // resend the exact position on pause and play
    try {
      ms.setPositionState({ duration: total, position: Math.min(Math.max(0, position), total), playbackRate: 1 });
    } catch {
      // Older browsers reject some values; the controls just show less.
    }
  });

  onMount(async () => {
    if (pipHandoff) {
      pipHandoff = false;
      // The old video is still the PiP element, so no click is needed.
      video?.addEventListener(
        "loadedmetadata",
        () => void video?.requestPictureInPicture().catch(() => document.exitPictureInPicture().catch(() => {})),
        { once: true },
      );
    }
    try {
      // From the cache when the item page (or the previous episode) loaded it.
      item = await queryClient.fetchQuery(queries.item(id));
      if (item.kind === "episode")
        void queryClient.fetchQuery(queries.next(id)).then(
          (n) => (next = n),
          () => {},
        );
      const resume = item.progress && !item.progress.watched ? item.progress.position_secs : 0;
      const startAt = from ?? (resume > 30 ? resume - 3 : 0);
      // The tracks chosen last time this video was played, else the file's defaults.
      const prefs = item.track_prefs;
      const textSubs = item.info?.subtitle_tracks.filter((s) => s.text_based) ?? [];
      const savedSub = prefs?.subtitle;
      if (savedSub === -1) subIndex = null;
      else if (savedSub != null && textSubs.some((s) => s.index === savedSub)) subIndex = savedSub;
      else subIndex = textSubs.find((s) => s.forced || s.default)?.index ?? null;
      audioTrack = prefs?.audio_track ?? null;
      await load(Math.max(0, startAt));
    } catch (e) {
      error = String(e);
    }
    saveTimer = setInterval(() => !paused && saveProgress(), 10_000);
    poke();
  });

  onDestroy(() => {
    musicMediaSession();
    clearInterval(saveTimer);
    clearTimeout(hideTimer);
    // Its progress changed: refresh the item, its show and Continue once saved.
    const played = item;
    void saveProgress().finally(() => played && progressChanged(played));
    if (pip && document.pictureInPictureEnabled) {
      pipHandoff = true;
      setTimeout(() => {
        if (!pipHandoff) return; // the next player took it
        pipHandoff = false;
        document.exitPictureInPicture().catch(() => {});
      });
    }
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

  // A video takes over from the music player.
  musicPause();
</script>

<svelte:window onkeydown={onKey} />
<span data-ready hidden></span>

<div
  class={["group/player fixed inset-0 overflow-hidden bg-black text-white", !controls && "controls-hidden cursor-none"]}
  bind:this={root}
  onmousemove={poke}
  role="application"
>
  <!-- svelte-ignore a11y_media_has_caption -->
  <video
    class="block size-full bg-black"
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
    use:pipEvents
  >
    {#key subSrc}
      {#if subSrc}<track kind="subtitles" src={subSrc} srclang={subtitle?.language ?? "und"} label={subtitle?.label} use:subtitleTrack />{/if}
    {/key}
  </video>

  {#if pip}
    <div class="pointer-events-none absolute inset-0 grid place-content-center text-muted">Playing in picture in picture</div>
  {/if}

  {#if cueLines.length && !pip}
    <!-- Sits above the seek bar and buttons while they're visible. -->
    <div
      class={[
        "pointer-events-none absolute inset-x-[5%] flex flex-col items-center gap-[0.15em] text-center text-[clamp(18px,2.6vw,44px)] leading-tight transition-[bottom] duration-250",
        controls ? "bottom-[130px]" : "bottom-[6%]",
      ]}
      aria-live="polite"
    >
      {#each cueLines as line, i (i)}
        <span class="rounded bg-black/70 px-[0.4em] py-[0.05em] text-white [text-shadow:0_1px_2px_#000]">{line}</span>
      {/each}
    </div>
  {/if}

  {#if buffering && !error}
    <div class="pointer-events-none absolute top-1/2 left-1/2 -m-6 size-12 animate-spin rounded-full border-4 border-white/20 border-t-accent"></div>
  {/if}
  {#if error}
    <div class="absolute inset-0 grid place-content-center gap-3 bg-black/65 text-center">
      <p>{error}</p>
      {#if errorDetail}<p class="text-sm text-muted">{errorDetail}</p>{/if}
      <Button onclick={back}>Back</Button>
    </div>
  {/if}

  {#if inIntro && intro && !showNext}
    <div class={["absolute right-6 transition-[bottom] duration-250", controls ? "bottom-[130px]" : "bottom-[6%]"]}>
      <Button onclick={() => intro && seek(intro.end)}>Skip intro</Button>
    </div>
  {/if}

  {#if showNext && next}
    <div
      class={[
        "absolute right-6 grid w-[300px] gap-2.5 rounded-xl border border-line bg-black/80 p-3 backdrop-blur transition-[bottom] duration-250",
        controls ? "bottom-[130px]" : "bottom-[6%]",
      ]}
      role="dialog"
      aria-label="Next episode"
    >
      <div class="flex items-center gap-3">
        <div class="aspect-video w-24 shrink-0 overflow-hidden rounded-md bg-surface-3">
          {#if next.meta?.has_backdrop}
            <img class="block size-full object-cover" src={artUrl(next.id, "backdrop")} alt="" />
          {:else if next.has_thumbnail}
            <img class="block size-full object-cover" src={thumbUrl(next.id)} alt="" />
          {/if}
        </div>
        <div class="min-w-0">
          <div class="text-xs tracking-wide text-muted uppercase">Next episode</div>
          <div class="truncate font-semibold" title={itemTitle(next)}>{episodeLabel(next)} · {itemTitle(next)}</div>
        </div>
      </div>
      <div class="flex gap-2">
        <Button variant="primary" class="flex-1" onclick={playNext}>
          {autoplay ? `Play in ${countdown}s` : "Play next"}
        </Button>
        <Button onclick={() => (creditsDismissed = true)}>Watch credits</Button>
      </div>
    </div>
  {/if}

  <div
    class="absolute inset-x-0 top-0 flex items-center gap-4 bg-linear-to-b from-black/80 to-transparent px-6 py-4 transition-opacity duration-250 group-[.controls-hidden]/player:pointer-events-none group-[.controls-hidden]/player:opacity-0"
  >
    <Button variant="ghost" onclick={back}>← Back</Button>
    <div class="text-lg font-semibold">{item ? displayTitle(item) : ""}</div>
  </div>

  <div
    class="absolute inset-x-0 bottom-0 grid gap-1.5 bg-linear-to-t from-black/85 to-transparent px-6 py-4 transition-opacity duration-250 group-[.controls-hidden]/player:pointer-events-none group-[.controls-hidden]/player:opacity-0"
  >
    <div class="flex items-center gap-3 text-sm tabular-nums">
      <span>{fmt(scrub ?? position)}</span>
      <input
        class="flex-1"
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
    <div class="flex flex-wrap items-center gap-2.5">
      <Button variant="ghost" class="w-12 text-xl" onclick={toggle}>{paused ? "▶" : "❚❚"}</Button>
      <Button variant="ghost" onclick={() => seek(position - 10)}>−10s</Button>
      <Button variant="ghost" onclick={() => seek(position + 10)}>+10s</Button>
      <Button variant="ghost" onclick={() => (muted = !muted)}>{muted || volume === 0 ? "🔇" : "🔊"}</Button>
      <input class="w-[100px]" type="range" min="0" max="1" step="0.05" bind:value={volume} />
      <div class="flex-1"></div>

      <div class="relative">
        <Button variant="ghost" onclick={() => (menu = menu === "subs" ? null : "subs")}>Subtitles</Button>
        {#if menu === "subs"}
          <Menu>
            <MenuItem selected={subIndex === null} onclick={() => chooseSubtitle(null)}>Off</MenuItem>
            {#each decision?.subtitles ?? [] as s (s.index)}
              <MenuItem selected={subIndex === s.index} onclick={() => chooseSubtitle(s.index)}>{s.label}</MenuItem>
            {/each}
          </Menu>
        {/if}
      </div>

      {#if (item?.info?.audio_tracks.length ?? 0) > 1}
        <div class="relative">
          <Button variant="ghost" onclick={() => (menu = menu === "audio" ? null : "audio")}>Audio</Button>
          {#if menu === "audio"}
            <Menu>
              {#each item?.info?.audio_tracks ?? [] as a (a.index)}
                <MenuItem selected={audioTrack === a.index} onclick={() => switchAudio(a.index)}>
                  {a.title ?? a.language ?? `Track ${a.index + 1}`} · {a.codec} {a.channels}ch
                </MenuItem>
              {/each}
            </Menu>
          {/if}
        </div>
      {/if}

      <div class="relative">
        <Button variant="ghost" onclick={() => (menu = menu === "info" ? null : "info")}>Info</Button>
        {#if menu === "info" && decision}
          <Menu class="min-w-80 gap-1.5 p-3 text-[0.85rem]">
            <strong>{modeLabel[decision.mode]}</strong>
            <span>{decision.reason}</span>
            <span>{decision.container} · {decision.video_codec} · {decision.audio_codec || "no audio"}</span>
            <span class="text-muted">Client decodes: {detectCaps().video_codecs.join(", ")} / {detectCaps().audio_codecs.join(", ")}</span>
          </Menu>
        {/if}
      </div>

      {#if canPip}
        <Button variant="ghost" title="Picture in picture (P)" aria-pressed={pip} onclick={togglePip}>⧉</Button>
      {/if}
      <Button variant="ghost" onclick={fullscreen}>⛶</Button>
    </div>
  </div>
</div>
