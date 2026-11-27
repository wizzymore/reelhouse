<script lang="ts">
  import { api } from "../api/client";
  import type { FsListing } from "../api/gen/FsListing";
  import { Button, Input } from "../lib/ui";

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

<div>
  <div class="flex flex-wrap items-center gap-2.5">
    <Input class="min-w-[260px] flex-1" bind:value onchange={() => open(value)} placeholder="/path/on/the/server" />
    <Button disabled={!listing?.parent} onclick={() => open(listing?.parent ?? undefined)}>Up</Button>
  </div>
  {#if error}<p class="mt-2 text-sm text-danger">{error}</p>{/if}
  {#if listing}
    <ul class="mt-2 max-h-[260px] overflow-auto rounded-lg border border-line bg-surface p-1">
      {#each listing.dirs as d (d.path)}
        <li>
          <Button variant="ghost" class="w-full justify-start px-2 py-1.5 hover:bg-surface-3" onclick={() => open(d.path)}>
            📁 {d.name}
          </Button>
        </li>
      {:else}
        <li class="p-2 text-sm text-muted">No sub-folders</li>
      {/each}
    </ul>
  {/if}
</div>
