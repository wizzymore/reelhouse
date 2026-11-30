// The server's event stream, applied to the query cache: job updates go
// straight into the jobs list, a changed library refreshes what shows its
// contents. Views just read their queries.
import { events } from "./api/client";
import type { Job } from "./api/gen/Job";
import { keys, queries } from "./api/queries";
import { queryClient } from "./query";

let stop: (() => void) | null = null;

/** Load libraries and jobs, then follow the server's events. */
export async function startLive() {
  stop?.();
  await Promise.all([
    queryClient.fetchQuery(queries.libraries()),
    queryClient.fetchQuery({ ...queries.jobs(), staleTime: 0 }),
  ]);
  stop = events(
    (e) => {
      if (e.type === "job") {
        const job = e.job;
        queryClient.setQueryData<Job[]>(keys.jobs, (jobs = []) => {
          const i = jobs.findIndex((j) => j.id === job.id);
          return i >= 0
            ? jobs.map((j) => (j.id === job.id ? job : j))
            : [job, ...jobs].slice(0, 50);
        });
        // A finished optimize job changes the item (its optimized copy).
        if (job.item_id != null && job.status === "done")
          void queryClient.invalidateQueries({ queryKey: keys.item(job.item_id) });
      } else if (e.type === "library_changed") {
        for (const queryKey of [
          keys.libraries,
          keys.home,
          keys.libraryItems(e.library_id),
          keys.allItems,
          keys.allSearches,
        ])
          void queryClient.invalidateQueries({ queryKey });
      }
    },
    // Events may have been missed while disconnected: refresh everything.
    () => void queryClient.invalidateQueries(),
  );
}

export const isActive = (j: Job) => j.status === "running" || j.status === "queued";
