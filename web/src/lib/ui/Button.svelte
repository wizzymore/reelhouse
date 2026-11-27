<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLAnchorAttributes, HTMLButtonAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";
  import { buttonVariants, type ButtonVariants } from "./variants";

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
