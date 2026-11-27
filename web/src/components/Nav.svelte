<script lang="ts">
  import { router, href, go } from "../router.svelte";
  import { live, activeJobs } from "../store.svelte";
  import { isDesktop, savedServer } from "../platform";

  let q = $state(router.route.name === "search" ? router.route.q : "");
  const running = $derived(activeJobs());
  const server = isDesktop ? savedServer() : null;

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (q.trim()) go({ name: "search", q: q.trim() });
  }

  const isActive = (id: number) => router.route.name === "library" && router.route.id === id;
</script>

<header>
  <a class="logo" href={href({ name: "home" })}>reelhouse</a>
  <nav>
    <a href={href({ name: "home" })} class:active={router.route.name === "home"}>Home</a>
    {#each live.libraries as lib (lib.id)}
      <a href={href({ name: "library", id: lib.id })} class:active={isActive(lib.id)}>{lib.name}</a>
    {/each}
  </nav>
  <div class="spacer"></div>
  <form onsubmit={submit}>
    <input type="search" placeholder="Search" bind:value={q} />
  </form>
  {#if running.length}
    <a class="jobs" href={href({ name: "settings" })} title={running.map((j) => j.title).join("\n")}>
      <span class="dot"></span>{running.length} task{running.length > 1 ? "s" : ""}
    </a>
  {/if}
  <a href={href({ name: "settings" })} class:active={router.route.name === "settings"}>Settings</a>
  {#if server}
    <a class="server muted small" href={href({ name: "connect" })} title="Switch server">{server.name}</a>
  {/if}
</header>

<style>
  header {
    position: sticky;
    top: 0;
    z-index: 10;
    display: flex;
    align-items: center;
    gap: 20px;
    padding: 12px 32px;
    background: color-mix(in srgb, var(--bg) 88%, transparent);
    backdrop-filter: blur(12px);
    border-bottom: 1px solid var(--line);
  }
  .logo { font-weight: 800; letter-spacing: -0.03em; font-size: 1.2rem; color: var(--accent); }
  nav { display: flex; gap: 4px; overflow-x: auto; }
  nav a, header > a:not(.logo) { padding: 6px 10px; border-radius: 8px; color: var(--muted); white-space: nowrap; }
  nav a:hover, header > a:hover { color: var(--text); }
  .active { color: var(--text) !important; background: var(--bg-3); }
  form input { width: 220px; }
  .jobs { display: flex; align-items: center; gap: 8px; font-size: 0.85rem; }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--accent); animation: pulse 1.2s infinite; }
  @keyframes pulse { 50% { opacity: 0.3; } }
</style>
