<script lang="ts">
  import { createQuery, keepPreviousData } from "@tanstack/svelte-query";
  import { untrack } from "svelte";
  import type { LibraryKind } from "../api/gen/LibraryKind";
  import { queries } from "../api/queries";
  import { Button, Input } from "../lib/ui";

  /** `suggested`: the library type the chosen folder looks like (or null). */
  let {
    value = $bindable(""),
    suggested = $bindable(null),
  }: { value: string; suggested?: LibraryKind | null } = $props();
  /** The folder being shown (undefined: the server's default). Folders
   *  already visited show at once from the cache. */
  let path = $state<string | undefined>(untrack(() => value) || undefined);
  const fs = createQuery(() => ({ ...queries.fs(path), placeholderData: keepPreviousData }));
  const listing = $derived(fs.data ?? null);
  const error = $derived(fs.error ? String(fs.error) : "");

  // The shown folder becomes the value (the server resolves `~`, `..`, …).
  $effect(() => {
    if (fs.data && !fs.isPlaceholderData) {
      value = fs.data.path;
      suggested = fs.data.suggested_kind;
    }
  });

  function open(p?: string) {
    path = p;
  }

  /** The root (drive) the shown folder is on: the longest matching one, so a
   *  macOS volume wins over `/`. Windows paths are case-insensitive. */
  const currentRoot = $derived.by(() => {
    if (!listing) return null;
    const path = listing.path.toLowerCase();
    return (
      listing.roots
        .filter((r) => path.startsWith(r.path.toLowerCase()))
        .sort((a, b) => b.path.length - a.path.length)[0]?.path ?? null
    );
  });

</script>

<div>
  <div class="flex flex-wrap items-center gap-2.5">
    <Input class="min-w-0 flex-1 basis-[260px]" bind:value
      onchange={() => open(value)}
      onkeydown={(e) => {
        // Enter opens the typed folder; it must not submit the surrounding form.
        if (e.key === "Enter") {
          e.preventDefault();
          void open(value);
        }
      }} placeholder="/path/on/the/server" />
    <Button disabled={!listing?.parent} onclick={() => open(listing?.parent ?? undefined)}>Up</Button>
  </div>
  {#if listing && listing.roots.length > 1}
    <div class="mt-2 flex flex-wrap gap-1.5" role="group" aria-label="Drives">
      {#each listing.roots as r (r.path)}
        <Button
          size="sm"
          variant={r.path === currentRoot ? "primary" : "default"}
          aria-pressed={r.path === currentRoot}
          title={r.path}
          onclick={() => open(r.path)}
        >
          {r.name}
        </Button>
      {/each}
    </div>
  {/if}
  {#if error}<p class="mt-2 text-sm text-danger">{error}</p>{/if}
  {#if listing}
    <ul class="mt-2 max-h-[260px] overflow-auto rounded-lg border border-line bg-surface p-1">
      {#each listing.dirs as d (d.path)}
        <li>
          <Button
            variant="ghost"
            class="w-full min-w-0 justify-start px-2 py-1.5 hover:bg-surface-3"
            title={d.name}
            onclick={() => open(d.path)}
          >
            <span class="truncate">📁 {d.name}</span>
          </Button>
        </li>
      {:else}
        <li class="p-2 text-sm text-muted">No sub-folders</li>
      {/each}
    </ul>
  {/if}
</div>
