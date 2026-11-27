<script lang="ts" module>
  import { cva, type VariantProps } from "class-variance-authority";

  export const badgeVariants = cva(
    "inline-block rounded-full border px-[7px] py-0.5 text-[0.72rem] font-semibold tracking-wide uppercase",
    {
      variants: {
        variant: {
          default: "border-line bg-surface-3 text-muted",
          accent: "border-accent bg-accent text-accent-ink",
        },
      },
      defaultVariants: { variant: "default" },
    },
  );

  export type BadgeVariants = VariantProps<typeof badgeVariants>;
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import { cn, type ClassValue } from "../cn";

  let { variant, class: className, children }: BadgeVariants & { class?: ClassValue; children?: Snippet } = $props();
</script>

<span class={cn(badgeVariants({ variant }), className)}>{@render children?.()}</span>
