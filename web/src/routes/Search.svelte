<script lang="ts">
  import { createQuery } from "@tanstack/svelte-query";
  import { queries } from "../api/queries";
  import MediaCard from "../components/MediaCard.svelte";
  import MediaGrid from "../components/MediaGrid.svelte";

  let { q }: { q: string } = $props();
  const search = createQuery(() => queries.search(q));
  const results = $derived(search.data ?? null);
</script>

<span data-ready hidden></span>
<h1>Results for "{q}"</h1>
{#if search.error}
  <p class="text-danger">{search.error}</p>
{:else if results === null}
  <p class="text-muted">Searching…</p>
{:else if results.length === 0}
  <p class="text-muted">Nothing found.</p>
{:else}
  <MediaGrid posters>
    {#each results as item (item.id)}<MediaCard {item} />{/each}
  </MediaGrid>
{/if}
