<script lang="ts" module>
  import { cva, type VariantProps } from "class-variance-authority";

  export const menuItemVariants = cva("cursor-pointer rounded-md px-3.5 py-2 text-left hover:bg-white/10", {
    variants: {
      selected: { true: "font-semibold text-accent", false: "text-inherit" },
    },
    defaultVariants: { selected: false },
  });
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";

  type Props = VariantProps<typeof menuItemVariants> &
    Omit<HTMLButtonAttributes, "class"> & { class?: ClassValue; children?: Snippet };

  let { selected, class: className, children, ...rest }: Props = $props();
</script>

<button type="button" class={cn(menuItemVariants({ selected }), className)} {...rest}>{@render children?.()}</button>
