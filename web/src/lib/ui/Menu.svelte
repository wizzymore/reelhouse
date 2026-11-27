<script lang="ts">
  import type { Snippet } from "svelte";
  import { cn, type ClassValue } from "../cn";

  /** Pop-up panel anchored above-right of a `relative` parent. */
  let { class: className, children }: { class?: ClassValue; children?: Snippet } = $props();
</script>

<div
  class={cn(
    "absolute right-0 bottom-11 grid max-h-[50vh] min-w-[220px] gap-0.5 overflow-auto rounded-[10px] border border-white/15 bg-[#15171c]/80 p-1.5 text-white backdrop-blur-md",
    className,
  )}
>
  {@render children?.()}
</div>
