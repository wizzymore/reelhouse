<script lang="ts">
  import { connect, isDesktop } from "./platform";
  import { detectCaps } from "./caps";
  import { router, go } from "./router.svelte";
  import { startLive } from "./store.svelte";
  import Nav from "./components/Nav.svelte";
  import Connect from "./routes/Connect.svelte";
  import Home from "./routes/Home.svelte";
  import LibraryView from "./routes/Library.svelte";
  import Show from "./routes/Show.svelte";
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
      if (phase === "ready") await startLive();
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

{#if phase === "loading"}
  <div class="center muted">Connecting…</div>
{:else if phase === "needs-server" || (isDesktop && route.name === "connect")}
  <Connect onconnected={onConnected} />
{:else if phase === "error"}
  <div class="center">
    <p>Could not reach the server: {error}</p>
    <button onclick={start}>Retry</button>
  </div>
{:else if route.name === "play"}
  {#key route.id}
    <Player id={route.id} from={route.from ?? null} />
  {/key}
{:else}
  <Nav />
  <main>
    {#if route.name === "home"}
      <Home />
    {:else if route.name === "library"}
      {#key route.id}<LibraryView id={route.id} />{/key}
    {:else if route.name === "show"}
      <Show library={route.library} show={route.show} />
    {:else if route.name === "item"}
      {#key route.id}<Item id={route.id} />{/key}
    {:else if route.name === "search"}
      <Search q={route.q} />
    {:else if route.name === "settings"}
      <Settings />
    {/if}
  </main>
{/if}
