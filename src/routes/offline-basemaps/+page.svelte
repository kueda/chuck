<script lang="ts">
import { Popover, Portal, Progress } from '@skeletonlabs/skeleton-svelte';
import { Info, Trash2, ZoomIn } from 'lucide-svelte';
import maplibregl from 'maplibre-gl';
import { onMount } from 'svelte';
import { buildMapStyle } from '$lib/mapStyle';
import {
  type BasemapInfo,
  type Bounds,
  cancelBasemapDownload,
  deleteBasemap,
  downloadBasemap,
  downloadRegionalBasemap,
  estimateRegionalSize,
  listBasemaps,
  listen,
  reverseGeocode,
} from '$lib/tauri-api';

import 'maplibre-gl/dist/maplibre-gl.css';

function autoFocus(node: HTMLElement) {
  // focusVisible is supported in modern browsers but not yet in TS DOM types
  node.focus({ focusVisible: true } as FocusOptions);
}

type Phase =
  | 'idle'
  | 'connecting'
  | 'downloading'
  | 'finalizing'
  | 'complete'
  | 'error';

// Global download state
let selectedZoom = $state(6);
let phase = $state<Phase>('idle');
let tilesDownloaded = $state(0);
let tilesTotal = $state(0);
let bytesDownloaded = $state(0);
let errorMessage = $state('');
let downloadTarget = $state<'global' | 'regional' | null>(null);

// Basemap list
let basemaps = $state<BasemapInfo[]>([]);

// Regional download state
let regionalZoom = $state(15);
let estimatedSize = $state<number | null>(null);
let estimateTimer: ReturnType<typeof setTimeout> | null = null;
let regionName = $state('');
let geocoding = $state(false);
let geocodeTimer: ReturnType<typeof setTimeout> | null = null;

// Map state
let mapContainer = $state<HTMLDivElement>();
let map = $state<maplibregl.Map | null>(null);
const INITIAL_ZOOM = 2;
let zoom = $state(INITIAL_ZOOM);

const ZOOM_ESTIMATES: Record<number, string> = {
  3: '~2 MB',
  4: '~5 MB',
  5: '~17 MB',
  6: '~50 MB',
  7: '~120 MB',
  8: '~250 MB',
  9: '~600 MB',
  10: '~1.5 GB',
  11: '~3.5 GB',
  12: '~8 GB',
};

const REGIONAL_ZOOM_OPTIONS = [7, 8, 9, 10, 11, 12, 13, 14, 15];

const downloading = $derived(
  phase === 'connecting' || phase === 'downloading' || phase === 'finalizing',
);

const progressPercent = $derived.by(() => {
  if (tilesTotal > 0) {
    return (tilesDownloaded / tilesTotal) * 100;
  }
  return undefined;
});

const hasGlobal = $derived(basemaps.some((b) => b.id === 'global'));
const totalDiskUsage = $derived(
  basemaps.reduce((sum, b) => sum + b.fileSize, 0),
);

function formatBytes(bytes: number): string {
  if (bytes < 1_000) return `${bytes} bytes`;
  if (bytes < 1_000_000) return `${(bytes / 1_000).toFixed(0)} KB`;
  if (bytes < 1_000_000_000) {
    return `${(bytes / 1_000_000).toFixed(0)} MB`;
  }
  return `${(bytes / 1_000_000_000).toFixed(0)} GB`;
}

function formatBounds(bounds: Bounds): string {
  return (
    `${bounds.minLat.toFixed(1)}, ${bounds.minLon.toFixed(1)}` +
    ` to ${bounds.maxLat.toFixed(1)}, ${bounds.maxLon.toFixed(1)}`
  );
}

async function refreshBasemaps() {
  try {
    basemaps = await listBasemaps();
  } catch {
    basemaps = [];
  }
}

async function startGlobalDownload() {
  downloadTarget = 'global';
  phase = 'connecting';
  tilesDownloaded = 0;
  tilesTotal = 0;
  bytesDownloaded = 0;
  errorMessage = '';

  try {
    await downloadBasemap(selectedZoom);
    phase = 'complete';
    await refreshBasemaps();
  } catch (e) {
    if (String(e).includes('cancelled')) {
      phase = 'idle';
    } else {
      phase = 'error';
      errorMessage = String(e);
    }
  }
  downloadTarget = null;
}

