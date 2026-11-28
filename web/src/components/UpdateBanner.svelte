<script lang="ts">
  // Tells the user about a new version of the server or of this desktop app,
  // once per version ("Not now" hides it until the next one), and shows a
  // server update's progress while it installs. Installing is still up to the
  // user (Settings › Updates, or the server's tray menu).
  import { Button } from "../lib/ui";
  import { href, router } from "../router.svelte";
  import { updates } from "../updates.svelte";

  const KEY = "reelhouse.updateDismissed";
  type Dismissed = { server?: string; app?: string };

  function load(): Dismissed {
    try {
      return JSON.parse(localStorage.getItem(KEY) ?? "{}") ?? {};
    } catch {
      return {};
    }
  }
  let dismissed = $state<Dismissed>(load());

  function dismiss(which: keyof Dismissed, version: string) {
    dismissed = { ...dismissed, [which]: version };
    localStorage.setItem(KEY, JSON.stringify(dismissed));
  }

  const server = $derived(updates.server);
  const installing = $derived(!!server?.installing || updates.serverInstalling);
  const serverNew = $derived(
    server?.enabled && server.available && !installing && dismissed.server !== server.available.version
      ? server.available.version
      : null,
  );
  const appNew = $derived(
    updates.app.phase === "available" && updates.app.available && dismissed.app !== updates.app.available.version
      ? updates.app.available.version
      : null,
  );
  const progress = $derived(
    server?.install_stage === "downloading" && server.progress != null ? Math.round(server.progress * 100) : null,
  );
  const onSettings = $derived(router.route.name === "settings");
</script>

{#snippet bar(text: string, actions: import("svelte").Snippet | null)}
  <div class="border-b border-line bg-surface-2" role="status">
    <div class="mx-auto flex max-w-[1600px] flex-wrap items-center gap-2.5 px-8 py-2 text-sm">
      <span class="size-2 shrink-0 rounded-full bg-accent" aria-hidden="true"></span>
      <span class="min-w-0 flex-1">{text}</span>
      {@render actions?.()}
    </div>
  </div>
{/snippet}

{#if installing}
  {@render bar(
    server?.install_stage === "installing"
      ? "Installing the server update… the server restarts when it's done."
      : progress != null
        ? `Downloading the server update… ${progress}%`
        : "Downloading the server update…",
    null,
  )}
{:else}
  {#if serverNew}
    {#snippet serverActions()}
      {#if !onSettings}<Button size="sm" variant="primary" href={href({ name: "settings" })}>View update</Button>{/if}
      <Button size="sm" variant="ghost" onclick={() => dismiss("server", serverNew!)}>Not now</Button>
    {/snippet}
    {@render bar(`Reelhouse Server ${serverNew} is available (this server runs ${server?.current_version}).`, serverActions)}
  {/if}
  {#if appNew}
    {#snippet appActions()}
      {#if !onSettings}<Button size="sm" variant="primary" href={href({ name: "settings" })}>View update</Button>{/if}
      <Button size="sm" variant="ghost" onclick={() => dismiss("app", appNew!)}>Not now</Button>
    {/snippet}
    {@render bar(`Reelhouse ${appNew} is available for this app (you have ${updates.app.current}).`, appActions)}
  {/if}
{/if}
