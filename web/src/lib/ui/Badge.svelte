<script lang="ts">
  import type { Snippet } from "svelte";
  import { cn, type ClassValue } from "../cn";
  import { badgeVariants, type BadgeVariants } from "./variants";

  let { variant, class: className, children }: BadgeVariants & { class?: ClassValue; children?: Snippet } = $props();
</script>

<span class={cn(badgeVariants({ variant }), className)}>{@render children?.()}</span>
