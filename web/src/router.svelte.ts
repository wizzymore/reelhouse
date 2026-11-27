// Minimal hash router. Hash URLs work identically when the UI is served by the
// server and when it's bundled inside the desktop app.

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

window.addEventListener("hashchange", () => {
  router.route = parse(location.hash);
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

export function go(r: Route) {
  location.hash = href(r);
}
