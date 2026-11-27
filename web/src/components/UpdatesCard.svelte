<script lang="ts">
  import { api } from "../api/client";
  import { Badge, Button, Card } from "../lib/ui";
  import { isDesktop } from "../platform";
  import {
    checkAppUpdate,
    installAppUpdate,
    installServerUpdate,
    refreshServerUpdate,
    updates,
  } from "../updates.svelte";

  let checkingServer = $state(false);

  async function checkServer() {
    checkingServer = true;
    await refreshServerUpdate(true);
    checkingServer = false;
  }

  // After installing, the server restarts; reload once the new version answers.
  async function installServer() {
    const target = updates.server?.available?.version;
    await installServerUpdate();
    if (!updates.serverInstalling || !target) return;
    for (let i = 0; i < 600; i++) {
      await new Promise((r) => setTimeout(r, 1000));
      const info = await api.status().catch(() => null);
      if (info?.info.version === target) {
        location.reload();
        return;
      }
    }
    updates.serverInstalling = false;
    updates.serverError = "The server did not come back with the new version; check its log.";
  }

  const pct = (p: number | null) => (p == null ? "" : ` ${Math.round(p * 100)}%`);
</script>

<Card section class="grid gap-3">
  <h2 class="m-0">Updates</h2>

  {#if isDesktop}
    <div class="grid gap-1.5">
      <div class="flex flex-wrap items-center gap-2.5">
        <strong>This app</strong>
        <span class="text-muted">{updates.app.current ?? ""}</span>
        <div class="flex-1"></div>
        {#if updates.app.phase === "available" && updates.app.available}
          <Badge variant="accent">{updates.app.available.version} available</Badge>
          <Button variant="primary" size="sm" onclick={installAppUpdate}>Install &amp; restart</Button>
        {:else if updates.app.phase === "downloading"}
          <span class="text-sm">Downloading…{pct(updates.app.progress)}</span>
        {:else}
          <Button size="sm" disabled={updates.app.phase === "checking"} onclick={checkAppUpdate}>
            {updates.app.phase === "checking" ? "Checking…" : "Check for updates"}
          </Button>
        {/if}
      </div>
      {#if updates.app.phase === "idle" && updates.app.current}
        <p class="text-sm text-muted">Up to date.</p>
      {/if}
      {#if updates.app.available?.notes}<p class="text-sm whitespace-pre-line text-muted">{updates.app.available.notes}</p>{/if}
      {#if updates.app.error}<p class="text-sm text-danger">{updates.app.error}</p>{/if}
    </div>
  {/if}

  {#if updates.server}
    <div class="grid gap-1.5">
      <div class="flex flex-wrap items-center gap-2.5">
        <strong>Server</strong>
        <span class="text-muted">{updates.server.current_version}</span>
        <div class="flex-1"></div>
        {#if !updates.server.enabled}
          <span class="text-sm text-muted">Self-update off (development build)</span>
        {:else if updates.serverInstalling || updates.server.installing}
          <span class="text-sm">Installing… the server will restart.</span>
        {:else if updates.server.available}
          <Badge variant="accent">{updates.server.available.version} available</Badge>
          <Button variant="primary" size="sm" onclick={installServer}>Install</Button>
        {:else}
          <Button size="sm" disabled={checkingServer} onclick={checkServer}>
            {checkingServer ? "Checking…" : "Check for updates"}
          </Button>
        {/if}
      </div>
      {#if updates.server.enabled && !updates.server.available && updates.server.last_checked}
        <p class="text-sm text-muted">
          Up to date (checked {new Date(updates.server.last_checked * 1000).toLocaleString()}).
        </p>
      {/if}
      {#if updates.server.available?.notes}<p class="text-sm whitespace-pre-line text-muted">{updates.server.available.notes}</p>{/if}
      {#if updates.serverError}<p class="text-sm text-danger">{updates.serverError}</p>{/if}
      {#if updates.server.error && !updates.serverError}<p class="text-sm text-danger">{updates.server.error}</p>{/if}
    </div>
  {/if}
</Card>
