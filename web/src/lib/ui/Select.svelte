<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLSelectAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";
  import { fieldVariants } from "./variants";

  type Props = Omit<HTMLSelectAttributes, "class"> & { class?: ClassValue; children?: Snippet };

  let { value = $bindable(), class: className, children, ...rest }: Props = $props();
</script>

<!-- Our own arrow, close to the text: the native one sits wherever the
     browser puts it (far right on Windows). Layout classes go on the wrapper. -->
<span class={cn("relative inline-flex", className)}>
  <select bind:value class={cn(fieldVariants(), "w-full cursor-pointer appearance-none pr-8")} {...rest}>
    {@render children?.()}
  </select>
  <svg
    class="pointer-events-none absolute top-1/2 right-2.5 size-4 -translate-y-1/2 text-muted"
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    stroke-width="1.75"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"><path d="m4 6 4 4 4-4" /></svg
  >
</span>
