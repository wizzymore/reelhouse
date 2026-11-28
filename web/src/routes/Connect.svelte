<script lang="ts">
  // Desktop only: find servers on the LAN and pair with one.
  import type { DiscoveredServer } from "../api/gen/DiscoveredServer";
  import { discover, probe, reachableUrl, savedServer, useServer } from "../platform";
  import { Button, Card, Input } from "../lib/ui";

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

<span data-ready hidden></span>
<div class="mx-auto my-[12vh] grid max-w-[560px] gap-4 px-6">
  <h1>Find your media server</h1>
  <p class="text-muted">Looking for Reelhouse servers on your network…</p>

  <div class="grid gap-2.5">
    {#each servers as s (s.id)}
      <Button class="grid justify-stretch gap-0.5 px-4 py-3.5 text-left hover:border-accent" onclick={() => pick(s)}>
        <strong>{s.name}</strong>
        <span class="text-sm text-muted">{s.urls[0]} · v{s.version}{s.id === current?.id ? " · current" : ""}</span>
      </Button>
    {:else}
      <Card class="text-muted">{searching ? "Searching…" : "No servers found yet."}</Card>
    {/each}
  </div>

  <div>
    <Button onclick={search} disabled={searching}>{searching ? "Searching…" : "Search again"}</Button>
  </div>

  {#if error}<p class="text-danger">{error}</p>{/if}

  <details>
    <summary class="cursor-pointer text-sm text-muted">Server not showing up?</summary>
    <p class="mt-2 text-sm text-muted">
      Discovery uses mDNS and a UDP broadcast, which some routers or firewalls block. You can enter the server's
      address instead.
    </p>
    <form class="mt-2 flex gap-2.5" onsubmit={connectManual}>
      <Input class="flex-1" bind:value={manual} placeholder="192.168.1.20:7480" />
      <Button type="submit">Connect</Button>
    </form>
  </details>
</div>
