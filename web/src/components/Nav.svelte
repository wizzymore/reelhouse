<script lang="ts">
  import { router, href, go } from "../router.svelte";
  import { createQuery } from "@tanstack/svelte-query";
  import { queries } from "../api/queries";
  import { isActive as jobActive } from "../live";
  import { isDesktop, savedServer } from "../platform";
  import { Input } from "../lib/ui";
  import { anyUpdate } from "../updates.svelte";

  let q = $state(router.route.name === "search" ? router.route.q : "");
  const libraries = createQuery(() => queries.libraries());
  const jobs = createQuery(() => queries.jobs());
  const running = $derived((jobs.data ?? []).filter(jobActive));
  const server = isDesktop ? savedServer() : null;

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (q.trim()) go({ name: "search", q: q.trim() });
  }

  const isActive = (id: number) => router.route.name === "library" && router.route.id === id;

  const link = "rounded-lg px-2.5 py-1.5 whitespace-nowrap text-muted hover:text-fg";
  const active = "bg-surface-3 text-fg!";
</script>

<header
  class="sticky top-0 z-10 flex items-center gap-5 border-b border-line bg-surface/90 px-8 py-3 backdrop-blur-md"
>
  <a class="text-xl font-extrabold tracking-tighter text-accent" href={href({ name: "home" })}>reelhouse</a>
  <nav class="flex gap-1 overflow-x-auto">
    <a class={[link, router.route.name === "home" && active]} href={href({ name: "home" })}>Home</a>
    {#each libraries.data ?? [] as lib (lib.id)}
      <a class={[link, isActive(lib.id) && active]} href={href({ name: "library", id: lib.id })}>{lib.name}</a>
    {/each}
  </nav>
  <div class="flex-1"></div>
  <form onsubmit={submit}>
    <Input class="w-56" type="search" placeholder="Search" bind:value={q} />
  </form>
  {#if running.length}
    <a
      class={[link, "flex items-center gap-2 text-sm"]}
      href={href({ name: "settings" })}
      title={running.map((j) => j.title).join("\n")}
    >
      <span class="size-2 animate-pulse rounded-full bg-accent"></span>{running.length} task{running.length > 1 ? "s" : ""}
    </a>
  {/if}
  <a class={[link, router.route.name === "settings" && active]} href={href({ name: "settings" })}>
    Settings
    {#if anyUpdate()}<span class="ml-1 inline-block size-2 rounded-full bg-accent" title="Update available"></span>{/if}
  </a>
  {#if server}
    <a class={[link, "text-sm"]} href={href({ name: "connect" })} title="Switch server">{server.name}</a>
  {/if}
</header>
