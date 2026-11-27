<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";
  import { cardVariants, type CardVariants } from "./variants";

  type Props = CardVariants &
    Omit<HTMLAttributes<HTMLElement>, "class"> & {
      /** Render as a <section> instead of a <div>. */
      section?: boolean;
      class?: ClassValue;
      children?: Snippet;
    };

  let { padding, section = false, class: className, children, ...rest }: Props = $props();
</script>

<svelte:element this={section ? "section" : "div"} class={cn(cardVariants({ padding }), className)} {...rest}>
  {@render children?.()}
</svelte:element>
