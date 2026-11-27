<script lang="ts">
  import { cn, type ClassValue } from "../cn";

  /** A small spinning ring in the current text color. Decorative: pair it
   *  with text saying what is happening. */
  let { class: className }: { class?: ClassValue } = $props();
</script>

<svg
  class={cn("size-4 shrink-0 motion-safe:animate-spin", className)}
  viewBox="0 0 24 24"
  fill="none"
  aria-hidden="true"
>
  <circle cx="12" cy="12" r="9" stroke="currentColor" stroke-width="3" opacity="0.2" />
  <path d="M21 12a9 9 0 0 0-9-9" stroke="currentColor" stroke-width="3" stroke-linecap="round" />
</svg>