async function startRegionalDownload() {
  if (!map) return;
  const mapBounds = map.getBounds();
  const bounds: Bounds = {
    minLon: mapBounds.getWest(),
    minLat: mapBounds.getSouth(),
    maxLon: mapBounds.getEast(),
    maxLat: mapBounds.getNorth(),
  };

  downloadTarget = 'regional';
  phase = 'connecting';
  tilesDownloaded = 0;
  tilesTotal = 0;
  bytesDownloaded = 0;
  errorMessage = '';

  try {
    await downloadRegionalBasemap(
      bounds,
      regionalZoom,
      regionName || undefined,
    );
    phase = 'complete';
    await refreshBasemaps();
    updateRegionalBoundsOverlay();
  } catch (e) {
    if (String(e).includes('cancelled')) {
      phase = 'idle';
    } else {
      phase = 'error';
      errorMessage = String(e);
    }
  }
  downloadTarget = null;
}

async function cancelDownload() {
  try {
    await cancelBasemapDownload();
  } catch {
    // ignore
  }
}

let confirmDeleteId = $state<string | null>(null);

async function handleDelete(id: string) {
  try {
    await deleteBasemap(id);
    await refreshBasemaps();
    updateRegionalBoundsOverlay();
  } catch (e) {
    errorMessage = String(e);
  } finally {
    confirmDeleteId = null;
  }
}

function updateTileEstimate() {
  if (estimateTimer) clearTimeout(estimateTimer);
  estimateTimer = setTimeout(async () => {
    if (!map) return;
    const mapBounds = map.getBounds();
    const bounds: Bounds = {
      minLon: mapBounds.getWest(),
      minLat: mapBounds.getSouth(),
      maxLon: mapBounds.getEast(),
      maxLat: mapBounds.getNorth(),
    };
    try {
      const result = await estimateRegionalSize(bounds, regionalZoom);
      estimatedSize = result.estimatedBytes;
    } catch {
      estimatedSize = null;
    }
  }, 300);
}

function updateRegionName() {
  if (geocodeTimer) clearTimeout(geocodeTimer);
  geocodeTimer = setTimeout(async () => {
    if (!map) return;
    geocoding = true;
    regionName = '';
    const center = map.getCenter();
    const z = Math.round(map.getZoom());
    try {
      regionName = await reverseGeocode(center.lat, center.lng, z);
    } catch {
      // Silently ignore — user can type a name manually
    } finally {
      geocoding = false;
    }
  }, 800);
}

function zoomToBounds(bounds: Bounds | null) {
  if (!map || !bounds) return;
  map.fitBounds(
    [
      [bounds.minLon, bounds.minLat],
      [bounds.maxLon, bounds.maxLat],
    ],
    { padding: 40, linear: true },
  );
}

function updateRegionalBoundsOverlay() {
  if (!map) return;
  if (!map.getSource('regional-bounds')) return;

  const features = basemaps
    .filter((b): b is BasemapInfo & { bounds: Bounds } => b.bounds !== null)
    .map((b) => ({
      type: 'Feature' as const,
      properties: { name: b.name },
      geometry: {
        type: 'Polygon' as const,
        coordinates: [
          [
            [b.bounds.minLon, b.bounds.minLat],
            [b.bounds.maxLon, b.bounds.minLat],
            [b.bounds.maxLon, b.bounds.maxLat],
            [b.bounds.minLon, b.bounds.maxLat],
            [b.bounds.minLon, b.bounds.minLat],
          ],
        ],
      },
    }));

  (map.getSource('regional-bounds') as maplibregl.GeoJSONSource).setData({
    type: 'FeatureCollection',
    features,
  });
}

function initMap() {
  if (!mapContainer) return;
  destroyMap();

  map = new maplibregl.Map({
    container: mapContainer,
    style: buildMapStyle(false),
    center: [0, 20],
    zoom: INITIAL_ZOOM,
    pitchWithRotate: false,
    dragRotate: false,
    touchPitch: false,
  });

  map.addControl(
    new maplibregl.NavigationControl({ showCompass: false }),
    'top-right',
  );

  map.on('load', () => {
    if (!map) return;

    map.addSource('regional-bounds', {
      type: 'geojson',
      data: { type: 'FeatureCollection', features: [] },
    });

    map.addLayer({
      id: 'regional-bounds-fill',
      type: 'fill',
      source: 'regional-bounds',
      paint: {
        'fill-color': '#3b82f6',
        'fill-opacity': 0.15,
      },
    });

    map.addLayer({
      id: 'regional-bounds-outline',
      type: 'line',
      source: 'regional-bounds',
      paint: {
        'line-color': '#3b82f6',
        'line-width': 2,
      },
    });

    updateRegionalBoundsOverlay();
    updateTileEstimate();
    updateRegionName();
  });

  map.on('moveend', () => {
    updateTileEstimate();
    updateRegionName();
    if (map) zoom = map.getZoom();
  });
}

function destroyMap() {
  if (map) {
    map.remove();
    map = null;
  }
}

// Re-estimate when zoom changes
$effect(() => {
  // Trigger on regionalZoom change
  void regionalZoom;
  if (map) updateTileEstimate();
});

