<script lang="ts">
  // The main cast, as a scrolling row of photos.
  import { tmdbImageUrl } from "../api/client";
  import type { CastMember } from "../api/gen/CastMember";
  import Shelf from "./Shelf.svelte";

  let { cast }: { cast: CastMember[] } = $props();
</script>

{#if cast.length}
  <Shelf title="Cast" width={112}>
    {#each cast as c, i (i)}
      <div class="min-w-0">
        <div class="aspect-[2/3] overflow-hidden rounded-lg border border-line bg-surface-3">
          {#if c.photo}
            <img class="block size-full object-cover" src={tmdbImageUrl(c.photo)} alt="" loading="lazy" />
          {:else}
            <div class="grid h-full place-content-center text-3xl text-muted">{c.name.slice(0, 1)}</div>
          {/if}
        </div>
        <div class="mt-1.5 truncate text-sm font-semibold" title={c.name}>{c.name}</div>
        {#if c.character}<div class="truncate text-xs text-muted" title={c.character}>{c.character}</div>{/if}
      </div>
    {/each}
  </Shelf>
{/if}
