// Minimal hash router. Hash URLs work identically when the UI is served by the
// server and when it's bundled inside the desktop app.

import { flushSync } from "svelte";

export type Route =
  | { name: "home" }
  | { name: "library"; id: number }
  | { name: "show"; library: number; show: string }
  | { name: "album"; library: number; artist: string; album: string }
  | { name: "item"; id: number }
  | { name: "play"; id: number; from?: number | null }
  | { name: "search"; q: string }
  | { name: "settings" }
  | { name: "connect" };

function parse(hash: string): Route {
  const [path, query = ""] = hash.replace(/^#/, "").split("?");
  const parts = path.split("/").filter(Boolean).map(decodeURIComponent);
  const params = new URLSearchParams(query);
  switch (parts[0]) {
    case "library":
      return { name: "library", id: Number(parts[1]) };
    case "show":
      return { name: "show", library: Number(parts[1]), show: parts[2] ?? "" };
    case "album":
      return {
        name: "album",
        library: Number(parts[1]),
        artist: parts[2] ?? "",
        album: parts[3] ?? "",
      };
    case "item":
      return { name: "item", id: Number(parts[1]) };
    case "play":
      return {
        name: "play",
        id: Number(parts[1]),
        from: params.has("from") ? Number(params.get("from")) : null,
      };
    case "search":
      return { name: "search", q: params.get("q") ?? "" };
    case "settings":
      return { name: "settings" };
    case "connect":
      return { name: "connect" };
    default:
      return { name: "home" };
  }
}

export const router = $state({ route: parse(location.hash) as Route });

const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)");

// Shared-element transitions (like Astro's `transition:name`): opening a
// movie, show, album or book, its picture, title and year line move from the
// card to their place on its page, and back. They carry
// `data-morph="poster|title|meta"` and `data-morph-id` (see `morphKey`).
// The rest of the page crossfades quickly (app.css). A name may be used once
// per page, so only one element per part gets it.
const PARTS = ["poster", "title", "meta"];

/** What a page is about, for matching it with a card. */
export function morphKey(r: Route): string | null {
  switch (r.name) {
    case "item":
      return `item:${r.id}`;
    case "show":
      return `show:${r.library}:${r.show}`;
    case "album":
      return `album:${r.library}:${r.artist}\u001f${r.album}`;
    default:
      return null;
  }
}

/** The card last clicked, so the move starts from it when the same item is
 *  on a page twice (Continue and Recently added). */
let clicked: Element | null = null;
document.addEventListener(
  "click",
  (e) => (clicked = (e.target as Element | null)?.closest?.("[data-morph-card]") ?? null),
  true,
);

const selector = (part: string, key: string) =>
  `[data-morph="${part}"][data-morph-id="${CSS.escape(key)}"]`;

function mark(key: string, preferred: Element | null) {
  for (const part of PARTS) {
    const sel = selector(part, key);
    const el =
      (preferred?.isConnected && preferred.querySelector(sel)) || document.querySelector(sel);
    if (el instanceof HTMLElement) el.style.viewTransitionName = `morph-${part}`;
  }
}

function unmark() {
  document
    .querySelectorAll<HTMLElement>("[data-morph]")
    .forEach((el) => (el.style.viewTransitionName = ""));
}

/** Pages load their data after they appear and then show `[data-ready]`:
 *  wait (briefly) for it before the new state is captured. */
async function arrived(timeoutMs = 500) {
  const end = performance.now() + timeoutMs;
  // Timers, not animation frames: the browser pauses rendering (and with it
  // requestAnimationFrame) while a transition waits for its new state.
  while (!document.querySelector("[data-ready]") && performance.now() < end) {
    await new Promise((r) => setTimeout(r, 16));
  }
}

window.addEventListener("hashchange", () => {
  const next = parse(location.hash);
  // The item being opened, or the one being left.
  const key = morphKey(next) ?? morphKey(router.route);
  const animate =
    "startViewTransition" in document &&
    !reduceMotion.matches &&
    !(router.route.name === "search" && next.name === "search");
  if (!animate) {
    router.route = next;
    return;
  }
  unmark();
  if (key) mark(key, clicked);
  const t = document.startViewTransition(async () => {
    unmark();
    flushSync(() => (router.route = next));
    if (key) {
      await arrived();
      mark(key, null);
    }
  });
  t.finished.finally(unmark);
});

export function href(r: Route): string {
  switch (r.name) {
    case "home":
      return "#/";
    case "library":
      return `#/library/${r.id}`;
    case "show":
      return `#/show/${r.library}/${encodeURIComponent(r.show)}`;
    case "album":
      return `#/album/${r.library}/${encodeURIComponent(r.artist)}/${encodeURIComponent(r.album)}`;
    case "item":
      return `#/item/${r.id}`;
    case "play":
      return `#/play/${r.id}${r.from != null ? `?from=${r.from}` : ""}`;
    case "search":
      return `#/search?q=${encodeURIComponent(r.q)}`;
    case "settings":
      return "#/settings";
    case "connect":
      return "#/connect";
  }
}

/** `replace`: instead of the current page in the history (e.g. the next
 *  episode taking over the player), so Back skips it. */
export function go(r: Route, { replace = false } = {}) {
  if (replace) location.replace(href(r));
  else location.hash = href(r);
}
