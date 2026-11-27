<script lang="ts">
  import type { Snippet } from "svelte";

  /** `grid`: wrapping grid of cards. `shelf`: one horizontally scrolling row. */
  let { layout = "grid", children }: { layout?: "grid" | "shelf"; children: Snippet } = $props();
</script>

<div
  class={layout === "shelf"
    ? "grid auto-cols-[240px] grid-flow-col gap-4 overflow-x-auto pb-2"
    : "grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-x-4 gap-y-[18px]"}
>
  {@render children()}
</div>
