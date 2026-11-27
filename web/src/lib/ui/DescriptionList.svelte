<script lang="ts">
  import type { Snippet } from "svelte";
  import { cn, type ClassValue } from "../cn";

  /** Two-column label/value list; pass `<dt>`/`<dd>` pairs as children. */
  let { class: className, children }: { class?: ClassValue; children?: Snippet } = $props();
</script>

<dl
  class={cn(
    "m-0 grid grid-cols-[max-content_1fr] items-center gap-x-4 gap-y-2 [&_dd]:m-0 [&_dd]:break-words [&_dt]:text-muted",
    className,
  )}
>
  {@render children?.()}
</dl>
