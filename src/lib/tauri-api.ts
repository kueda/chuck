/**
 * Wrapper for Tauri APIs that allows for mocking in tests.
 * In test mode, uses mocks from window.__MOCK_TAURI__.
 * In production, uses real Tauri APIs.
 */

import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import {
  type EventCallback,
  listen as tauriListen,
} from '@tauri-apps/api/event';
import { getCurrentWebview as tauriGetCurrentWebview } from '@tauri-apps/api/webview';
import { getCurrentWindow as tauriGetCurrentWindow } from '@tauri-apps/api/window';
import {
  type OpenDialogOptions,
  type SaveDialogOptions,
  open as tauriOpen,
  save as tauriSave,
} from '@tauri-apps/plugin-dialog';
import * as tauriGeolocation from '@tauri-apps/plugin-geolocation';
import type {
  ArchiveFormat,
  ArchiveInfo,
  SearchResult,
} from '$lib/types/archive';
import type { SearchParams } from '$lib/utils/filterCategories';

// Interface for mock Tauri object used in tests
interface MockTauri {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  showOpenDialog(
    options?: OpenDialogOptions,
  ): Promise<string | string[] | null>;
  showSaveDialog(
    options?: SaveDialogOptions,
  ): Promise<string | string[] | null>;
  getCurrentWindow(): ReturnType<typeof tauriGetCurrentWindow>;
  getCurrentWebview(): ReturnType<typeof tauriGetCurrentWebview>;
  listen<T>(event: string, handler: EventCallback<T>): Promise<() => void>;
  geolocation: Pick<
    typeof tauriGeolocation,
    'checkPermissions' | 'requestPermissions' | 'watchPosition' | 'clearWatch'
  >;
}

export interface DeviceLocation {
  lat: number;
  lng: number;
  /** In meters */
  accuracy: number;
}

export interface AggregationResult {
  count: number;
  photoUrl?: string | null;
  value: string | null;
}

// Check if we're in test mode with mocks available
const hasMocks = typeof window !== 'undefined' && '__MOCK_TAURI__' in window;

function getMockTauri(): MockTauri {
  return (window as unknown as { __MOCK_TAURI__: MockTauri }).__MOCK_TAURI__;
}

export async function invoke<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (hasMocks) {
    return getMockTauri().invoke(command, args);
  }
  return tauriInvoke<T>(command, args);
}

export async function showOpenDialog(
  options?: OpenDialogOptions,
): Promise<string | string[] | null> {
  if (hasMocks) {
    return getMockTauri().showOpenDialog(options);
  }
  return tauriOpen(options);
}

export async function showSaveDialog(
  options?: SaveDialogOptions,
): Promise<string | string[] | null> {
  if (hasMocks) {
    return getMockTauri().showSaveDialog(options);
  }
  return tauriSave(options);
}

export function getCurrentWindow() {
  if (hasMocks) {
    return getMockTauri().getCurrentWindow();
  }
  return tauriGetCurrentWindow();
}

export function getCurrentWebview() {
  if (hasMocks) {
    return getMockTauri().getCurrentWebview();
  }
  return tauriGetCurrentWebview();
}

export async function listen<T>(
  event: string,
  handler: EventCallback<T>,
): Promise<() => void> {
  if (hasMocks) {
    return getMockTauri().listen(event, handler);
  }
  return tauriListen(event, handler);
}

// Basemap types matching the Rust structs

export interface Bounds {
  minLon: number;
  minLat: number;
  maxLon: number;
  maxLat: number;
}

export interface BasemapInfo {
  id: string;
  name: string;
  maxZoom: number;
  bounds: Bounds | null;
  downloadDate: string;
  sourceUrl: string;
  fileSize: number;
}

export async function listBasemaps(): Promise<BasemapInfo[]> {
  return invoke<BasemapInfo[]>('list_basemaps');
}

export async function deleteBasemap(id: string): Promise<void> {
  return invoke('delete_basemap', { id });
}

export async function downloadRegionalBasemap(
  bounds: Bounds,
  maxZoom: number,
  name?: string,
): Promise<void> {
  return invoke('download_regional_basemap', {
    bounds,
    maxZoom,
    name,
  });
}

