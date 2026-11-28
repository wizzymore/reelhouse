<script lang="ts">
  // A titled row of cards that scrolls sideways, like Plex: no scrollbar,
  // arrows next to the title. Shift + mouse wheel, trackpads, touch and
  // tabbing through the cards still scroll it as usual.
  import type { Snippet } from "svelte";

  let {
    title,
    posters = false,
    width,
    children,
  }: {
    title: string;
    /** Narrower columns for tall poster cards. */
    posters?: boolean;
    /** Column width in px (overrides `posters`). */
    width?: number;
    children: Snippet;
  } = $props();

  let row: HTMLDivElement | undefined = $state();
  let atStart = $state(true);
  let atEnd = $state(true);

  function update() {
    if (!row) return;
    atStart = row.scrollLeft <= 2;
    atEnd = row.scrollLeft + row.clientWidth >= row.scrollWidth - 2;
  }

  /** About a screen's worth, keeping a card of context. */
  function page(direction: -1 | 1) {
    row?.scrollBy({ left: direction * row.clientWidth * 0.85, behavior: "smooth" });
  }

  $effect(() => {
    if (!row) return;
    update();
    // Width changes (window resize) and cards arriving.
    const resize = new ResizeObserver(update);
    resize.observe(row);
    const added = new MutationObserver(update);
    added.observe(row, { childList: true });
    return () => {
      resize.disconnect();
      added.disconnect();
    };
  });

  const arrow =
    "grid size-8 cursor-pointer place-content-center rounded-full text-fg transition hover:bg-white/10 disabled:cursor-default disabled:opacity-25 disabled:hover:bg-transparent";
</script>

<section>
  <div class="mb-3 flex items-center gap-1">
    <h2 class="m-0 flex-1">{title}</h2>
    {#if !(atStart && atEnd)}
      <button class={arrow} aria-label="Scroll left" disabled={atStart} onclick={() => page(-1)}>
        <svg class="size-5" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12.5 4.5-5.5 5.5 5.5 5.5" /></svg>
      </button>
      <button class={arrow} aria-label="Scroll right" disabled={atEnd} onclick={() => page(1)}>
        <svg class="size-5" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m7.5 4.5 5.5 5.5-5.5 5.5" /></svg>
      </button>
    {/if}
  </div>
  <div
    bind:this={row}
    onscroll={update}
    class="grid grid-flow-col items-start gap-4 overflow-x-auto overscroll-x-contain pb-1 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
    style:grid-auto-columns="{width ?? (posters ? 170 : 240)}px"
  >
    {@render children()}
  </div>
</section>
