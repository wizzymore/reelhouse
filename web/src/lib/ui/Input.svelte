<script lang="ts">
  import type { HTMLInputAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";
  import { fieldVariants } from "./variants";

  type Props = Omit<HTMLInputAttributes, "class"> & { class?: ClassValue };

  let { value = $bindable(), class: className, ...rest }: Props = $props();
</script>

<input bind:value class={cn(fieldVariants(), className)} {...rest} />
