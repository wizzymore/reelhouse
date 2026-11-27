<script lang="ts">
  import { api } from "../api/client";
  import type { FsListing } from "../api/gen/FsListing";

  let { value = $bindable("") }: { value: string } = $props();
  let listing = $state<FsListing | null>(null);
  let error = $state("");

  async function open(path?: string) {
    try {
      listing = await api.fs(path);
      value = listing.path;
      error = "";
    } catch (e) {
      error = String(e);
    }
  }

  open(value || undefined);
</script>

<div class="picker">
  <div class="row">
    <input class="path" bind:value onchange={() => open(value)} placeholder="/path/on/the/server" />
    <button type="button" disabled={!listing?.parent} onclick={() => open(listing?.parent ?? undefined)}>Up</button>
  </div>
  {#if error}<p class="error small">{error}</p>{/if}
  {#if listing}
    <ul>
      {#each listing.dirs as d (d.path)}
        <li><button type="button" class="ghost" onclick={() => open(d.path)}>📁 {d.name}</button></li>
      {:else}
        <li class="muted small">No sub-folders</li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .path { flex: 1; min-width: 260px; }
  ul { list-style: none; margin: 8px 0 0; padding: 4px; max-height: 260px; overflow: auto; border: 1px solid var(--line); border-radius: 8px; background: var(--bg); }
  li button { width: 100%; justify-content: flex-start; padding: 6px 8px; }
  li button:hover { background: var(--bg-3); }
  li.muted { padding: 8px; }
</style>
