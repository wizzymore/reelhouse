<script lang="ts">
  import { api } from "../api/client";
  import type { LibraryKind } from "../api/gen/LibraryKind";
  import type { ServerStatus } from "../api/gen/ServerStatus";
  import { detectCaps, setMaxHeight } from "../caps";
  import FolderPicker from "../components/FolderPicker.svelte";
  import UpdatesCard from "../components/UpdatesCard.svelte";
  import { Badge, Button, Card, DescriptionList, Input, Select } from "../lib/ui";
  import { forgetServer, isDesktop, savedServer } from "../platform";
  import { go } from "../router.svelte";
  import { live, refreshLibraries } from "../store.svelte";

  let status = $state<ServerStatus | null>(null);
  let name = $state("");
  let error = $state("");

  let adding = $state(false);
  let newName = $state("");
  let newKind = $state<LibraryKind>("movies");
  let newPath = $state("");
  /** Type guessed from the chosen folder; applied until the user picks one. */
  let suggested = $state<LibraryKind | null>(null);
  let kindTouched = $state(false);
  $effect(() => {
    if (suggested && !kindTouched) newKind = suggested;
  });

  const kinds: [LibraryKind, string][] = [
    ["movies", "Movies"],
    ["shows", "TV shows"],
    ["music", "Music"],
    ["audiobooks", "Audiobooks"],
  ];

  async function changeKind(id: number, from: LibraryKind, e: Event) {
    const select = e.currentTarget as HTMLSelectElement;
    const kind = select.value as LibraryKind;
    const label = kinds.find(([k]) => k === kind)?.[1];
    if (!confirm(`Treat this library as ${label}? Its files are sorted again; watch progress is kept.`)) {
      select.value = from;
      return;
    }
    await api.updateLibrary(id, { name: null, kind });
    await refreshLibraries();
  }

  let maxHeight = $state(String(detectCaps().max_height ?? 0));
  const caps = detectCaps();

  api.status().then((s) => {
    status = s;
    name = s.info.name;
  });

  async function saveName() {
    status = await api.updateSettings({ name, default_optimize_profile: null });
  }

  async function saveProfile(e: Event) {
    const p = (e.currentTarget as HTMLSelectElement).value as "h264_aac" | "av1_opus";
    status = await api.updateSettings({ name: null, default_optimize_profile: p });
  }

  async function addLibrary(e: SubmitEvent) {
    e.preventDefault();
    error = "";
    try {
      await api.createLibrary({ name: newName || newPath.split(/[\\/]/).pop() || "Library", path: newPath, kind: newKind });
      adding = false;
      newName = "";
      kindTouched = false;
      await refreshLibraries();
    } catch (err) {
      error = String(err);
    }
  }

  async function removeLibrary(id: number, n: string) {
    if (!confirm(`Remove “${n}” from Reelhouse? Your files are not touched; thumbnails and optimized copies are deleted.`)) return;
    await api.deleteLibrary(id);
    await refreshLibraries();
  }

  function changeMaxHeight() {
    setMaxHeight(Number(maxHeight));
  }

  function switchServer() {
    forgetServer();
    go({ name: "connect" });
    location.reload();
  }

  const statusLabel: Record<string, string> = { queued: "Queued", running: "Running", done: "Done", failed: "Failed", cancelled: "Cancelled" };
</script>
<h1>Settings</h1>

<!-- min-w-0: let cards shrink to their column instead of growing with long names.
     Inside, grid-cols-1 (minmax(0, 1fr)) does the same for the cards' own grids:
     an implicit grid column grows to its widest content (e.g. a long folder name). -->
