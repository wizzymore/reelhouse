<script lang="ts" module>
  export type IconName =
    | "play"
    | "pause"
    | "back10"
    | "forward10"
    | "volume"
    | "volume-low"
    | "volume-off"
    | "fullscreen"
    | "fullscreen-exit"
    | "pip"
    | "previous"
    | "next"
    | "close"
    | "back"
    | "subtitles"
    | "speed"
    | "check";
</script>

<script lang="ts">
  // Player and media icons: 24×24, white-on-dark outlines (2px, round ends);
  // play/pause and the skip triangles are solid. Sized with a class
  // (default size-6) and coloured by `currentColor`.
  import { cn, type ClassValue } from "../cn";

  let { name, class: className }: { name: IconName; class?: ClassValue } = $props();
</script>

<svg
  class={cn("size-6 shrink-0", className)}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="2"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#if name === "play"}
    <path d="M7 4.6v14.8a.8.8 0 0 0 1.2.7l12-7.4a.8.8 0 0 0 0-1.4l-12-7.4a.8.8 0 0 0-1.2.7z" fill="currentColor" stroke="none" />
  {:else if name === "pause"}
    <rect x="5.5" y="4" width="4.5" height="16" rx="1" fill="currentColor" stroke="none" />
    <rect x="14" y="4" width="4.5" height="16" rx="1" fill="currentColor" stroke="none" />
  {:else if name === "back10" || name === "forward10"}
    <!-- A circle open at the top, its arrow pointing the way time moves. -->
    <g transform={name === "forward10" ? "matrix(-1 0 0 1 24 0)" : undefined}>
      <path d="M12 3.5a9 9 0 1 1-8.2 5.3" />
      <path d="M15 1 12 3.5 15 6" />
    </g>
    <!-- "10" drawn, not text (fonts would place it differently per
         platform), centred on the circle's centre (12, 12.5). -->
    <path d="M8.5 10.7 9.9 9.7v5.6" stroke-width="1.6" />
    <ellipse cx="13.7" cy="12.5" rx="1.8" ry="2.8" stroke-width="1.6" />
  {:else if name === "volume" || name === "volume-low" || name === "volume-off"}
    <path d="M3.5 9.5h3.2l4.8-4.3v13.6l-4.8-4.3H3.5z" />
    {#if name === "volume-off"}
      <path d="m15.5 9.5 5 5m0-5-5 5" />
    {:else}
      <path d="M15 9a4.2 4.2 0 0 1 0 6" />
      {#if name === "volume"}<path d="M18 6a8.5 8.5 0 0 1 0 12" />{/if}
    {/if}
  {:else if name === "fullscreen"}
    <path d="M3.5 9V3.5H9M15 3.5h5.5V9M20.5 15v5.5H15M9 20.5H3.5V15" />
  {:else if name === "fullscreen-exit"}
    <path d="M9 3.5V9H3.5M15 3.5V9h5.5M20.5 15H15v5.5M3.5 15H9v5.5" />
  {:else if name === "pip"}
    <rect x="2.5" y="4.5" width="19" height="15" rx="2" />
    <rect x="12" y="11.5" width="7" height="5.5" rx="1" fill="currentColor" stroke="none" />
  {:else if name === "previous"}
    <path d="M5.5 5v14" />
    <path d="M19 5.6v12.8a.7.7 0 0 1-1.1.6L8.6 12.6a.7.7 0 0 1 0-1.2l9.3-6.4a.7.7 0 0 1 1.1.6z" fill="currentColor" stroke="none" />
  {:else if name === "next"}
    <path d="M18.5 5v14" />
    <path d="M5 5.6v12.8a.7.7 0 0 0 1.1.6l9.3-6.4a.7.7 0 0 0 0-1.2L6.1 5a.7.7 0 0 0-1.1.6z" fill="currentColor" stroke="none" />
  {:else if name === "close"}
    <path d="M6 6l12 12M18 6 6 18" />
  {:else if name === "back"}
    <path d="m15 5-7 7 7 7" />
  {:else if name === "subtitles"}
    <!-- A speech box with lines of text. -->
    <path d="M3.5 4.5h17v12h-6l-3.5 3.5-3.5-3.5H3.5z" />
    <path d="M7.5 9h9M7.5 12.5h6" />
  {:else if name === "speed"}
    <!-- A gauge with its needle past the middle. -->
    <path d="M5.6 18.4a9 9 0 1 1 12.8 0" />
    <path d="m12 13.5 3.5-4" />
    <circle cx="12" cy="13.5" r="1.2" fill="currentColor" stroke="none" />
  {:else if name === "check"}
    <path d="m4.5 12.5 5 5 10-11" />
  {/if}
</svg>
