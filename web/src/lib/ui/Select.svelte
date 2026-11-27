<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLSelectAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";
  import { fieldVariants } from "./Input.svelte";

  type Props = Omit<HTMLSelectAttributes, "class"> & { class?: ClassValue; children?: Snippet };

  let { value = $bindable(), class: className, children, ...rest }: Props = $props();
</script>

<select bind:value class={cn(fieldVariants(), "cursor-pointer", className)} {...rest}>
  {@render children?.()}
</select>
