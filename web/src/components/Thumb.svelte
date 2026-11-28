<script lang="ts">
  // A video's thumbnail. HDR videos also offer their HDR thumbnail (AVIF) to
  // HDR screens; everything else gets the JPEG (SDR, converted from HDR for
  // HDR videos). The server answers the HDR URL with the JPEG while it has no
  // AVIF, so asking is always safe.
  import type { MediaItem } from "../api/gen/MediaItem";
  import { hdrThumbUrl, thumbUrl } from "../api/client";

  let { item, class: cls = "", loading }: { item: MediaItem; class?: string; loading?: "lazy" | "eager" } = $props();
  const hdr = $derived(!!item.info?.video?.hdr);
</script>

<picture class="contents">
  {#if hdr}
    <source type="image/avif" media="(dynamic-range: high)" srcset={hdrThumbUrl(item.id)} />
  {/if}
  <img class={cls} src={thumbUrl(item.id)} alt="" {loading} />
</picture>
