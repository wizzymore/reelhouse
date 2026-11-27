<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";
  import { menuItemVariants, type MenuItemVariants } from "./variants";

  type Props = MenuItemVariants & Omit<HTMLButtonAttributes, "class"> & { class?: ClassValue; children?: Snippet };

  let { selected, class: className, children, ...rest }: Props = $props();
</script>

<button type="button" class={cn(menuItemVariants({ selected }), className)} {...rest}>{@render children?.()}</button>
