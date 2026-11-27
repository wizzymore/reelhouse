<script lang="ts">
  // Desktop only: find servers on the LAN and pair with one.
  import type { DiscoveredServer } from "../api/gen/DiscoveredServer";
  import { discover, probe, reachableUrl, savedServer, useServer } from "../platform";

  let { onconnected }: { onconnected: () => void } = $props();

  let servers = $state<DiscoveredServer[]>([]);
  let searching = $state(false);
  let error = $state("");
  let manual = $state("");
  const current = savedServer();

  async function search() {
    searching = true;
    error = "";
    try {
      servers = await discover(3000);
      // Exactly one server and nothing paired yet: just use it.
      if (servers.length === 1 && !current) await pick(servers[0]);
    } catch (e) {
      error = String(e);
    } finally {
      searching = false;
    }
  }

  async function pick(s: DiscoveredServer) {
    const url = await reachableUrl(s);
    if (!url) {
      error = `${s.name} was found but did not answer on ${s.urls.join(", ")}`;
      return;
    }
    useServer({ id: s.id, name: s.name, url });
    onconnected();
  }

  async function connectManual(e: SubmitEvent) {
    e.preventDefault();
    let url = manual.trim();
    if (!/^https?:\/\//.test(url)) url = `http://${url}`;
    const info = await probe(url, 3000);
    if (!info) {
      error = `No Reelhouse server answered at ${url}`;
      return;
    }
    useServer({ id: info.id, name: info.name, url });
    onconnected();
  }

  search();
</script>

<div class="wrap">
  <h1>Find your media server</h1>
  <p class="muted">Looking for Reelhouse servers on your network…</p>

  <div class="list">
    {#each servers as s (s.id)}
      <button class="server" onclick={() => pick(s)}>
        <strong>{s.name}</strong>
        <span class="muted small">{s.urls[0]} · v{s.version}{s.id === current?.id ? " · current" : ""}</span>
      </button>
    {:else}
      <div class="muted card">{searching ? "Searching…" : "No servers found yet."}</div>
    {/each}
  </div>

  <div class="row">
    <button onclick={search} disabled={searching}>{searching ? "Searching…" : "Search again"}</button>
  </div>

  {#if error}<p class="error">{error}</p>{/if}

  <details>
    <summary class="muted small">Server not showing up?</summary>
    <p class="muted small">
      Discovery uses mDNS and a UDP broadcast, which some routers or firewalls block. You can enter the server's
      address instead.
    </p>
    <form class="row" onsubmit={connectManual}>
      <input bind:value={manual} placeholder="192.168.1.20:7480" />
      <button type="submit">Connect</button>
    </form>
  </details>
</div>

<style>
  .wrap { max-width: 560px; margin: 12vh auto; padding: 0 24px; display: grid; gap: 16px; }
  .list { display: grid; gap: 10px; }
  .server { display: grid; text-align: left; gap: 2px; padding: 14px 16px; justify-content: stretch; }
  .server:hover { border-color: var(--accent); }
  details form { margin-top: 8px; }
  details input { flex: 1; }
</style>
