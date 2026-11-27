<script lang="ts">
  import { api } from "../api/client";
  import type { LibraryKind } from "../api/gen/LibraryKind";
  import type { ServerStatus } from "../api/gen/ServerStatus";
  import { detectCaps, setMaxHeight } from "../caps";
  import FolderPicker from "../components/FolderPicker.svelte";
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

<div class="cols">
  <section class="card">
    <h2>Libraries</h2>
    {#each live.libraries as lib (lib.id)}
      <div class="lib row">
        <div>
          <strong>{lib.name}</strong> <span class="badge">{lib.kind}</span>
          <div class="muted small">{lib.path} · {lib.item_count} items</div>
        </div>
        <div class="spacer"></div>
        <button onclick={() => api.scanLibrary(lib.id)}>Rescan</button>
        <button class="danger" onclick={() => removeLibrary(lib.id, lib.name)}>Remove</button>
      </div>
    {/each}

    {#if adding}
      <form class="add" onsubmit={addLibrary}>
        <div class="row">
          <input placeholder="Name (e.g. Movies)" bind:value={newName} />
          <select bind:value={newKind}>
            <option value="movies">Movies</option>
            <option value="shows">TV shows</option>
          </select>
        </div>
        <p class="muted small">Pick a folder on the server machine:</p>
        <FolderPicker bind:value={newPath} />
        {#if error}<p class="error small">{error}</p>{/if}
        <div class="row">
          <button class="primary" type="submit" disabled={!newPath}>Add library</button>
          <button type="button" onclick={() => (adding = false)}>Cancel</button>
        </div>
      </form>
    {:else}
      <button class="primary" onclick={() => (adding = true)}>Add library</button>
    {/if}
  </section>

  <section class="card">
    <h2>Server</h2>
    {#if status}
      <form class="row" onsubmit={(e) => (e.preventDefault(), saveName())}>
        <input bind:value={name} />
        <button type="submit" disabled={name === status.info.name}>Rename</button>
      </form>
      <dl>
        <dt>Version</dt><dd>{status.info.version}</dd>
        <dt>Address</dt><dd>{status.info.hostname}:{status.info.port}</dd>
        <dt>ffmpeg</dt><dd>{status.ffmpeg_version ?? "not found: install ffmpeg on the server"}</dd>
        <dt>Hardware encoding</dt><dd>{status.hw.selected}</dd>
        <dt>Encoders</dt><dd class="small">{status.hw.working_encoders.join(", ") || "none"}</dd>
        <dt>Data</dt><dd class="small">{status.data_dir}</dd>
        <dt>Optimize default</dt>
        <dd>
          <select value={status.default_optimize_profile} onchange={saveProfile}>
            <option value="h264_aac">H.264 / AAC (MP4)</option>
            <option value="av1_opus">AV1 / Opus (WebM)</option>
          </select>
        </dd>
      </dl>
    {/if}
  </section>

  <section class="card">
    <h2>This device</h2>
    <dl>
      {#if isDesktop}
        <dt>Server</dt>
        <dd class="row">{savedServer()?.name} <span class="muted small">{savedServer()?.url}</span> <button onclick={switchServer}>Switch</button></dd>
      {/if}
      <dt>Decodes video</dt><dd>{caps.video_codecs.join(", ") || "none"}{caps.ten_bit ? " (10-bit ok)" : ""}</dd>
      <dt>Decodes audio</dt><dd>{caps.audio_codecs.join(", ") || "none"}</dd>
      <dt>Containers</dt><dd>{caps.containers.join(", ")}</dd>
      <dt>Max resolution</dt>
      <dd>
        <select bind:value={maxHeight} onchange={changeMaxHeight}>
          <option value="0">Original</option>
          <option value="2160">2160p</option>
          <option value="1080">1080p</option>
          <option value="720">720p</option>
        </select>
      </dd>
    </dl>
  </section>

  <section class="card">
    <h2>Tasks</h2>
    {#each live.jobs as job (job.id)}
      <div class="job">
        <div class="row">
          <span>{job.title}</span>
          <div class="spacer"></div>
          <span class="badge">{statusLabel[job.status]}</span>
          {#if job.status === "running" || job.status === "queued"}
            <button class="small" onclick={() => api.cancelJob(job.id)}>Cancel</button>
          {/if}
        </div>
        {#if job.status === "running"}<progress max="1" value={job.progress}></progress>{/if}
        {#if job.message}<div class="muted small">{job.message}</div>{/if}
      </div>
    {:else}
      <p class="muted">No tasks yet.</p>
    {/each}
  </section>
</div>

<style>
  .cols { display: grid; grid-template-columns: repeat(auto-fit, minmax(420px, 1fr)); gap: 20px; align-items: start; }
  .card { display: grid; gap: 12px; }
  .lib { padding: 8px 0; border-bottom: 1px solid var(--line); }
  .add { display: grid; gap: 10px; }
  dl { display: grid; grid-template-columns: max-content 1fr; gap: 8px 16px; margin: 0; align-items: center; }
  dt { color: var(--muted); }
  dd { margin: 0; word-break: break-word; }
  .job { padding: 8px 0; border-bottom: 1px solid var(--line); display: grid; gap: 4px; }
  progress { width: 100%; accent-color: var(--accent); }
</style>
