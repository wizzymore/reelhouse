<script lang="ts" module>
  import { cva } from "class-variance-authority";

  export const fieldVariants = cva(
    "rounded-lg border border-line bg-surface-2 px-2.5 py-2 text-fg outline-none placeholder:text-muted focus:outline-2 focus:-outline-offset-1 focus:outline-accent disabled:opacity-50",
  );
</script>

<script lang="ts">
  import type { HTMLInputAttributes } from "svelte/elements";
  import { cn, type ClassValue } from "../cn";

  type Props = Omit<HTMLInputAttributes, "class"> & { class?: ClassValue };

  let { value = $bindable(), class: className, ...rest }: Props = $props();
</script>

<input bind:value class={cn(fieldVariants(), className)} {...rest} />