export async function reverseGeocode(
  lat: number,
  lon: number,
  zoom: number,
): Promise<string> {
  return invoke<string>('reverse_geocode', { lat, lon, zoom });
}

export async function estimateRegionalSize(
  bounds: Bounds,
  maxZoom: number,
): Promise<{ estimatedBytes: number }> {
  return invoke<{ estimatedBytes: number }>('estimate_regional_size', {
    bounds,
    maxZoom,
  });
}

/**
 * Get the base URL for the tiles custom protocol.
 * On Windows and Android, WebView requires http://tiles.localhost/ format.
 * On macOS/Linux/iOS, use tiles://localhost/ format.
 */
export function getTileUrlBase(): string {
  const ua =
    typeof navigator !== 'undefined' ? navigator.userAgent.toLowerCase() : '';
  const usesHttpScheme = ua.includes('windows') || ua.includes('android');
  return usesHttpScheme ? 'http://tiles.localhost' : 'tiles://localhost';
}

/**
 * Get the base URL for the basemap custom protocol.
 * Same pattern as getTileUrlBase but for the basemap:// scheme.
 */
export function getBasemapUrlBase(): string {
  const ua =
    typeof navigator !== 'undefined' ? navigator.userAgent.toLowerCase() : '';
  const usesHttpScheme = ua.includes('windows') || ua.includes('android');
  return usesHttpScheme ? 'http://basemap.localhost' : 'basemap://localhost';
}

export async function exportCsv(
  searchParams: SearchParams,
  path: string,
): Promise<void> {
  return invoke('export_csv', { searchParams, path });
}

export async function exportKml(
  searchParams: SearchParams,
  path: string,
): Promise<void> {
  return invoke('export_kml', { searchParams, path });
}

export async function exportArchive(
  searchParams: SearchParams,
  path: string,
): Promise<void> {
  return invoke('export_archive', { searchParams, path });
}

export async function exportGroupsCsv(
  searchParams: SearchParams,
  fieldName: string,
  path: string,
): Promise<void> {
  return invoke('export_groups_csv', { searchParams, fieldName, path });
}

export async function aggregateByField(
  selectedField: string,
  searchParams: SearchParams,
  limit: number,
) {
  return invoke<AggregationResult[]>('aggregate_by_field', {
    fieldName: selectedField,
    searchParams,
    limit,
  });
}

export interface ChuckArchiveInfo {
  format: ArchiveFormat;
  inat_query: string | null;
  extensions: string[];
  has_media: boolean;
  file_size_bytes: number;
  pub_date: string | null;
}

export async function readChuckArchiveInfo(
  path: string,
): Promise<ChuckArchiveInfo> {
  return invoke<ChuckArchiveInfo>('read_chuck_archive_info', { path });
}

export async function getUpdateObservationCount(path: string): Promise<number> {
  return invoke<number>('get_update_observation_count', { path });
}

export async function updateInatArchive(path: string): Promise<void> {
  return invoke('update_inat_archive', { path });
}

export interface MediaEstimate {
  photo_count: number;
  sound_count: number;
  sample_size: number;
}

export async function estimateMediaCount(
  urlParams: string,
): Promise<MediaEstimate> {
  return invoke<MediaEstimate>('estimate_media_count', {
    params: { url_params: urlParams },
  });
}

export interface AuthStatus {
  authenticated: boolean;
  username: string | null;
}

export async function getInatAuthStatus(): Promise<AuthStatus> {
  return invoke<AuthStatus>('inat_get_auth_status');
}

export async function inatAuthenticate(): Promise<AuthStatus> {
  return invoke<AuthStatus>('inat_authenticate');
}

export async function inatSignOut(): Promise<void> {
  return invoke('inat_sign_out');
}

export interface GenerateParams {
  output_path: string;
  taxon_id: number | null;
  place_id: number | null;
  user: string | null;
  d1: string | null;
  d2: string | null;
  created_d1: string | null;
  created_d2: string | null;
  url_params: string | null;
  fetch_media: boolean;
  extensions: string[];
  format: ArchiveFormat;
}

