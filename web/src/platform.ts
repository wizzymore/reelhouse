// The only place where the browser build and the desktop (Tauri + Chromium)
// build differ. Everything else in the UI is shared.

import type { DiscoveredServer } from "./api/gen/DiscoveredServer";
import type { ServerInfo } from "./api/gen/ServerInfo";

export const isDesktop = "__TAURI_INTERNALS__" in window;

export type SavedServer = { id: string; name: string; url: string };

const KEY = "reelhouse.server";

let baseUrl = "";

/** Base URL for API calls: same origin in the browser, the paired server on desktop. */
export function base(): string {
  return baseUrl;
}

export function savedServer(): SavedServer | null {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? "null");
  } catch {
    return null;
  }
}

export function useServer(s: SavedServer) {
  baseUrl = s.url.replace(/\/$/, "");
  localStorage.setItem(KEY, JSON.stringify(s));
}

export function forgetServer() {
  localStorage.removeItem(KEY);
  baseUrl = "";
}

/** Ask the desktop shell to find servers on the LAN (mDNS + UDP broadcast). */
export async function discover(timeoutMs = 2500): Promise<DiscoveredServer[]> {
  if (!isDesktop) return [];
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<DiscoveredServer[]>("discover_servers", { timeoutMs });
}

/** GET /api/info on a candidate URL; resolves to null if unreachable. */
export async function probe(url: string, timeoutMs = 1500): Promise<ServerInfo | null> {
  try {
    const res = await fetch(`${url.replace(/\/$/, "")}/api/info`, {
      signal: AbortSignal.timeout(timeoutMs),
    });
    return res.ok ? await res.json() : null;
  } catch {
    return null;
  }
}

/** First URL of a discovered server that actually answers. */
export async function reachableUrl(s: DiscoveredServer): Promise<string | null> {
  for (const url of s.urls) {
    const info = await probe(url);
    if (info?.id === s.id) return url;
  }
  return null;
}

/**
 * Decide which server to talk to at startup.
 * - Browser: the server that served this page.
 * - Desktop: the saved server if it still answers (even if its IP changed,
 *   since we re-discover it by id), otherwise null → show the connect screen.
 */
export async function connect(): Promise<"ready" | "needs-server"> {
  if (!isDesktop) {
    baseUrl = "";
    return "ready";
  }
  const saved = savedServer();
  if (!saved) return "needs-server";

  const info = await probe(saved.url);
  if (info?.id === saved.id) {
    useServer({ ...saved, name: info.name });
    return "ready";
  }
  for (const s of await discover()) {
    if (s.id !== saved.id) continue;
    const url = await reachableUrl(s);
    if (url) {
      useServer({ id: s.id, name: s.name, url });
      return "ready";
    }
  }
  return "needs-server";
}
