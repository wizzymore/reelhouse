import { api, events } from "./api/client";
import type { Job } from "./api/gen/Job";
import type { Library } from "./api/gen/Library";

export const live = $state({
  libraries: [] as Library[],
  jobs: [] as Job[],
  /** Bumped whenever library contents change; views re-fetch on it. */
  version: 0,
});

let stop: (() => void) | null = null;

export async function refreshLibraries() {
  live.libraries = await api.libraries();
}

export async function startLive() {
  stop?.();
  await Promise.all([
    refreshLibraries(),
    api.jobs().then((j) => {
      live.jobs = j;
    }),
  ]);
  stop = events((e) => {
    if (e.type === "job") {
      const i = live.jobs.findIndex((j) => j.id === e.job.id);
      if (i >= 0) live.jobs[i] = e.job;
      else live.jobs = [e.job, ...live.jobs].slice(0, 50);
    } else if (e.type === "library_changed") {
      live.version++;
      void refreshLibraries();
    }
  });
}

export const activeJobs = () =>
  live.jobs.filter((j) => j.status === "running" || j.status === "queued");