export async function generateInatArchive(
  params: GenerateParams,
): Promise<void> {
  return invoke('generate_inat_archive', { params });
}

export async function cancelInatArchive(): Promise<void> {
  return invoke('cancel_inat_archive');
}

export async function openArchive(path: string): Promise<ArchiveInfo> {
  return invoke<ArchiveInfo>('open_archive', { path });
}

export async function currentArchive(): Promise<ArchiveInfo> {
  return invoke<ArchiveInfo>('current_archive');
}

export async function getOpenedFile(): Promise<string | null> {
  return invoke<string | null>('get_opened_file');
}

export async function downloadBasemap(maxZoom: number): Promise<void> {
  return invoke('download_basemap', { maxZoom });
}

export async function cancelBasemapDownload(): Promise<void> {
  return invoke('cancel_basemap_download');
}

// Keep in sync w/ src-tauri/commands/inat_download.rs
export interface InatCountParams {
  taxon_id: number | null;
  place_id: number | null;
  user: string | null;
  d1: string | null;
  d2: string | null;
  created_d1: string | null;
  created_d2: string | null;
  url_params: string | null;
}

export async function getObservationCount(
  params: InatCountParams,
): Promise<number> {
  return invoke<number>('get_observation_count', { params });
}

export async function estimateMediaCountByParams(
  params: InatCountParams,
): Promise<MediaEstimate> {
  return invoke<MediaEstimate>('estimate_media_count', { params });
}

export async function parseInatUrl(
  url: string,
): Promise<{ effective_params: string }> {
  return invoke<{ effective_params: string }>('parse_inat_url', { url });
}

export async function search(
  limit: number,
  offset: number,
  searchParams: SearchParams,
  fields: string[],
): Promise<SearchResult> {
  return invoke<SearchResult>('search', {
    limit,
    offset,
    searchParams,
    fields,
  });
}

export interface XmlFile {
  filename: string;
  content: string;
}

export interface ArchiveMetadata {
  xml_files: XmlFile[];
  /** Contents of datapackage.json, if this is a Darwin Core Data Package */
  data_package: string | null;
}

export async function getArchiveMetadata(): Promise<ArchiveMetadata> {
  return invoke<ArchiveMetadata>('get_archive_metadata');
}

export async function saveTextFile(
  path: string,
  content: string,
): Promise<void> {
  return invoke('save_text_file', { path, content });
}

/**
 * Calls onChange whenever the phone moves, asking for permission first if
 * necessary. Returns a function that stops it. Only works on mobile.
 */
export async function watchLocation(
  onChange: (location: DeviceLocation) => void,
): Promise<() => void> {
  const geolocation = hasMocks ? getMockTauri().geolocation : tauriGeolocation;
  // Android lets people share only their approximate location, and would ask
  // them to reconsider every time if this requested permission again
  const isGranted = (status: tauriGeolocation.PermissionStatus) =>
    status.location === 'granted' || status.coarseLocation === 'granted';
  let granted: boolean;
  try {
    granted =
      isGranted(await geolocation.checkPermissions()) ||
      isGranted(await geolocation.requestPermissions(['location']));
  } catch (e) {
    // These reject if location is turned off for the whole phone
    console.error('[tauri-api] Failed to get location permission:', e);
    throw new Error('Location is turned off. You can turn it on in Settings.');
  }
  if (!granted) {
    throw new Error(
      "Chuck isn't allowed to use your location. You can change that in Settings.",
    );
  }
  const id = await geolocation.watchPosition(
    // On Android, timeout is actually the time between updates
    { enableHighAccuracy: true, timeout: 5000, maximumAge: 0 },
    (position, error) => {
      if (!position) {
        // Usually temporary, e.g. no GPS signal, so keep watching
        console.warn('[tauri-api] No location:', error);
        return;
      }
      const { latitude, longitude, accuracy } = position.coords;
      onChange({ lat: latitude, lng: longitude, accuracy });
    },
  );
  return () => {
    geolocation.clearWatch(id);
  };
}
