// The app's one TanStack Query cache. Components read it through queries
// (src/api/queries.ts); modules outside components (the music player, the
// server event stream, updates) use `queryClient` directly.
import { QueryClient } from "@tanstack/svelte-query";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // The server tells us when things change (src/live.ts), so data stays
      // fresh for a while instead of being fetched again on every visit.
      staleTime: 30_000,
      retry: 1,
      refetchOnWindowFocus: true,
    },
  },
});
