<script lang="ts">
  import type { Snippet } from "svelte";

  /**
   * Wrapping grid of cards (rows that scroll sideways are `Shelf`).
   * `posters`: narrower columns, for tall poster cards (movies, shows).
   */
  let { posters = false, children }: { posters?: boolean; children: Snippet } = $props();
</script>

<div
  class={[
    "grid gap-x-4 gap-y-[18px]",
    posters ? "grid-cols-[repeat(auto-fill,minmax(160px,1fr))]" : "grid-cols-[repeat(auto-fill,minmax(220px,1fr))]",
  ]}
>
  {@render children()}
</div>
