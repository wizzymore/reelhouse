<script lang="ts">
  import { connect, isDesktop } from "./platform";
  import { detectCaps } from "./caps";
  import { Button } from "./lib/ui";
  import { router, go } from "./router.svelte";
  import { QueryClientProvider } from "@tanstack/svelte-query";
  import { startLive } from "./live";
  import { queryClient } from "./query";
  import { startUpdateChecks } from "./updates.svelte";
  import Nav from "./components/Nav.svelte";
  import UpdateBanner from "./components/UpdateBanner.svelte";
  import Connect from "./routes/Connect.svelte";
  import Home from "./routes/Home.svelte";
  import LibraryView from "./routes/Library.svelte";
  import Show from "./routes/Show.svelte";
  import Album from "./routes/Album.svelte";
  import PlayerBar from "./components/PlayerBar.svelte";
  import { music } from "./music.svelte";
  import Item from "./routes/Item.svelte";
  import Player from "./routes/Player.svelte";
  import Search from "./routes/Search.svelte";
  import Settings from "./routes/Settings.svelte";

  let phase = $state<"loading" | "ready" | "needs-server" | "error">("loading");
  let error = $state("");

  console.info(`reelhouse ${isDesktop ? "desktop" : "browser"}; decodes ${JSON.stringify(detectCaps())}`);

  async function start() {
    phase = "loading";
    try {
      phase = await connect();
      if (phase === "ready") {
        // Possibly another server than before (desktop app): forget its data.
        queryClient.clear();
        await startLive();
        // Look for updates once things have settled, and daily after that.
        setTimeout(startUpdateChecks, 3000);
      }
    } catch (e) {
      error = String(e);
      phase = "error";
    }
  }

  function onConnected() {
    go({ name: "home" });
    start();
  }

  start();

  const route = $derived(router.route);
</script>

<QueryClientProvider client={queryClient}>
{#if phase === "loading"}
  <div class="grid min-h-screen place-content-center text-muted">Connecting…</div>
{:else if phase === "needs-server" || (isDesktop && route.name === "connect")}
  <Connect onconnected={onConnected} />
{:else if phase === "error"}
  <div class="grid min-h-screen place-content-center gap-3 text-center">
    <p>Could not reach the server: {error}</p>
    <Button class="justify-self-center" onclick={start}>Retry</Button>
  </div>
{:else if route.name === "play"}
  {#key route.id}
    <Player id={route.id} from={route.from ?? null} />
  {/key}
{:else}
  <Nav />
  <UpdateBanner />
  <main class="mx-auto max-w-[1600px] px-8 pt-6 {music.queue.length ? 'pb-32' : 'pb-16'}">
    {#if route.name === "home"}
      <Home />
    {:else if route.name === "library"}
      {#key route.id}<LibraryView id={route.id} />{/key}
    {:else if route.name === "show"}
      <Show library={route.library} show={route.show} />
    {:else if route.name === "album"}
      <Album library={route.library} artist={route.artist} album={route.album} />
    {:else if route.name === "item"}
      {#key route.id}<Item id={route.id} />{/key}
    {:else if route.name === "search"}
      <Search q={route.q} />
    {:else if route.name === "settings"}
      <Settings />
    {/if}
  </main>
  <PlayerBar />
{/if}
{#if import.meta.env.DEV || import.meta.env.VITE_DEVTOOLS === "1"}
  <!-- Dev server and debug server builds only (VITE_DEVTOOLS, set by
       crates/server/build.rs): release builds don't contain it at all. -->
  {#await import("@tanstack/svelte-query-devtools") then { SvelteQueryDevtools }}
    <SvelteQueryDevtools buttonPosition="bottom-left" />
  {/await}
{/if}
</QueryClientProvider>
