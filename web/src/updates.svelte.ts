// Updates for the desktop app (Tauri updater, signed packages from
// releases.eptic.ro) and for the server (it checks daily; installing happens
// from any device on the local network). Nothing installs without a click.

import { api } from "./api/client";
import type { UpdateStatus } from "./api/gen/UpdateStatus";
import { isDesktop } from "./platform";

type AppPhase = "idle" | "checking" | "available" | "downloading" | "error";

export const updates = $state({
  app: {
    /** Version of this desktop app (null in the browser). */
    current: null as string | null,
    phase: "idle" as AppPhase,
    available: null as { version: string; notes?: string } | null,
    /** 0–1 while downloading, null if the size is unknown. */
    progress: null as number | null,
    error: "",
  },
  server: null as UpdateStatus | null,
  /** Loading the server's update status (`server` stays as it was meanwhile). */
  serverLoading: false,
  /** The last attempt to load it failed. */
  serverLoadFailed: false,
  serverInstalling: false,
  serverError: "",
});

// The pending update object from the plugin (holds a backend resource).
let pending: import("@tauri-apps/plugin-updater").Update | null = null;

export async function checkAppUpdate() {
  if (!isDesktop) return;
  const { getVersion } = await import("@tauri-apps/api/app");
  updates.app.current = await getVersion();
  updates.app.phase = "checking";
  updates.app.error = "";
  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    await pending?.close();
    pending = await check();
    updates.app.available = pending ? { version: pending.version, notes: pending.body } : null;
    updates.app.phase = pending ? "available" : "idle";
  } catch (e) {
    updates.app.phase = "error";
    updates.app.error = String(e);
  }
}

/** Download, install, restart into the new version. */
export async function installAppUpdate() {
  if (!pending) return;
  updates.app.phase = "downloading";
  let total = 0;
  let done = 0;
  try {
    await pending.downloadAndInstall((ev) => {
      if (ev.event === "Started") total = ev.data.contentLength ?? 0;
      if (ev.event === "Progress") {
        done += ev.data.chunkLength;
        updates.app.progress = total ? done / total : null;
      }
    });
    const { relaunch } = await import("@tauri-apps/plugin-process");
    await relaunch();
  } catch (e) {
    updates.app.phase = "error";
    updates.app.error = String(e);
  }
}

export async function refreshServerUpdate(checkNow = false) {
  updates.serverLoading = true;
  try {
    updates.server = checkNow ? await api.updateCheck() : await api.updateStatus();
    updates.serverLoadFailed = false;
  } catch {
    // A failed check keeps what we knew; only the first load leaves nothing.
    updates.serverLoadFailed = true;
  } finally {
    updates.serverLoading = false;
  }
}

/** Accepted from the local network only (the server says so otherwise). */
export async function installServerUpdate() {
  updates.serverInstalling = true;
  updates.serverError = "";
  try {
    await api.updateInstall();
  } catch (e) {
    updates.serverInstalling = false;
    updates.serverError = String(e).replace(/^Error: /, "");
  }
}

export const anyUpdate = () => !!updates.app.available || !!updates.server?.available;
