<script lang="ts">
  // A portrait (2:3) picture of a movie or episode: its poster (the show's
  // for an episode) once looked up, else a frame of the video that the
  // server cropped to 2:3 around its subject.
  import { portraitThumbUrl } from "../api/client";
  import type { MediaItem } from "../api/gen/MediaItem";
  import { posterUrl } from "../meta";

  let { item, loading }: { item: MediaItem; loading?: "lazy" | "eager" } = $props();
  const poster = $derived(posterUrl(item));
</script>

{#if poster}
  <img class="block size-full object-cover" src={poster} alt="" {loading} />
{:else if item.has_thumbnail}
  <img class="block size-full object-cover" src={portraitThumbUrl(item.id)} alt="" {loading} />
{:else}
  <div class="grid h-full place-content-center p-3 text-center text-lg font-semibold text-muted">{item.title}</div>
{/if}