<div class="grid grid-cols-[repeat(auto-fit,minmax(min(420px,100%),1fr))] items-start gap-5 *:min-w-0">
  <Card section class="grid grid-cols-1 gap-3">
    <h2 class="m-0">Libraries</h2>
    {#each live.libraries as lib (lib.id)}
      <div class="flex flex-wrap items-center gap-2.5 border-b border-line py-2">
        <div class="min-w-0">
          <strong>{lib.name}</strong>
          <div class="text-sm break-all text-muted">{lib.path} · {lib.item_count} items</div>
        </div>
        <div class="flex-1"></div>
        <Select title="Library type" value={lib.kind} onchange={(e) => changeKind(lib.id, lib.kind, e)}>
          {#each kinds as [k, label] (k)}<option value={k}>{label}</option>{/each}
        </Select>
        <Button onclick={() => api.scanLibrary(lib.id)}>Rescan</Button>
        <Button variant="danger" onclick={() => removeLibrary(lib.id, lib.name)}>Remove</Button>
      </div>
    {/each}

    {#if adding}
      <form class="grid grid-cols-1 gap-2.5" onsubmit={addLibrary}>
        <div class="flex flex-wrap gap-2.5">
          <Input class="flex-1" placeholder="Name (e.g. Movies)" bind:value={newName} />
          <Select bind:value={newKind} onchange={() => (kindTouched = true)}>
            {#each kinds as [k, label] (k)}<option value={k}>{label}</option>{/each}
          </Select>
        </div>
        <p class="text-sm text-muted">Pick a folder on the server machine:</p>
        <FolderPicker bind:value={newPath} bind:suggested />
        {#if suggested && !kindTouched}
          <p class="text-sm text-muted">This folder looks like {kinds.find(([k]) => k === suggested)?.[1]}.</p>
        {/if}
        {#if error}<p class="text-sm text-danger">{error}</p>{/if}
        <div class="flex gap-2.5">
          <Button variant="primary" type="submit" disabled={!newPath}>Add library</Button>
          <Button onclick={() => (adding = false)}>Cancel</Button>
        </div>
      </form>
    {:else}
      <div><Button variant="primary" onclick={() => (adding = true)}>Add library</Button></div>
    {/if}
  </Card>

  <Card section class="grid grid-cols-1 gap-3">
    <h2 class="m-0">Server</h2>
    {#if status}
      <form class="flex gap-2.5" onsubmit={(e) => (e.preventDefault(), saveName())}>
        <Input class="flex-1" bind:value={name} />
        <Button type="submit" disabled={name === status.info.name}>Rename</Button>
      </form>
      <DescriptionList>
        <dt>Version</dt><dd>{status.info.version}</dd>
        <dt>Address</dt><dd>{status.info.hostname}:{status.info.port}</dd>
        <dt>ffmpeg</dt><dd>{status.ffmpeg_version ?? "not found: install ffmpeg on the server"}</dd>
        <dt>Hardware encoding</dt><dd>{status.hw.selected}</dd>
        <dt>Encoders</dt><dd class="text-sm">{status.hw.working_encoders.join(", ") || "none"}</dd>
        <dt>Data</dt><dd class="text-sm">{status.data_dir}</dd>
        <dt>Optimize default</dt>
        <dd>
          <Select value={status.default_optimize_profile} onchange={saveProfile}>
            <option value="h264_aac">H.264 / AAC (MP4)</option>
            <option value="av1_opus">AV1 / Opus (WebM)</option>
          </Select>
        </dd>
      </DescriptionList>
    {/if}
  </Card>

  <Card section class="grid grid-cols-1 gap-3">
    <h2 class="m-0">This device</h2>
    <DescriptionList>
      {#if isDesktop}
        <dt>Server</dt>
        <dd class="flex flex-wrap items-center gap-2.5">
          {savedServer()?.name} <span class="text-sm text-muted">{savedServer()?.url}</span>
          <Button size="sm" onclick={switchServer}>Switch</Button>
        </dd>
      {/if}
      <dt>Decodes video</dt><dd>{caps.video_codecs.join(", ") || "none"}{caps.ten_bit ? " (10-bit ok)" : ""}</dd>
      <dt>Decodes audio</dt><dd>{caps.audio_codecs.join(", ") || "none"}</dd>
      <dt>Containers</dt><dd>{caps.containers.join(", ")}</dd>
      <dt>Max resolution</dt>
      <dd>
        <Select bind:value={maxHeight} onchange={changeMaxHeight}>
          <option value="0">Original</option>
          <option value="2160">2160p</option>
          <option value="1080">1080p</option>
          <option value="720">720p</option>
        </Select>
      </dd>
    </DescriptionList>
  </Card>

  <UpdatesCard />

  <Card section class="grid grid-cols-1 gap-3">
    <h2 class="m-0">Tasks</h2>
    {#each live.jobs as job (job.id)}
      <div class="grid gap-1 border-b border-line py-2">
        <div class="flex items-center gap-2.5">
          <span>{job.title}</span>
          <div class="flex-1"></div>
          <Badge>{statusLabel[job.status]}</Badge>
          {#if job.status === "running" || job.status === "queued"}
            <Button size="sm" onclick={() => api.cancelJob(job.id)}>Cancel</Button>
          {/if}
        </div>
        {#if job.status === "running"}<progress class="w-full" max="1" value={job.progress}></progress>{/if}
        {#if job.message}<div class="text-sm text-muted">{job.message}</div>{/if}
      </div>
    {:else}
      <p class="text-muted">No tasks yet.</p>
    {/each}
  </Card>
</div>