onMount(() => {
  refreshBasemaps();
  initMap();

  const unlistenPromise = listen<{
    tilesDownloaded: number;
    tilesTotal: number;
    bytesDownloaded: number;
    phase: string;
  }>('basemap-download-progress', (event) => {
    const p = event.payload;
    tilesDownloaded = p.tilesDownloaded;
    tilesTotal = p.tilesTotal;
    bytesDownloaded = p.bytesDownloaded;
    if (
      p.phase === 'connecting' ||
      p.phase === 'downloading' ||
      p.phase === 'finalizing' ||
      p.phase === 'complete'
    ) {
      phase = p.phase as Phase;
    }
  });

  return () => {
    destroyMap();
    unlistenPromise.then((fn) => fn());
    if (estimateTimer) clearTimeout(estimateTimer);
    if (geocodeTimer) clearTimeout(geocodeTimer);
  };
});
</script>

<div class="p-6 max-md:p-4 mx-auto">
  <header class="flex flex-row max-md:flex-col justify-between items-center max-md:items-start mb-4">
    <h1 class="h3">Offline Basemaps</h1>
    <span class="text-gray-500">
      Maps courtesy of
      <a target="_blank" href="https://protomaps.com">Protomaps</a> and
      <a target="_blank" href="https://openstreetmap.org/copyright">OpenStreetMap</a>
    </span>
  </header>

  <div class="flex flex-row max-md:flex-col gap-8 max-md:gap-4">
    <aside class="w-[300px] max-md:w-full">
      <!-- Downloaded basemaps list -->
      {#if basemaps.length == 0}
        <p class="p-2 text-center text-gray-500">
          No basemaps downloaded
        </p>
      {:else}
        <div class="mb-6">
          <h3 class="text-sm font-medium mb-2">
            Downloaded basemaps
          </h3>
          <div class="space-y-2">
            {#each basemaps as bm}
              <div
                class="card flex flex-col p-2
                  bg-surface-100 dark:bg-surface-900
                  rounded text-sm gap-2"
              >
                <div class="font-medium">{bm.name}</div>
                <div class="flex flex-row gap-2">
                  <div class="flex-1">
                    <div class="text-surface-500">
                      Zoom 0&ndash;{bm.maxZoom}
                      ({formatBytes(bm.fileSize)})
                    </div>
                  </div>
                  <div class="flex items-end">
                    {#if bm.bounds}
                      <button
                        type="button"
                        class="btn btn-sm preset-filled-surface-500 ml-2
                          flex-shrink-0"
                        onclick={() => zoomToBounds(bm.bounds)}
                        title="Zoom to region"
                      >
                        <ZoomIn size={14} />
                      </button>
                    {/if}
                    <button
                      type="button"
                      class="btn btn-sm preset-filled-surface-200-800 ml-2
                        flex-shrink-0"
                      onclick={() => (confirmDeleteId = bm.id)}
                      title="Delete"
                    >
                      <Trash2 size={14} />
                    </button>
                  </div>
                </div>
              </div>
            {/each}
          </div>
          <div class="text-xs text-surface-500 mt-2 text-right">
            Total: {formatBytes(totalDiskUsage)}
          </div>
        </div>
      {/if}
    </aside>

    <main class="flex-2">
      <!-- Global basemap section -->
      <div
        class={{
          "mb-6": true,
          "hidden": hasGlobal,
          "card p-4 shadow-md border-1 border-surface-500 rounded": true
        }}
      >
        <h3 class="text-sm font-medium mb-2">
          Global basemap
        </h3>
        <p class="text-xs text-surface-500 mb-2">
          Overview map for the entire planet. Higher zooms provide more detail.
        </p>
        <div class="flex items-end gap-2">
          <label class="flex-1">
            <span class="text-xs">Max zoom</span>
            <select
              class="select mt-1 w-full"
              bind:value={selectedZoom}
            >
              {#each Object.entries(ZOOM_ESTIMATES) as [zoom, size]}
                <option value={Number(zoom)}>
                  Zoom {zoom} &mdash; {size}
                </option>
              {/each}
            </select>
          </label>
          <button
            type="button"
            class="btn preset-filled"
            onclick={startGlobalDownload}
          >
            {hasGlobal ? 'Re-download' : 'Download'}
          </button>
        </div>
      </div>

      <!-- Regional basemap section -->
      <div>
        <h3 class="text-sm font-medium mb-2">
          Regional basemap
        </h3>
        <p class="text-xs text-surface-500 mb-2">
          Pan and zoom the map to the area you want, then
          download the detailed map for that area. Higher zooms provide more detail.
        </p>

        <!-- Embedded map -->
        <div
          bind:this={mapContainer}
          class="w-full h-[300px] rounded border mb-3"
        ></div>

        <label class="block mb-3">
          <span class="text-xs">Region name</span>
          <input
            type="text"
            class="input mt-1 w-full"
            bind:value={regionName}
            disabled={geocoding}
            placeholder={geocoding ? 'Loading...' : 'e.g. San Francisco'}
          />
        </label>

        <div class="flex items-end gap-2 justify-between">
          <div class="flex flex-col">
            <label for="zoom-select" class="text-xs">Max zoom (Map: {Math.round(zoom)})</label>
            <div class="flex flex-row items-center gap-2">
              <select
                id="zoom-select"
                class="select mt-1"
                bind:value={regionalZoom}
              >
                {#each REGIONAL_ZOOM_OPTIONS as zoom}
                  <option value={zoom}>Zoom {zoom}</option>
                {/each}
              </select>
              <div class="flex-1 text-xs text-surface-500 flex items-center gap-1 flex-nowrap text-nowrap">
                {#if estimatedSize !== null}
                  <span>~{formatBytes(estimatedSize)}</span>
                  <Popover>
                    <Popover.Trigger class="leading-0 pb-[1px]">
                      <button type="button" class="text-surface-400 hover:text-surface-600">
                        <Info size={14} />
                      </button>
                    </Popover.Trigger>
                    <Portal>
                      <Popover.Positioner class="z-20!">
                        <Popover.Content
                          class="card p-3 bg-surface-100-900 shadow-lg text-xs max-w-48"
                        >
                          Size estimates vary depending on feature density in the map area, e.g. if the map is a mix of urban and rural areas, the estimate may be off.
                          <Popover.Arrow class="[--arrow-size:--spacing(2)] [--arrow-background:var(--color-surface-100-900)]">
                            <Popover.ArrowTip />
                          </Popover.Arrow>
                        </Popover.Content>
                      </Popover.Positioner>
                    </Portal>
                  </Popover>
                {/if}
              </div>
            </div>
          </div>
          <button
            type="button"
            class="btn preset-filled flex-none"
            onclick={startRegionalDownload}
            disabled={!map}
          >
            Download this area
          </button>
        </div>
      </div>
    </main>
  </div>
</div>

{#if confirmDeleteId}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="fixed inset-0 bg-black/50 flex items-center
      justify-center z-50"
    onkeydown={(e) => { if (e.key === 'Escape') confirmDeleteId = null; }}
  >
    <div
      class="bg-surface-50 dark:bg-surface-900 rounded-lg
        p-6 max-w-sm w-full mx-4 shadow-xl"
    >
      <p class="text-sm mb-4">
        Are you sure you want to delete this basemap?
      </p>
      <div class="flex gap-2 justify-end">
        <button
          type="button"
          class="btn preset-tonal"
          onclick={() => (confirmDeleteId = null)}
          use:autoFocus
        >
          Cancel
        </button>
        <button
          type="button"
          class="btn preset-filled-error-500"
          onclick={() => handleDelete(confirmDeleteId!)}
        >
          Delete
        </button>
      </div>
    </div>
  </div>
{/if}

{#if downloading || phase === 'error'}
  <div
    class="fixed inset-0 bg-black/50 flex items-center
      justify-center z-50"
  >
    <div
      class="bg-surface-50 dark:bg-surface-900 rounded-lg
        p-6 max-w-md w-full mx-4 shadow-xl"
    >
      {#if downloading}
        <div class="text-sm mb-1 font-medium">
          {downloadTarget === 'regional'
            ? 'Regional download'
            : 'Global download'}
        </div>
        <div class="text-sm mb-3">
          {#if phase === 'connecting'}
            Connecting to Protomaps...
          {:else if phase === 'downloading'}
            Downloading tiles...
            {tilesDownloaded.toLocaleString()}/{tilesTotal.toLocaleString()}
            ({formatBytes(bytesDownloaded)})
          {:else if phase === 'finalizing'}
            Finalizing basemap file...
          {/if}
        </div>
        <Progress
          value={phase === 'downloading'
            ? (progressPercent === 0 ? null : progressPercent)
            : undefined}
          class="w-full mb-4"
        >
          <Progress.Track>
            <Progress.Range />
          </Progress.Track>
        </Progress>
        <button
          type="button"
          class="btn preset-tonal w-full"
          onclick={cancelDownload}
        >
          Cancel
        </button>
      {:else}
        <div
          class="mb-4 p-3 bg-error-100 dark:bg-error-900
            rounded"
        >
          <p class="text-sm text-error-700 dark:text-error-300">
            {errorMessage}
          </p>
        </div>
        <button
          type="button"
          class="btn preset-filled w-full"
          onclick={() => {
            phase = 'idle';
          }}
        >
          Dismiss
        </button>
      {/if}
    </div>
  </div>
{/if}
