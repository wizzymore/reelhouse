<script lang="ts">
  import { api } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import MediaCard from "../components/MediaCard.svelte";
  import MediaGrid from "../components/MediaGrid.svelte";

  let { q }: { q: string } = $props();
  let results = $state<MediaItem[] | null>(null);

  $effect(() => {
    results = null;
    api.search(q).then((r) => (results = r));
  });
</script>

<span data-ready hidden></span>
<h1>Results for "{q}"</h1>
{#if results === null}
  <p class="text-muted">Searching…</p>
{:else if results.length === 0}
  <p class="text-muted">Nothing found.</p>
{:else}
  <MediaGrid posters>
    {#each results as item (item.id)}<MediaCard {item} />{/each}
  </MediaGrid>
{/if}
