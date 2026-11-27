<script lang="ts">
  import { api } from "../api/client";
  import type { HomeResponse } from "../api/gen/HomeResponse";
  import Card from "../components/Card.svelte";
  import { href } from "../router.svelte";
  import { live } from "../store.svelte";

  let data = $state<HomeResponse | null>(null);
  let error = $state("");

  $effect(() => {
    live.version; // re-fetch when libraries change
    api.home().then((d) => (data = d), (e) => (error = String(e)));
  });
</script>

{#if error}
  <p class="error">{error}</p>
{:else if data}
  {#if live.libraries.length === 0}
    <div class="card empty">
      <h2>Welcome to Reelhouse</h2>
      <p class="muted">Add a folder with movies or shows to get started.</p>
      <a class="button primary" href={href({ name: "settings" })}>Add a library</a>
    </div>
  {/if}

  {#if data.continue_watching.length}
    <section>
      <h2>Continue watching</h2>
      <div class="shelf">
        {#each data.continue_watching as item (item.id)}
          <Card {item} link={href({ name: "play", id: item.id })} />
        {/each}
      </div>
    </section>
  {/if}

  {#if data.recently_added.length}
    <section>
      <h2>Recently added</h2>
      <div class="shelf">
        {#each data.recently_added as item (item.id)}
          <Card {item} />
        {/each}
      </div>
    </section>
  {/if}
{/if}

<style>
  .empty { max-width: 520px; display: grid; gap: 8px; justify-items: start; }
</style>
