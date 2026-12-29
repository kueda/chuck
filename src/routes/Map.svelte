<script lang="ts">
import maplibregl from 'maplibre-gl';
import MapBoundingBoxControl from '$lib/components/MapBoundingBoxControl.svelte';
import MapLocationControl from '$lib/components/MapLocationControl.svelte';
import OccurrenceDrawer from '$lib/components/OccurrenceDrawer.svelte';
import { createDrawerHandlers, type DrawerState } from '$lib/utils/drawerState';
import 'maplibre-gl/dist/maplibre-gl.css';
import { onDestroy, onMount } from 'svelte';
import { buildMapStyle } from '$lib/mapStyle';
import { getTileUrlBase, invoke, listBasemaps } from '$lib/tauri-api';
import type { Occurrence } from '$lib/types/archive';
import type { SearchParams } from '$lib/utils/filterCategories';
import { isMobile } from '$lib/utils/platform';

interface Props {
  drawerState: DrawerState;
  coreIdColumn: string;
  params: SearchParams;
  center: [number, number];
  zoom: number;
  onMapMove: (center: [number, number], zoom: number) => void;
  onBoundsChange?: (
    bounds: {
      nelat: number;
      nelng: number;
      swlat: number;
      swlng: number;
    } | null,
  ) => void;
}

const {
  drawerState,
  coreIdColumn,
  params,
  center: initialCenter,
  zoom: initialZoom,
  onMapMove,
  onBoundsChange,
}: Props = $props();

// Map doesn't support prev/next navigation (no ordered list)
const drawerHandlers = $derived(
  createDrawerHandlers({
    state: drawerState,
    occurrenceCache: new Map(), // Not used for map
    coreIdColumn,
    count: 0,
    scrollToIndex: undefined, // No navigation
  }),
);

let mapContainer: HTMLDivElement;
let map = $state<maplibregl.Map | null>(null);
let zoom = $state(initialZoom);
let center: [number, number] = $state(initialCenter);
let hasBasemap = $state(false);

const currentBounds = $derived(
  params.nelat !== undefined &&
    params.nelng !== undefined &&
    params.swlat !== undefined &&
    params.swlng !== undefined
    ? {
        nelat: Number(params.nelat),
        nelng: Number(params.nelng),
        swlat: Number(params.swlat),
        swlng: Number(params.swlng),
      }
    : null,
);

$effect(() => {
  if (!params || !map) return;

  map.removeLayer('occurrence-points');
  map.removeSource('occurrences');
  const urlSearchParams = new URLSearchParams(Object.entries(params));
  const tileUrl = `${getTileUrlBase()}/{z}/{x}/{y}?${urlSearchParams.toString()}`;
  map?.addSource('occurrences', {
    type: 'vector',
    tiles: [tileUrl],
    minzoom: 0,
    maxzoom: 14,
  });
  map?.addLayer({
    id: 'occurrence-points',
    type: 'circle',
    source: 'occurrences',
    'source-layer': 'occurrences',
    paint: {
      'circle-radius': 3,
      'circle-color': '#3b82f6',
      'circle-stroke-color': '#ffffff',
      'circle-stroke-width': 1,
    },
  });
});

