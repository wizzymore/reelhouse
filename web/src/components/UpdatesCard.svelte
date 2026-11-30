<script lang="ts">
  import { onMount } from "svelte";
  import { Badge, Button, Card, Spinner } from "../lib/ui";
  import { isDesktop } from "../platform";
  import {
    checkAppUpdate,
    followServerInstall,
    installAppUpdate,
    installServerUpdate,
    refreshServerUpdate,
    updates,
  } from "../updates.svelte";
  import type { UpdatesOff } from "../api/gen/UpdatesOff";

  const offLabel: Record<UpdatesOff, string> = {
    development: "Self-update off (development build)",
    platform: "Updated by your package manager",
    disabled: "Self-update off",
  };

  let checkingServer = $state(false);

  // The app looks for updates a few seconds after it starts; when Settings is
  // opened before that (or the first try failed), load now instead of showing
  // an empty card.
  onMount(() => {
    if (!updates.server && !updates.serverLoading) void refreshServerUpdate();
    if (isDesktop && !updates.app.current && updates.app.phase === "idle") void checkAppUpdate();
  });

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
    if (await followServerInstall(target)) {
      location.reload();
      return;
    }
    if (updates.serverInstalling) {
      updates.serverInstalling = false;
      updates.serverError = "The server did not come back with the new version; check its log.";
    }
  }

  const serverProgress = $derived(
    updates.server?.install_stage === "downloading" && updates.server.progress != null
      ? Math.round(updates.server.progress * 100)
      : null,
  );

  const appBusy = $derived(updates.app.phase === "checking" || updates.app.phase === "downloading");
</script>

<!-- A row's status while something is in progress: spinner + text. -->
{#snippet busy(text: string)}
  <span class="inline-flex items-center gap-2 text-sm text-muted" role="status">
    <Spinner class="text-accent" />{text}
  </span>
{/snippet}

<!-- Stand-in for a version number that hasn't loaded yet. -->
{#snippet placeholder()}
  <span class="h-3.5 w-14 rounded-full bg-surface-3 motion-safe:animate-pulse" aria-hidden="true"></span>
{/snippet}

<Card section class="grid grid-cols-1 gap-3">
  <h2 class="m-0">Updates</h2>

  {#if isDesktop}
    <div class="grid gap-1.5" aria-busy={appBusy}>
      <div class="flex min-h-8 flex-wrap items-center gap-2.5">
        <strong>This app</strong>
        {#if updates.app.current}
          <span class="text-muted">{updates.app.current}</span>
        {:else}
          {@render placeholder()}
        {/if}
        <div class="flex-1"></div>
        {#if updates.app.phase === "available" && updates.app.available}
          <Badge variant="accent">{updates.app.available.version} available</Badge>
          <Button variant="primary" size="sm" onclick={installAppUpdate}>Install &amp; restart</Button>
        {:else if updates.app.phase === "downloading"}
          {@render busy(
            updates.app.progress == null
              ? "Downloading…"
              : `Downloading… ${Math.round(updates.app.progress * 100)}%`,
          )}
        {:else if updates.app.phase === "checking"}
          {@render busy("Checking for updates…")}
        {:else}
          <Button size="sm" onclick={checkAppUpdate}>Check for updates</Button>
        {/if}
      </div>
      {#if updates.app.phase === "downloading"}
        <div class="h-1 overflow-hidden rounded-full bg-surface-3">
          {#if updates.app.progress == null}
            <div class="h-full w-1/3 rounded-full bg-accent motion-safe:animate-pulse"></div>
          {:else}
            <div
              class="h-full rounded-full bg-accent transition-[width] duration-300"
              style:width="{Math.round(updates.app.progress * 100)}%"
            ></div>
          {/if}
        </div>
      {/if}
      {#if updates.app.phase === "idle" && updates.app.current}
        <p class="text-sm text-muted">Up to date.</p>
      {/if}
      {#if updates.app.available?.notes}<p class="text-sm whitespace-pre-line text-muted">{updates.app.available.notes}</p>{/if}
      {#if updates.app.error}<p class="text-sm text-danger">{updates.app.error}</p>{/if}
    </div>
  {/if}

  {#if updates.server}
    <div class="grid gap-1.5" aria-busy={checkingServer || updates.serverInstalling}>
      <div class="flex min-h-8 flex-wrap items-center gap-2.5">
        <strong>Server</strong>
        <span class="text-muted">{updates.server.current_version}</span>
        <div class="flex-1"></div>
        {#if !updates.server.enabled}
          <span class="text-sm text-muted">{offLabel[updates.server.off ?? "disabled"]}</span>
        {:else if updates.serverInstalling || updates.server.installing}
          {@render busy(
            updates.server?.install_stage === "downloading"
              ? `Downloading…${serverProgress != null ? ` ${serverProgress}%` : ""}`
              : "Installing… the server will restart.",
          )}
        {:else if checkingServer}
          {@render busy("Checking for updates…")}
        {:else if updates.server.available}
          <Badge variant="accent">{updates.server.available.version} available</Badge>
          <Button variant="primary" size="sm" onclick={installServer}>Install</Button>
        {:else}
          <Button size="sm" onclick={checkServer}>Check for updates</Button>
        {/if}
      </div>
      {#if updates.server.enabled && !updates.server.available && updates.server.last_checked && !checkingServer}
        <p class="text-sm text-muted">
          Up to date (checked {new Date(updates.server.last_checked * 1000).toLocaleString()}).
        </p>
      {/if}
      {#if updates.server.available?.notes}<p class="text-sm whitespace-pre-line text-muted">{updates.server.available.notes}</p>{/if}
      {#if updates.serverError}<p class="text-sm text-danger">{updates.serverError}</p>{/if}
      {#if updates.server.error && !updates.serverError}<p class="text-sm text-danger">{updates.server.error}</p>{/if}
      {#if updates.serverLoadFailed && !checkingServer && !updates.serverError}
        <p class="text-sm text-danger">Couldn't reach the server to check for updates.</p>
      {/if}
    </div>
  {:else if updates.serverLoadFailed && !updates.serverLoading}
    <div class="flex min-h-8 flex-wrap items-center gap-2.5">
      <strong>Server</strong>
      <span class="text-sm text-danger">Couldn't load the update status.</span>
      <div class="flex-1"></div>
      <Button size="sm" onclick={() => refreshServerUpdate()}>Retry</Button>
    </div>
  {:else}
    <div class="flex min-h-8 flex-wrap items-center gap-2.5" aria-busy="true">
      <strong>Server</strong>
      {@render placeholder()}
      <div class="flex-1"></div>
      {@render busy("Loading…")}
    </div>
  {/if}
</Card>
