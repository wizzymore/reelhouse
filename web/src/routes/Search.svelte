<script lang="ts">
  import { api } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import Card from "../components/Card.svelte";

  let { q }: { q: string } = $props();
  let results = $state<MediaItem[] | null>(null);

  $effect(() => {
    results = null;
    api.search(q).then((r) => (results = r));
  });
</script>

<h1>Results for “{q}”</h1>
{#if results === null}
  <p class="muted">Searching…</p>
{:else if results.length === 0}
  <p class="muted">Nothing found.</p>
{:else}
  <div class="grid">
    {#each results as item (item.id)}<Card {item} />{/each}
  </div>
{/if}
