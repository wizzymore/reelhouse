<script lang="ts">
  // "Fix match": search the online source again and pick the right movie,
  // show, album or book. Chosen matches stay (automatic lookups skip them).
  import { createMutation, createQuery } from "@tanstack/svelte-query";
  import { untrack } from "svelte";
  import { api } from "../api/client";
  import type { MatchCandidate } from "../api/gen/MatchCandidate";
  import { keys, queries } from "../api/queries";
  import { queryClient } from "../query";
  import type { MediaItem } from "../api/gen/MediaItem";
  import { Badge, Button, Input, Spinner } from "../lib/ui";

  let {
    item,
    open = $bindable(false),
    books = false,
  }: {
    /** The movie, or any episode / song / part of what is being matched. */
    item: MediaItem;
    open?: boolean;
    books?: boolean;
  } = $props();

  const what = $derived(
    item.kind === "movie" ? "movie" : item.kind === "episode" ? "show" : books ? "book" : "album",
  );
  const source = $derived(
    item.kind === "track" ? (books ? "Audible and Open Library" : "MusicBrainz") : "The Movie Database",
  );

  let dialog: HTMLDialogElement | undefined = $state();
  let q = $state("");
  let creator = $state("");
  let year = $state("");
  /** What was last searched for; the results are cached per search. */
  let searched = $state<{ q: string; year: number | null; creator: string } | null>(null);
  const searchQuery = createQuery(() => {
    const p = searched ?? { q: "", year: null, creator: "" };
    return { ...queries.match(item.id, p.q, p.year, p.creator), enabled: open && !!searched };
  });
  const message = (e: unknown) => String(e).replace(/^Error: /, "");

  const chooseMutation = createMutation(() => ({
    mutationFn: (c: MatchCandidate) => api.setMatch(item.id, c.id),
    onSuccess: () => {
      // New titles and pictures for the item, its show / album, and lists.
      for (const queryKey of [keys.allItems, keys.libraryItems(item.library_id), keys.home, keys.allSearches])
        void queryClient.invalidateQueries({ queryKey });
      open = false;
    },
  }));

  const results = $derived(searched ? (searchQuery.isError ? [] : (searchQuery.data ?? null)) : null);
  const busy = $derived(searchQuery.isFetching || chooseMutation.isPending);
  const error = $derived(
    chooseMutation.error ? message(chooseMutation.error) : searchQuery.error ? message(searchQuery.error) : "",
  );

  $effect(() => {
    if (open && dialog && !dialog.open) {
      q =
        item.kind === "movie"
          ? item.title
          : item.kind === "episode"
            ? (item.show_title ?? "")
            : (item.album ?? "");
      creator = item.kind === "track" ? (item.album_artist ?? "") : "";
      year = item.kind === "movie" && item.year ? String(item.year) : "";
      searched = null;
      chooseMutation.reset();
      dialog.showModal();
      untrack(() => search());
    } else if (!open && dialog?.open) {
      dialog.close();
    }
  });

  function search(e?: SubmitEvent) {
    e?.preventDefault();
    const next = { q, year: year ? Number(year) : null, creator };
    const same = searched?.q === next.q && searched.year === next.year && searched.creator === next.creator;
    searched = next;
    // The same search again: look again rather than show the cached answer
    // (a different one is fetched as its key changes).
    if (e && same) void searchQuery.refetch();
  }

  function choose(c: MatchCandidate) {
    chooseMutation.mutate(c);
  }
</script>

<dialog
  bind:this={dialog}
  onclose={() => (open = false)}
  class="m-auto w-[min(640px,92vw)] rounded-xl border border-line bg-surface-2 p-0 text-fg backdrop:bg-black/60"
>
  <div class="grid gap-3 p-5">
    <div class="flex items-center gap-2">
      <h2 class="m-0 flex-1">Fix match</h2>
      <Button variant="ghost" size="sm" onclick={() => (open = false)}>Close</Button>
    </div>
    <p class="m-0 text-sm text-muted">Search {source} for the right {what}.</p>
    <form class="flex flex-wrap gap-2" onsubmit={search}>
      <Input class="min-w-40 flex-1" placeholder="Title" bind:value={q} />
      {#if item.kind === "track"}
        <Input class="w-44" placeholder={books ? "Author" : "Artist"} bind:value={creator} />
      {:else if item.kind === "movie"}
        <Input class="w-24" placeholder="Year" inputmode="numeric" bind:value={year} />
      {/if}
      <Button type="submit" disabled={busy}>Search</Button>
    </form>
    {#if error}<p class="m-0 text-sm text-danger">{error}</p>{/if}
    <div class="max-h-[60vh] overflow-y-auto">
      {#if busy && !results}
        <div class="grid place-content-center p-6"><Spinner /></div>
      {:else if results && results.length === 0 && !error}
        <p class="text-muted">Nothing found. Try another spelling, or leave out the year.</p>
      {:else if results}
        <div class="grid gap-1">
          {#each results as c (c.id)}
            <button
              class="grid cursor-pointer grid-cols-[48px_1fr] items-start gap-3 rounded-lg p-2 text-left hover:bg-surface-3 disabled:cursor-wait"
              disabled={busy}
              onclick={() => choose(c)}
            >
              <div class={["overflow-hidden rounded bg-surface-3", item.kind === "track" && (!books || c.source === "Audible") ? "aspect-square" : "aspect-[2/3]"]}>
                {#if c.poster_url}<img class="block size-full object-cover" src={c.poster_url} alt="" loading="lazy" />{/if}
              </div>
              <div class="min-w-0">
                <div class="flex flex-wrap items-center gap-2">
                  <span class="font-semibold">{c.title}{c.year ? ` (${c.year})` : ""}</span>
                  {#if c.source}<Badge>{c.source}</Badge>{/if}
                </div>
                {#if c.creator}<div class="text-sm text-muted">{c.creator}</div>{/if}
                {#if c.overview}<div class="line-clamp-2 text-sm text-muted">{c.overview}</div>{/if}
              </div>
            </button>
          {/each}
        </div>
      {/if}
    </div>
  </div>
</dialog>