onMount(async () => {
  // Check if offline basemap is available
  try {
    const basemaps = await listBasemaps();
    hasBasemap = basemaps.length > 0;
  } catch {
    hasBasemap = false;
  }

  // Initialize MapLibre map
  map = new maplibregl.Map({
    container: mapContainer,
    style: buildMapStyle(hasBasemap),
    center: initialCenter,
    zoom: initialZoom,
    pitchWithRotate: false,
    dragRotate: false,
    touchPitch: false,
  });

  // Add navigation controls
  map.addControl(
    new maplibregl.NavigationControl({ showCompass: false }),
    'top-left',
  );

  // Wait for map to load before adding tile source
  map.on('load', () => {
    // Add vector tile source using Tauri custom protocol
    const urlSearchParams = new URLSearchParams(Object.entries(params));
    map?.addSource('occurrences', {
      type: 'vector',
      tiles: [`${getTileUrlBase()}/{z}/{x}/{y}?${urlSearchParams.toString()}`],
      minzoom: 0,
      maxzoom: 14,
    });

    // Add point layer
    map?.addLayer({
      id: 'occurrence-points',
      type: 'circle',
      source: 'occurrences',
      'source-layer': 'occurrences',
      paint: {
        'circle-radius': 3,
        'circle-color': '#3b82f6',
        'circle-stroke-color': '#ffffff',
        'circle-stroke-width': 1,
      },
    });

    // Handle marker clicks to open drawer
    map?.on('click', (e) => {
      // Points are smaller than fingertips
      const margin = isMobile() ? 12 : 0;
      const { x, y } = e.point;
      const features = map?.queryRenderedFeatures(
        [
          [x - margin, y - margin],
          [x + margin, y + margin],
        ],
        { layers: ['occurrence-points'] },
      );
      if (!features || features.length === 0) return;

      const feature = nearestFeature(features, e.point);
      const coreId = feature.properties?.core_id;

      if (coreId) {
        // Create temporary occurrence object for handler
        const occurrence = { [coreIdColumn]: coreId } as Occurrence;
        drawerHandlers.handleOccurrenceClick(occurrence, 0);
      }
    });

    // Change cursor on hover
    map?.on('mouseenter', 'occurrence-points', () => {
      if (map) map.getCanvas().style.cursor = 'pointer';
    });
    map?.on('mouseleave', 'occurrence-points', () => {
      if (map) map.getCanvas().style.cursor = '';
    });

    // Update zoom and center on move
    map?.on('move', () => {
      if (map) {
        zoom = map.getZoom();
        const c = map.getCenter();
        center = [c.lng, c.lat];
        onMapMove(center, zoom);
      }
    });
  });
});

function nearestFeature(
  features: maplibregl.MapGeoJSONFeature[],
  point: maplibregl.Point,
) {
  const distance = (feature: maplibregl.MapGeoJSONFeature) => {
    const { coordinates } = feature.geometry as GeoJSON.Point;
    return map?.project(coordinates as [number, number]).dist(point) ?? 0;
  };
  return features.reduce((nearest, feature) =>
    distance(feature) < distance(nearest) ? feature : nearest,
  );
}

function handleBoundsChange(bounds: {
  nelat: number;
  nelng: number;
  swlat: number;
  swlng: number;
}) {
  if (onBoundsChange) {
    onBoundsChange(bounds);
  }
}

function handleBoundsClear() {
  if (onBoundsChange) {
    onBoundsChange(null);
  }
}

onDestroy(() => {
  map?.remove();
});
</script>

<div class="map-wrapper">
  <div bind:this={mapContainer} class="map-container"></div>
  <div class="debug-info max-md:hidden">
    <div>Zoom: {zoom.toFixed(2)}</div>
    <div>Center: {center[0].toFixed(4)}, {center[1].toFixed(4)}</div>
  </div>

  {#if map}
    <div class="absolute top-4 right-4 z-10">
      <MapBoundingBoxControl
        {map}
        {currentBounds}
        onBoundsChange={handleBoundsChange}
        onClear={handleBoundsClear}
      />
      {#if isMobile()}
        <div class="mt-2 relative">
          <MapLocationControl {map} />
        </div>
      {/if}
    </div>
  {/if}
</div>

<OccurrenceDrawer
  bind:open={drawerState.open}
  occurrenceId={drawerState.selectedOccurrenceId}
  {coreIdColumn}
  onClose={drawerHandlers.handleClose}
/>

<style>
  .map-wrapper {
    width: 100%;
    height: 100%;
    position: relative;
  }

  .map-container {
    width: 100%;
    height: 100%;
  }

  .debug-info {
    position: absolute;
    bottom: 10px;
    left: 10px;
    background: rgba(255, 255, 255, 0.9);
    color: black;
    padding: 8px 12px;
    border-radius: 4px;
    font-family: monospace;
    font-size: 12px;
    pointer-events: none;
    z-index: 1000;
  }
</style>
