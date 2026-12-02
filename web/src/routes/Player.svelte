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
  import type { AudioTrack } from "../api/gen/AudioTrack";
  import type { ShowSubtitlePref } from "../api/gen/ShowSubtitlePref";
  import type { SubtitleTrack } from "../api/gen/SubtitleTrack";
  import type { PlaybackDecision } from "../api/gen/PlaybackDecision";
  import { detectCaps, nativeHls, webKitGtk } from "../caps";
  import { displayTitle, duration as fmt, episodeLabel } from "../format";
  import { autoplayNext, creditsStart, FALLBACK_SECS, introRange, nextCountdown } from "../episodes";
  import { itemTitle } from "../meta";
  import { go, href, type Route } from "../router.svelte";
  import { Button, Icon, Menu, MenuItem } from "../lib/ui";
  import { SKIP_SECS } from "../lib/skip";
  import StreamDebug from "../components/StreamDebug.svelte";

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
  /** Where the last seek is going, until playback gets there. Meanwhile the
   *  element's clock says nothing useful: a restarting stream reads 0 at the
   *  old `offset`, and so does one that hls.js reset after a failed seek. */
  let target = $state<number | null>(null);
  /** Playback reached the seek target (a copied stream may begin a few seconds early, on a keyframe). */
  function settleTarget() {
    if (target == null || !video || video.seeking || video.readyState < 3) return;
    if (Math.abs(offset + video.currentTime - target) < 30) target = null;
  }
  let paused = $state(true);
  let volume = $state(Number(localStorage.getItem("reelhouse.volume") ?? "1"));
  let muted = $state(false);
  let buffering = $state(true);
  /** Streaming diagnostics overlay (Ctrl+Alt+Shift+D). */
  let debug = $state(false);
  let controls = $state(true);
  let menu = $state<"tracks" | "speed" | "info" | null>(null);
  const RATES = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
  /** Playback speed for movies and episodes (this device). */
  let rate = $state(Number(localStorage.getItem("reelhouse.videoRate") ?? "1") || 1);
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
  /** Downloaded parts of the video, in real seconds (shown on the seek bar). */
  let buffered = $state<[number, number][]>([]);
  function updateBuffered() {
    if (!video) return;
    const r = video.buffered;
    // Like the position: a live stream's clock starts at 0 at `offset`.
    buffered = Array.from({ length: r.length }, (_, i) => [offset + r.start(i), offset + r.end(i)]);
  }
  let fallbackTried = false;
  /** HLS failed once in this player: use progressive streams from now on. */
  let hlsFailed = false;
  let errorDetail = $state("");
  let hideTimer: ReturnType<typeof setTimeout> | undefined;
  let saveTimer: ReturnType<typeof setInterval> | undefined;

  // Skips, saved progress and the error fallbacks all start from here.
  const position = $derived(target ?? offset + cur);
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

  /** How far ahead hls.js downloads: about what Netflix keeps (~4 min). If
   *  the browser runs out of media memory first (high bitrates), hls.js
   *  lowers its target and carries on. */
  const BUFFER_AHEAD_SECS = 240;
  /** hls.js, for HLS streams where the browser has no HLS player of its own. */
  let hls: import("hls.js").default | null = null;

  function stopHls() {
    hls?.destroy();
    hls = null;
  }

  async function setSource(t: number) {
    if (!video || !decision) return;
    const token = ++sourceToken;
    buffering = true;
    target = t;
    stopHls();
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
      const src = url(decision.url) + `&start=${start.toFixed(2)}`;
      if (decision.mime === "application/vnd.apple.mpegurl" && !nativeHls()) {
        const { default: Hls } = await import("hls.js");
        if (token !== sourceToken || !video) return;
        const h = new Hls({
          // The playlist grows while ffmpeg runs (EVENT): start at its
          // beginning (our seek point), not near its end as for live TV.
          startPosition: 0,
          maxBufferLength: BUFFER_AHEAD_SECS,
          maxMaxBufferLength: BUFFER_AHEAD_SECS,
          // hls.js also stops at 60 MB by default; let the seconds decide.
          maxBufferSize: 1000 * 1000 * 1000,
          // Keep little behind the playhead: the memory is better spent ahead.
          backBufferLength: 30,
        });
        h.on(Hls.Events.ERROR, (_, d) => {
          if (!d.fatal || hls !== h) return;
          console.warn(`hls.js: ${d.type} ${d.details}`);
          stopHls();
          errorDetail = `hls.js: ${d.details}`;
          onError(); // falls back to a progressive stream
        });
        hls = h;
        h.loadSource(src);
        h.attachMedia(video);
      } else video.src = src;
    }
    video.play().catch(() => {});
  }

  function seek(t: number) {
    if (!video || !decision) return;
    t = Math.max(0, Math.min(t, (total || Infinity) - 1));
    if (decision.native_seek) video.currentTime = t;
    // A live stream covers `offset` up to what has been produced: move
    // within it, keeping what's buffered. Restart only outside it (always on
    // WebKitGTK, which can't seek within one: see `webKitGtk`).
    else if (!webKitGtk() && inStream(t)) {
      target = t;
      video.currentTime = t - offset;
    } else void setSource(t);
  }

  /** Whether real time `t` is within the current live stream: buffered, or
   *  (hls.js) in a segment the server has already written. Only HLS can move
   *  within one: a progressive stream is a single ffmpeg pipe without byte
   *  ranges, so seeking the element makes the browser request it again, and
   *  it starts over at the old seek point (playback jumps back). */
  function inStream(t: number) {
    if (!video || decision?.mime !== "application/vnd.apple.mpegurl") return false;
    const local = t - offset;
    if (local < 0) return false;
    const r = video.buffered;
    for (let i = 0; i < r.length; i++) if (local >= r.start(i) && local <= r.end(i)) return true;
    // The playlist grows as ffmpeg writes; stay a little short of its end.
    const edge = hls?.levels[0]?.details?.edge;
    return edge != null && local < edge - 1;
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
  let isFullscreen = $state(false);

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

  /** Where Back goes: an episode's show, otherwise the video's page. Always there, not the previous history
   *  entry: opened from a link or a bookmark, that's not Reelhouse. */
  const parent = $derived<Route>(
    item?.kind === "episode"
      ? { name: "show", library: item.library_id, show: item.show_title ?? "Unknown show" }
      : { name: "item", id },
  );

  /** Instead of the player in the history, so the browser's Back doesn't reopen it. */
  function back(e?: Event) {
    e?.preventDefault();
    saveProgress();
    go(parent, { replace: true });
  }

  /** Remember the chosen tracks for this video (server-side, so any device).
   *  For an episode the server also remembers the subtitles for its show. */
  function saveTracks() {
    void api
      .setTracks(id, { subtitle: subIndex ?? -1, audio_track: audioTrack })
      // Cached episodes (the next one is often loaded already) carry the old
      // show choice: fetch them again when played.
      .then(() => queryClient.invalidateQueries({ predicate: (q) => q.queryKey[0] === "item" && q.queryKey.length === 2 }))
      .catch(() => {});
  }

  /** The track matching a show's subtitle choice: same language, forced flag and title, else language and
   *  forced flag, else language. */
  function showSubtitle(tracks: SubtitleTrack[], pref: ShowSubtitlePref) {
    const lang = tracks.filter((t) => t.language === pref.language);
    return (
      lang.find((t) => t.forced === pref.forced && t.title === pref.title) ??
      lang.find((t) => t.forced === pref.forced) ??
      lang[0]
    );
  }

  function chooseSubtitle(index: number | null) {
    subIndex = index;
    menu = null;
    saveTracks();
  }

  /** A row of the audio & subtitles panel: the chosen one bright, the rest dimmed. */
  const trackRow = (on: boolean) =>
    [
      "flex cursor-pointer items-center gap-3 rounded-md py-2 pr-3 text-left text-lg hover:bg-white/10 hover:text-white",
      on ? "text-white" : "text-white/60",
    ].join(" ");

  const languageNames = new Intl.DisplayNames(undefined, { type: "language" });
  /** "English" for "eng"/"en"; the code itself if the browser doesn't know it. */
  function languageName(code: string) {
    try {
      return languageNames.of(code) ?? code;
    } catch {
      return code;
    }
  }

  function audioLabel(a: AudioTrack) {
    const lang = a.language && a.language !== "und" ? languageName(a.language) : null;
    if (a.title && lang && !a.title.toLowerCase().includes(lang.toLowerCase())) return `${lang} – ${a.title}`;
    return a.title ?? lang ?? `Track ${a.index + 1}`;
  }

  const channelLabel = (n: number) => (n === 6 ? "5.1" : n === 8 ? "7.1" : `${n} ch`);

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
    if (e.ctrlKey && e.altKey && e.shiftKey && e.code === "KeyD") {
      e.preventDefault();
      debug = !debug;
      return;
    }
    if ((e.target as HTMLElement)?.tagName === "INPUT" && (e.target as HTMLInputElement).type !== "range") return;
    poke();
    // preventDefault on the keys handled here: a focused slider (the seek bar after a click, the volume)
    // would otherwise also move by its own step and override the skip.
    switch (e.key) {
      case " ":
      case "k":
        e.preventDefault();
        toggle();
        break;
      case "ArrowLeft":
        e.preventDefault();
        seek(position - SKIP_SECS);
        break;
      case "ArrowRight":
        e.preventDefault();
        seek(position + SKIP_SECS);
        break;
      case "ArrowUp":
        e.preventDefault();
        volume = Math.min(1, volume + 0.1);
        break;
      case "ArrowDown":
        e.preventDefault();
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

  // A new source (live streams get one on every seek) starts at the default
  // rate, so set that too.
  $effect(() => {
    if (!video) return;
    video.defaultPlaybackRate = rate;
    video.playbackRate = rate;
    localStorage.setItem("reelhouse.videoRate", String(rate));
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
    ms.setActionHandler("seekbackward", (d) => seek(position - (d.seekOffset ?? SKIP_SECS)));
    ms.setActionHandler("seekforward", (d) => seek(position + (d.seekOffset ?? SKIP_SECS)));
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
      ms.setPositionState({ duration: total, position: Math.min(Math.max(0, position), total), playbackRate: rate });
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
      // The tracks chosen last time this video was played; else, for an
      // episode, the kind of subtitles last chosen for its show; else the
      // file's defaults.
      const prefs = item.track_prefs;
      const textSubs = item.info?.subtitle_tracks.filter((s) => s.text_based) ?? [];
      const savedSub = prefs?.subtitle;
      const show = item.show_subtitle;
      const showMatch = show && !show.off ? showSubtitle(textSubs, show) : undefined;
      if (savedSub === -1) subIndex = null;
      else if (savedSub != null && textSubs.some((s) => s.index === savedSub)) subIndex = savedSub;
      else if (show?.off) subIndex = null;
      else if (showMatch) subIndex = showMatch.index;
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
    stopHls();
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
<svelte:document onfullscreenchange={() => (isFullscreen = !!document.fullscreenElement)} />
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
    oncanplay={() => (buffering = false)}
    onprogress={updateBuffered}
    ontimeupdate={() => {
      updateBuffered();
      settleTarget();
    }}
    onplaying={() => {
      buffering = false;
      settleTarget();
    }}
    onemptied={() => (buffered = [])}
    onerror={onError}
    onended={onEnded}
    onpause={saveProgress}
    use:pipEvents
  >
    {#key subSrc}
      {#if subSrc}<track kind="subtitles" src={subSrc} srclang={subtitle?.language ?? "und"} label={subtitle?.label} use:subtitleTrack />{/if}
    {/key}
  </video>

  {#if debug}
    <StreamDebug
      {video}
      {item}
      {decision}
      {offset}
      subtitle={subIndex}
      {audioTrack}
      error={error || errorDetail}
      onclose={() => (debug = false)}
    />
  {/if}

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
      <Button href={href(parent)} onclick={back}>Back</Button>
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
    <Button variant="ghost" class="pl-2" href={href(parent)} onclick={back}>
      <Icon name="back" class="size-5" />
      Back
    </Button>
    <div class="text-lg font-semibold">{item ? displayTitle(item) : ""}</div>
  </div>

  <div
    class="absolute inset-x-0 bottom-0 grid gap-1.5 bg-linear-to-t from-black/85 to-transparent px-6 py-4 transition-opacity duration-250 group-[.controls-hidden]/player:pointer-events-none group-[.controls-hidden]/player:opacity-0"
  >
    <div class="flex items-center gap-3 text-sm tabular-nums">
      <span>{fmt(scrub ?? position)}</span>
      <!-- Our own track (a native range can't show what's buffered): dim
           bar, white where downloaded, accent where played. The transparent
           range on top does the dragging and keyboard. -->
      <div class="relative flex h-4 flex-1 items-center">
        <div class="pointer-events-none absolute inset-x-[0.4rem] h-1 overflow-hidden rounded-full bg-white/20">
          {#each buffered as [start, end] (start)}
            <div
              class="absolute inset-y-0 bg-white"
              style:left="{(Math.min(start, total) / (total || 1)) * 100}%"
              style:width="{((Math.min(end, total) - Math.min(start, total)) / (total || 1)) * 100}%"
            ></div>
          {/each}
          <div
            class="absolute inset-y-0 left-0 bg-accent"
            style:width="{(Math.min(scrub ?? position, total) / (total || 1)) * 100}%"
          ></div>
        </div>
        <input
          class="seek relative w-full"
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
      </div>
      <span>-{fmt(Math.max(0, total - (scrub ?? position)))}</span>
    </div>
    <div class="flex flex-wrap items-center gap-2.5">
      <Button variant="ghost" size="icon" class="size-11" title={paused ? "Play (Space)" : "Pause (Space)"} onclick={toggle}>
        <Icon name={paused ? "play" : "pause"} class="size-7" />
      </Button>
      <Button variant="ghost" size="icon" class="size-11" title="Back {SKIP_SECS} seconds (←)" onclick={() => seek(position - SKIP_SECS)}>
        <Icon name="back10" class="size-7" />
      </Button>
      <Button variant="ghost" size="icon" class="size-11" title="Forward {SKIP_SECS} seconds (→)" onclick={() => seek(position + SKIP_SECS)}>
        <Icon name="forward10" class="size-7" />
      </Button>
      <Button variant="ghost" size="icon" class="size-11" title={muted ? "Unmute" : "Mute"} onclick={() => (muted = !muted)}>
        <Icon name={muted || volume === 0 ? "volume-off" : volume < 0.5 ? "volume-low" : "volume"} class="size-7" />
      </Button>
      <input class="w-[100px]" type="range" min="0" max="1" step="0.05" bind:value={volume} />
      <div class="flex-1"></div>

      <!-- Audio and subtitles in one panel, side by side. -->
      <div class="relative">
        <Button
          variant="ghost"
          size="icon"
          class="size-11"
          title="Audio & subtitles"
          aria-expanded={menu === "tracks"}
          onclick={() => (menu = menu === "tracks" ? null : "tracks")}
        >
          <Icon name="subtitles" class="size-7" />
        </Button>
        {#if menu === "tracks"}
          <div
            class="absolute right-0 bottom-14 grid w-[min(640px,calc(100vw-3rem))] grid-cols-2 gap-6 rounded-xl border border-white/15 bg-[#202227]/95 p-6 text-white shadow-2xl backdrop-blur-md"
          >
            <section class="grid content-start gap-1">
              <h3 class="mb-2 pl-9 text-2xl font-semibold">Audio</h3>
              <div class="grid max-h-[50vh] gap-0.5 overflow-auto">
                {#each item?.info?.audio_tracks ?? [] as a (a.index)}
                  {@const on = (audioTrack ?? decision?.audio_track) === a.index}
                  <button class={trackRow(on)} onclick={() => !on && switchAudio(a.index)}>
                    <span class="w-6">{#if on}<Icon name="check" class="size-5" />{/if}</span>
                    <span class="truncate">{audioLabel(a)}</span>
                    {#if a.channels > 2}<span class="text-sm text-white/50">{channelLabel(a.channels)}</span>{/if}
                  </button>
                {:else}
                  <span class="pl-9 text-white/50">No audio</span>
                {/each}
              </div>
            </section>
            <section class="grid content-start gap-1">
              <h3 class="mb-2 pl-9 text-2xl font-semibold">Subtitles</h3>
              <div class="grid max-h-[50vh] gap-0.5 overflow-auto">
                <button class={trackRow(subIndex === null)} onclick={() => chooseSubtitle(null)}>
                  <span class="w-6">{#if subIndex === null}<Icon name="check" class="size-5" />{/if}</span>
                  <span>Off</span>
                </button>
                {#each decision?.subtitles ?? [] as s (s.index)}
                  <button class={trackRow(subIndex === s.index)} onclick={() => chooseSubtitle(s.index)}>
                    <span class="w-6">{#if subIndex === s.index}<Icon name="check" class="size-5" />{/if}</span>
                    <span class="truncate">{s.label}</span>
                  </button>
                {/each}
              </div>
            </section>
          </div>
        {/if}
      </div>

      <div class="relative">
        <Button
          variant="ghost"
          size="icon"
          class="size-11"
          title="Playback speed"
          aria-expanded={menu === "speed"}
          onclick={() => (menu = menu === "speed" ? null : "speed")}
        >
          <Icon name="speed" class="size-7" />
        </Button>
        {#if rate !== 1}
          <span class="pointer-events-none absolute -top-1 -right-1 rounded bg-accent px-1 text-[10px] font-bold text-accent-ink">{rate}×</span>
        {/if}
        {#if menu === "speed"}
          <Menu>
            {#each RATES as r (r)}
              <MenuItem
                selected={rate === r}
                onclick={() => {
                  rate = r;
                  menu = null;
                }}>{r === 1 ? "Normal" : `${r}×`}</MenuItem
              >
            {/each}
          </Menu>
        {/if}
      </div>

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
        <Button variant="ghost" size="icon" class="size-11" title="Picture in picture (P)" aria-pressed={pip} onclick={togglePip}>
          <Icon name="pip" class="size-7" />
        </Button>
      {/if}
      <Button variant="ghost" size="icon" class="size-11" title={isFullscreen ? "Exit full screen" : "Full screen"} onclick={fullscreen}>
        <Icon name={isFullscreen ? "fullscreen-exit" : "fullscreen"} class="size-7" />
      </Button>
    </div>
  </div>
</div>

<style>
  /* The seek bar's range only draws its thumb; the track under it is ours. */
  .seek {
    appearance: none;
    height: 1rem;
    margin: 0;
    background: transparent;
    cursor: pointer;
  }
  .seek::-webkit-slider-runnable-track {
    background: transparent;
  }
  .seek::-moz-range-track {
    background: transparent;
  }
  .seek::-webkit-slider-thumb {
    appearance: none;
    width: 0.8rem;
    height: 0.8rem;
    border: 0;
    border-radius: 9999px;
    background: var(--color-accent);
  }
  .seek::-moz-range-thumb {
    width: 0.8rem;
    height: 0.8rem;
    border: 0;
    border-radius: 9999px;
    background: var(--color-accent);
  }
  .seek:focus-visible {
    outline: 2px solid var(--color-accent);
    outline-offset: 2px;
    border-radius: 9999px;
  }
</style>
