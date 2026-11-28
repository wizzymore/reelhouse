<script lang="ts">
  import { api } from "../api/client";
  import type { HomeResponse } from "../api/gen/HomeResponse";
  import MediaCard from "../components/MediaCard.svelte";
  import Shelf from "../components/Shelf.svelte";
  import { Button, Card } from "../lib/ui";
  import { href } from "../router.svelte";
  import { live } from "../store.svelte";

  let data = $state<HomeResponse | null>(null);
  let error = $state("");

  $effect(() => {
    void live.version; // re-fetch when libraries change
    api.home().then((d) => (data = d), (e) => (error = String(e)));
  });
</script>

{#if error}
  <p class="text-danger">{error}</p>
{:else if data}
  <span data-ready hidden></span>
  <div class="space-y-8">
    {#if live.libraries.length === 0}
      <Card class="grid max-w-[520px] justify-items-start gap-2">
        <h2>Welcome to Reelhouse</h2>
        <p class="text-muted">Add a folder with movies, shows, music or audiobooks to get started.</p>
        <Button variant="primary" href={href({ name: "settings" })}>Add a library</Button>
      </Card>
    {/if}

    {#if data.continue_watching.length}
      <Shelf title="Continue" posters>
        {#each data.continue_watching as item (item.id)}
          <!-- Audiobooks open their book page (Resume); videos play. -->
          <MediaCard {item} link={item.kind === "track" ? undefined : href({ name: "play", id: item.id })} />
        {/each}
      </Shelf>
    {/if}

    {#if data.recently_added.length}
      <Shelf title="Recently added" posters>
        {#each data.recently_added as item (item.id)}
          <MediaCard {item} />
        {/each}
      </Shelf>
    {/if}
  </div>
{/if}
