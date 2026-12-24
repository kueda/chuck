<script lang="ts">
import { LocateFixed } from 'lucide-svelte';
import maplibregl from 'maplibre-gl';
import { onDestroy } from 'svelte';
import { type DeviceLocation, watchLocation } from '$lib/tauri-api';

const { map }: { map: maplibregl.Map } = $props();

let watching = $state(false);
let location = $state<DeviceLocation | null>(null);
let errorMessage = $state('');
let dot: maplibregl.Marker | null = null;
let accuracyCircle: maplibregl.Marker | null = null;
let stopWatching: (() => void) | null = null;
let destroyed = false;

async function handleClick() {
  errorMessage = '';
  if (watching) {
    centerOnLocation();
    return;
  }
  watching = true;
  try {
    const stop = await watchLocation(handleLocation);
    if (destroyed) stop();
    else stopWatching = stop;
  } catch (e) {
    watching = false;
    errorMessage = e instanceof Error ? e.message : String(e);
  }
}

function handleLocation(newLocation: DeviceLocation) {
  if (destroyed) return;
  const isFirst = !location;
  location = newLocation;
  const { lng, lat } = newLocation;
  if (!dot || !accuracyCircle) {
    accuracyCircle = createMarker('maplibregl-user-location-accuracy-circle');
    dot = createMarker('maplibregl-user-location-dot');
    map.on('zoom', resizeAccuracyCircle);
  }
  accuracyCircle.setLngLat([lng, lat]).addTo(map);
  dot.setLngLat([lng, lat]).addTo(map);
  resizeAccuracyCircle();
  // Only the first time, so people can look at other parts of the map
  if (isFirst) centerOnLocation();
}

function createMarker(className: string) {
  const element = document.createElement('div');
  element.classList.add(className);
  // Occurrences under these should still be tappable
  element.style.pointerEvents = 'none';
  return new maplibregl.Marker({ element });
}

function resizeAccuracyCircle() {
  if (!location || !accuracyCircle) return;
  const { lng, lat, accuracy } = location;
  const center = new maplibregl.LngLat(lng, lat);
  const { x } = map.project(center);
  const { x: edge } = map.project(
    maplibregl.LngLatBounds.fromLngLat(center, accuracy).getNorthEast(),
  );
  const diameter = `${2 * Math.abs(edge - x)}px`;
  const { style } = accuracyCircle.getElement();
  style.width = diameter;
  style.height = diameter;
}

function centerOnLocation() {
  if (!location) return;
  const { lng, lat } = location;
  map.easeTo({ center: [lng, lat], zoom: Math.max(map.getZoom(), 13) });
}

onDestroy(() => {
  destroyed = true;
  stopWatching?.();
  map.off('zoom', resizeAccuracyCircle);
});
</script>

<button
  type="button"
  class="btn shadow-lg {watching
    ? 'preset-filled-surface-950-50'
    : 'preset-filled-surface-50-950'}"
  class:animate-pulse={watching && !location}
  onclick={handleClick}
  title="My location"
>
  <LocateFixed size={20} />
</button>

{#if errorMessage}
  <div
    role="alert"
    class="absolute right-0 top-full mt-2 w-64 p-3 rounded shadow-lg text-sm
      preset-filled-error-50-950"
  >
    {errorMessage}
  </div>
{/if}
