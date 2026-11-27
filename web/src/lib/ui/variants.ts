// Class variants for the UI primitives in this folder. Kept in a .ts module
// so plain TypeScript (and `vp check`) can import them, not just .svelte files.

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

/** Shared by Input and Select. */
export const fieldVariants = cva(
  "rounded-lg border border-line bg-surface-2 px-2.5 py-2 text-fg outline-none placeholder:text-muted focus:outline-2 focus:-outline-offset-1 focus:outline-accent disabled:opacity-50",
);

export const cardVariants = cva("rounded-[10px] border border-line bg-surface-2", {
  variants: {
    padding: { none: "", md: "p-4" },
  },
  defaultVariants: { padding: "md" },
});
export type CardVariants = VariantProps<typeof cardVariants>;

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

export const menuItemVariants = cva(
  "cursor-pointer rounded-md px-3.5 py-2 text-left hover:bg-white/10",
  {
    variants: {
      selected: { true: "font-semibold text-accent", false: "text-inherit" },
    },
    defaultVariants: { selected: false },
  },
);
export type MenuItemVariants = VariantProps<typeof menuItemVariants>;
