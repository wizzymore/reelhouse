<script lang="ts" module>
  import { cva, type VariantProps } from "class-variance-authority";

  export const cardVariants = cva("rounded-[10px] border border-line bg-surface-2", {
    variants: {
      padding: { none: "", md: "p-4" },
    },
    defaultVariants: { padding: "md" },
  });

  export type CardVariants = VariantProps<typeof cardVariants>;
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";

  type Props = CardVariants & Omit<HTMLAttributes<HTMLElement>, "class"> & {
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
