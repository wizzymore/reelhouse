<script lang="ts" module>
  import { cva, type VariantProps } from "class-variance-authority";

  export const buttonVariants = cva(
    "inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-lg border whitespace-nowrap transition-colors focus-visible:outline-2 focus-visible:outline-accent disabled:pointer-events-none disabled:opacity-50",
    {
      variants: {
        variant: {
          default: "border-line bg-surface-3 text-fg hover:border-line-strong",
          primary: "border-accent bg-accent font-semibold text-accent-ink hover:brightness-110",
          danger: "border-line bg-surface-3 text-danger hover:border-danger/60",
          ghost: "border-transparent bg-transparent text-inherit hover:bg-white/10",
        },
        size: {
          sm: "px-2.5 py-1 text-sm",
          md: "px-3.5 py-2",
          icon: "size-10 p-0 text-lg",
        },
      },
      defaultVariants: { variant: "default", size: "md" },
    },
  );

  export type ButtonVariants = VariantProps<typeof buttonVariants>;
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLAnchorAttributes, HTMLButtonAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";

  type Props = ButtonVariants &
    Omit<HTMLButtonAttributes, "class"> & {
      /** Render a link styled as a button. */
      href?: string;
      class?: ClassValue;
      children?: Snippet;
    };

  let { variant, size, class: className, href, type = "button", children, ...rest }: Props = $props();
  const classes = $derived(cn(buttonVariants({ variant, size }), className));
</script>

{#if href}
  <a {href} class={classes} {...rest as HTMLAnchorAttributes}>{@render children?.()}</a>
{:else}
  <button {type} class={classes} {...rest}>{@render children?.()}</button>
{/if}
