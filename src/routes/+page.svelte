<script lang="ts">
import {
  Dialog,
  Menu,
  Popover,
  Portal,
  Progress,
  Tabs,
} from '@skeletonlabs/skeleton-svelte';
import { WebviewWindow } from '@tauri-apps/api/webviewWindow';
import {
  ArrowLeft,
  Combine,
  EllipsisVertical,
  FileDown,
  Grid3x3,
  Import,
  Map as MapIcon,
  Package,
  Sheet,
  SlidersHorizontal,
} from 'lucide-svelte';
import { onMount } from 'svelte';
import BottomControls from '$lib/components/BottomControls.svelte';
import Filters from '$lib/components/Filters.svelte';
import LogDrawer from '$lib/components/LogDrawer.svelte';
import ViewSwitcher from '$lib/components/ViewSwitcher.svelte';
import { closeOnBack } from '$lib/composables/closeOnBack.svelte';
import {
  currentArchive,
  exportArchive,
  exportCsv,
  exportKml,
  getCurrentWebview,
  getOpenedFile,
  listen,
  openArchive as openArchiveCommand,
  search,
  showOpenDialog,
  showSaveDialog,
} from '$lib/tauri-api';
import {
  ARCHIVE_FORMAT_NAMES,
  type ArchiveInfo,
  type Occurrence,
} from '$lib/types/archive';
import type { SearchParams } from '$lib/utils/filterCategories';
import { isMobile } from '$lib/utils/platform';
import {
  getColumnPreferences,
  getViewType,
  saveColumnPreferences,
  saveViewType,
} from '$lib/utils/viewPreferences';
import Cards from './Cards.svelte';
import Groups from './Groups.svelte';
import MapView from './Map.svelte';
import Metadata from './metadata/+page.svelte';
import OfflineBasemaps from './offline-basemaps/+page.svelte';
import Table from './Table.svelte';

const CHUNK_SIZE = 500;

let archive = $state<ArchiveInfo>();
// Map is not a reactive data structure in Svelte, so we use
// occurrenceCacheVersion to trigger reactivity when the cache is updated.
// We ignore the non_reactive_update warning because we're intentionally
// managing reactivity manually via occurrenceCacheVersion.
//
// svelte-ignore non_reactive_update
let occurrenceCache = new Map<number, Occurrence>();
let occurrenceCacheVersion = $state(0);
let loadingChunks = new Set<number>();
let scrollElement: Element | undefined = $state(undefined);
let searchParams = $state<SearchParams>({});
let filteredTotal = $state<number>(0);
let currentView = $state<'table' | 'cards' | 'map'>(getViewType());
let lastVisibleRange = $state({
  firstIndex: 0,
  lastIndex: 0,
  scrollOffsetIndex: 0,
});

// Use a simple object ref that persists across reactivity
// const scrollState = { targetIndex: 0, shouldScroll: false };
let scrollState = $state({ targetIndex: 0, shouldScroll: false });

// Tab state
let activeTab = $state<string>('occurrences');

let showLogDrawer = $state(false);

// Phones and tablets have no menu bar and only one window, so pages that get
// their own windows on desktop cover the main one instead
const mobile = isMobile();
type Overlay = 'metadata' | 'basemaps';
let overlay = $state<Overlay | null>(null);
closeOnBack(
  () => overlay !== null,
  () => {
    overlay = null;
  },
);

// Filters cover the page when there isn't room for a sidebar
let filtersOpen = $state(false);
closeOnBack(
  () => filtersOpen,
  () => {
    filtersOpen = false;
  },
);

// Map state preservation
let mapCenter = $state<[number, number]>([0, 0]);
let mapZoom = $state(2);

// Drawer state (lifted to persist across view switches)
let drawerState = $state<{
  open: boolean;
  selectedOccurrenceId: string | number | null;
  selectedOccurrenceIndex: number | null;
}>({
  open: false,
  selectedOccurrenceId: null,
  selectedOccurrenceIndex: null,
});

let isDragOver = $state(false);

let archiveLoadingStatus = $state<
  null | 'importing' | 'extracting' | 'creatingDatabase'
>(null);
const archiveLoadingProgress = $derived.by(() => {
  switch (archiveLoadingStatus) {
    case null:
      return 10;
    case 'importing':
      return 20;
    case 'extracting':
      return 40;
    case 'creatingDatabase':
      return 60;
    default:
      return 0;
  }
});
let archiveLoadingError = $state<string | null>(null);

// Column visibility state
let visibleColumns = $state<string[]>([]);

// Fields to fetch from backend (always includes core ID even if not visible)
const fetchedFields = $derived.by(() => {
  if (!archive || visibleColumns.length === 0) return visibleColumns;
  const coreIdColumn = archive.coreIdColumn;
  return [
    coreIdColumn,
    ...visibleColumns.filter((col) => col !== coreIdColumn),
  ];
});

// Initialize visible columns when archive loads
$effect(() => {
  if (archive) {
    const columns = getColumnPreferences(
      archive.name,
      archive.coreIdColumn,
      archive.availableColumns,
    );
    visibleColumns = columns;
  }
});

// Get VARCHAR fields for grouping (exclude DATE/numeric types)
const varcharFields = $derived(
  archive
    ? archive.availableColumns
        .filter((col) => {
          // Exclude known non-VARCHAR types
          const numericFields = [
            'decimalLatitude',
            'decimalLongitude',
            'coordinateUncertaintyInMeters',
          ];
          const dateFields = ['eventDate'];
          return !numericFields.includes(col) && !dateFields.includes(col);
        })
        .sort()
    : [],
);

// Handle column visibility changes
function handleVisibleColumnsChange(newColumns: string[]) {
  if (!archive) return;

  // Save preferences
  saveColumnPreferences(archive.name, newColumns);

  // Preserve scroll position
  scrollState.targetIndex = lastVisibleRange.firstIndex;
  scrollState.shouldScroll = true;

  // Update visible columns
  visibleColumns = newColumns;

  // Clear cache and reload
  occurrenceCache = new Map();
  loadingChunks = new Set();
  lastLoadedRange = { firstChunk: -1, lastChunk: -1 };
  occurrenceCacheVersion++;

  // Trigger reload of visible chunks
  const firstChunk = Math.floor(lastVisibleRange.firstIndex / CHUNK_SIZE);
  const lastChunk = Math.floor(lastVisibleRange.lastIndex / CHUNK_SIZE);
  for (let chunk = firstChunk; chunk <= lastChunk; chunk++) {
    loadChunk(chunk);
  }
}

// Load a chunk of results from the backend and add them to the cache
async function loadChunk(chunkIndex: number) {
  if (loadingChunks.has(chunkIndex)) {
    return;
  }

  const offset = chunkIndex * CHUNK_SIZE;

  // Don't load chunks beyond the filtered total
  if (offset >= filteredTotal) {
    return;
  }

  loadingChunks.add(chunkIndex);

  try {
    const searchResult = await search(
      CHUNK_SIZE,
      offset,
      searchParams,
      fetchedFields,
    );

    // Add results to cache
    searchResult.results.forEach((occurrence, i) => {
      occurrenceCache.set(offset + i, occurrence);
    });

    // Trigger reactivity by incrementing version counter
    occurrenceCacheVersion++;
  } catch (e) {
    console.error(`[+page.svelte] Error loading chunk ${chunkIndex}:`, e);
  } finally {
    loadingChunks.delete(chunkIndex);
  }
}

// Handler for when visible range changes in virtualizer
let lastLoadedRange = { firstChunk: -1, lastChunk: -1 };
function handleVisibleRangeChange({
  firstIndex,
  lastIndex,
  scrollOffsetIndex,
}: {
  firstIndex: number;
  lastIndex: number;
  scrollOffsetIndex: number | undefined;
}) {
  // Track the current visible range for view switching
  if (scrollOffsetIndex && scrollOffsetIndex > 0) {
    lastVisibleRange = { firstIndex, lastIndex, scrollOffsetIndex };
  }

  // Calculate which chunks we need
  const firstChunk = Math.floor(firstIndex / CHUNK_SIZE);
  const lastChunk = Math.floor(lastIndex / CHUNK_SIZE);

  // Skip if we're already loading this exact range. Performance will suffer
  // a lot for large archives without this
  if (
    firstChunk === lastLoadedRange.firstChunk &&
    lastChunk === lastLoadedRange.lastChunk
  ) {
    return;
  }

  lastLoadedRange = { firstChunk, lastChunk };

  for (let chunk = firstChunk; chunk <= lastChunk; chunk++) {
    loadChunk(chunk);
  }
}

function handleColumnHeaderClick(column: string) {
  if (!archive) return;

  // Toggle between ASC and DESC (no "clear" state since results are always sorted)
  let newDirection: 'ASC' | 'DESC' = 'ASC';

  if (searchParams.sort_by === column) {
    // Same column - toggle direction
    newDirection = searchParams.sort_direction === 'ASC' ? 'DESC' : 'ASC';
  }
  // Different column - start with ASC

  const params: SearchParams = {
    ...searchParams,
    sort_by: column,
    sort_direction: newDirection,
  };

  handleSearchChange(params);
}

async function handleSearchChange(params: SearchParams) {
  if (!scrollElement) return;
  if (!archive) return;

  // Update search params immediately so subsequent clicks see the new value
  searchParams = params;

  // Load first chunk with new params to get the filtered count
  try {
    const searchResult = await search(CHUNK_SIZE, 0, params, fetchedFields);

    // Now that we have the results, update the rest atomically
    filteredTotal = searchResult.total;

    // Clear cache
    occurrenceCache = new Map();
    loadingChunks = new Set();
    lastLoadedRange = { firstChunk: -1, lastChunk: -1 };

    // Add results to cache
    searchResult.results.forEach((occurrence, i) => {
      occurrenceCache.set(i, occurrence);
    });

    // Increment version to force re-render (don't reset to 0!)
    occurrenceCacheVersion++;

    // Scroll to top
    if (scrollElement) {
      scrollElement.scrollTop = 0;
    }
  } catch (e) {
    console.error('[+page.svelte] Error in handleSearchChange:', e);
  }
}

// Initialize filtered total and trigger initial search when archive loads.
// Window title is set from Rust (see open_archive / current_archive commands).
$effect(() => {
  if (archive) {
    filteredTotal = archive.coreCount;

    // Set default sort to Core ID
    searchParams = {
      sort_by: archive.coreIdColumn,
      sort_direction: 'ASC',
    };
  }
});

// Persist view preference to localStorage and capture scroll position for view switch
let previousView: 'table' | 'cards' | 'map' | null = null;
$effect(() => {
  saveViewType(currentView);
});

function onViewChange() {
  // When view changes, capture the scroll target
  if (previousView !== currentView && lastVisibleRange.scrollOffsetIndex > 0) {
    scrollState.targetIndex = lastVisibleRange.scrollOffsetIndex;
    scrollState.shouldScroll = true;
  }
  previousView = currentView;
}

function handleMapMove(center: [number, number], zoom: number) {
  mapCenter = center;
  mapZoom = zoom;
}

function clearArchiveData() {
  occurrenceCache = new Map();
  occurrenceCacheVersion = 0;
  loadingChunks = new Set();
  searchParams = {};
  lastLoadedRange = { firstChunk: -1, lastChunk: -1 };
  archiveLoadingStatus = 'importing';
  archiveLoadingError = null;
}

async function openArchiveFromPath(path: string) {
  clearArchiveData();

  try {
    archive = await openArchiveCommand(path as string);
    archiveLoadingStatus = null;

    if (scrollElement) {
      scrollElement.scrollTop = 0;
    }
  } catch (e) {
    archiveLoadingError = e instanceof Error ? e.message : String(e);
    archiveLoadingStatus = null;
    // Try to restore the previous archive if it still exists on disk
    try {
      archive = await currentArchive();
    } catch {
      archive = undefined;
    }
    console.error('[+page.svelte] Error opening archive:', e);
  }
}

async function openArchive() {
  const path = await showOpenDialog({
    filters: [
      { name: 'DarwinCore Archive or Data Package', extensions: ['zip'] },
    ],
    // On iOS, a single extension filter triggers the photo picker due to a bug
    // in Tauri's MIME type lookup. pickerMode: 'document' forces UIDocumentPickerViewController.
    // fileAccessMode: 'copy' copies the file into the app sandbox, avoiding
    // security-scoped URL handling.
    pickerMode: 'document',
    fileAccessMode: 'copy',
  });
  if (!path) return;
  await openArchiveFromPath(path as string);
}

async function handleExportCsv() {
  const path = await showSaveDialog({
    defaultPath: 'occurrences.csv',
    filters: [{ name: 'CSV', extensions: ['csv'] }],
  });
  if (!path) return;
  await exportCsv(searchParams, path as string);
}

async function handleExportKml() {
  const path = await showSaveDialog({
    defaultPath: 'occurrences.kml',
    filters: [{ name: 'KML', extensions: ['kml'] }],
  });
  if (!path) return;
  await exportKml(searchParams, path as string);
}

async function handleExportArchive() {
  if (!archive) return;
  const path = await showSaveDialog({
    defaultPath: 'occurrences.zip',
    filters: [
      { name: ARCHIVE_FORMAT_NAMES[archive.format], extensions: ['zip'] },
    ],
  });
  if (!path) return;
  await exportArchive(searchParams, path as string);
}

onMount(() => {
  currentArchive()
    .then((result) => {
      archive = result;
    })
    .catch((_e) => {
      // it's ok if there's no open archive
    });

  // Check if the app was launched via file association (Windows/Linux)
  getOpenedFile().then((path) => {
    if (path) openArchiveFromPath(path);
  });

  // Listen for menu events
  let unlistenMenu: (() => void) | undefined;
  listen('menu-open', openArchive).then((unlistenFn) => {
    unlistenMenu = unlistenFn;
  });

  let unlistenExportCsv: (() => void) | undefined;
  listen('menu-export-csv', handleExportCsv).then((fn) => {
    unlistenExportCsv = fn;
  });

  let unlistenExportKml: (() => void) | undefined;
  listen('menu-export-kml', handleExportKml).then((fn) => {
    unlistenExportKml = fn;
  });

  let unlistenExportArchive: (() => void) | undefined;
  listen('menu-export-archive', handleExportArchive).then((fn) => {
    unlistenExportArchive = fn;
  });

  let unlistenShowLogs: (() => void) | undefined;
  listen('menu-show-logs', () => {
    showLogDrawer = true;
  }).then((fn) => {
    unlistenShowLogs = fn;
  });

  // Listen for file association events (e.g. drop on Dock icon, "Open With")
  let unlistenFileOpen: (() => void) | undefined;
  listen<string>('file-open', (event) => {
    openArchiveFromPath(event.payload);
  }).then((unlistenFn) => {
    unlistenFileOpen = unlistenFn;
  });

  // Listen for archive open progress events
  type ProgressEvent =
    | { status: 'importing' }
    | { status: 'extracting' }
    | { status: 'creatingDatabase' }
    | { status: 'complete'; info: ArchiveInfo }
    | { status: 'error'; message: string };

  let unlistenProgress: (() => void) | undefined;
  listen<ProgressEvent>('archive-open-progress', (event) => {
    const progress = event.payload;

    // Clear existing data. When manually opening an archive we may have
    // already done this, but if the backend opens the archive for another
    // reason (e.g. after downloading one from iNat), we still want to
    // clear things out
    clearArchiveData();

    switch (progress.status) {
      case 'importing':
        archiveLoadingStatus = 'importing';
        archiveLoadingError = null;
        break;
      case 'extracting':
        archiveLoadingStatus = 'extracting';
        break;
      case 'creatingDatabase':
        archiveLoadingStatus = 'creatingDatabase';
        break;
      case 'complete':
        archiveLoadingStatus = null;
        archiveLoadingError = null;
        // Update archive info with the newly opened archive
        archive = progress.info;
        break;
      case 'error':
        archiveLoadingStatus = null;
        archiveLoadingError = progress.message;
        // Try to restore the previous archive if it still exists on disk
        currentArchive()
          .then((result) => {
            archive = result;
          })
          .catch(() => {
            archive = undefined;
          });
        console.error('[+page.svelte] Archive open error:', progress.message);
        break;
    }
  }).then((unlistenFn) => {
    unlistenProgress = unlistenFn;
  });

  // Listen for drag-and-drop events
  let unlistenDragDrop: (() => void) | undefined;
  getCurrentWebview()
    .onDragDropEvent((event) => {
      let zipPath: string | undefined;
      if (event.payload.type === 'enter' || event.payload.type === 'drop') {
        zipPath = event.payload.paths.find((p) =>
          p.toLowerCase().endsWith('.zip'),
        );
      }
      if (zipPath && event.payload.type === 'enter') {
        isDragOver = true;
      } else if (zipPath && event.payload.type === 'drop') {
        isDragOver = false;
        openArchiveFromPath(zipPath);
      } else if (event.payload.type === 'leave') {
        isDragOver = false;
      }
    })
    .then((unlistenFn) => {
      unlistenDragDrop = unlistenFn;
    });

  return () => {
    unlistenMenu?.();
    unlistenExportCsv?.();
    unlistenExportKml?.();
    unlistenExportArchive?.();
    unlistenShowLogs?.();
    unlistenFileOpen?.();
    unlistenProgress?.();
    unlistenDragDrop?.();
  };
});
</script>

{#if archiveLoadingStatus}
  <div
    class="w-full h-screen flex flex-col justify-center items-center p-4 text-center"
  >
    <div class="mb-4">
      <div class="text-xl mb-2">
        {#if archiveLoadingStatus === 'importing'}
          Importing archive...
        {:else if archiveLoadingStatus === 'extracting'}
          Extracting archive...
        {:else if archiveLoadingStatus === 'creatingDatabase'}
          Creating database...
        {/if}
      </div>
      <div class="text-sm text-gray-500">
        This may take a few moments for large archives
      </div>
    </div>
    <Progress value={archiveLoadingProgress} class="w-64">
      <Progress.Track>
        <Progress.Range />
      </Progress.Track>
    </Progress>

  </div>
{:else if archive}
  <div
    class="flex flex-row p-4 fixed w-full h-dvh max-md:p-2
      max-md:pt-[max(0.5rem,env(safe-area-inset-top))]
      max-md:pb-[max(0.5rem,env(safe-area-inset-bottom))]"
  >
    <!-- This covers narrow screens when it's open -->
    <aside
      class={[
        'flex flex-col md:relative md:pe-4 md:w-82',
        'max-md:fixed max-md:inset-0 max-md:z-40 max-md:bg-white max-md:dark:bg-surface-950',
        'max-md:p-4 max-md:pt-[max(1rem,env(safe-area-inset-top))]',
        'max-md:pb-[max(1rem,env(safe-area-inset-bottom))]',
        !filtersOpen && 'max-md:hidden',
      ]}
    >
      <div class="overflow-y-auto max-md:grow">
        <Filters
          onSearchChange={handleSearchChange}
          availableColumns={archive?.availableColumns ?? []}
          {searchParams}
        />
      </div>
      {#if filtersOpen}
        <button
          type="button"
          class="btn preset-filled md:hidden mt-2"
          onclick={() => (filtersOpen = false)}
        >
          Show {filteredTotal.toLocaleString()}
          {filteredTotal === 1 ? 'occurrence' : 'occurrences'}
        </button>
      {/if}
    </aside>
    <main class="overflow-hidden w-full relative flex flex-col">
      <Tabs
        value={activeTab}
        onValueChange={(details) => (activeTab = details.value)}
        class="flex h-full flex-col"
      >
        <div class="flex flex-row shrink-0">
        <button
          type="button"
          class="btn hover:preset-tonal md:hidden"
          aria-label="Filters"
          onclick={() => (filtersOpen = true)}
        >
          <SlidersHorizontal size={18} />
        </button>
        <Tabs.List class="border-b border-surface-200-800 md:px-4 mb-0 flex flex-row grow">
          <Tabs.Trigger value="occurrences" class="btn hover:preset-tonal grow">
            <Grid3x3 size={18} />
            Occurrences
          </Tabs.Trigger>
          <Tabs.Trigger value="groups" class="btn hover:preset-tonal grow">
            <Combine size={18} />
            Groups
          </Tabs.Trigger>
          <Tabs.Indicator class="bg-surface-950-50" />
        </Tabs.List>
        {#if mobile}
          <!-- These are in the menu bar on desktop -->
          <Menu
            onSelect={(details) => {
              if (details.value === 'open') openArchive();
              else overlay = details.value as Overlay;
            }}
          >
            <Menu.Trigger class="btn hover:preset-tonal" aria-label="More">
              <EllipsisVertical size={18} />
            </Menu.Trigger>
            <Portal>
              <Menu.Positioner>
                <Menu.Content>
                  <Menu.Item value="open">
                    <Menu.ItemText>Open Archive</Menu.ItemText>
                  </Menu.Item>
                  <Menu.Item value="metadata">
                    <Menu.ItemText>Archive Metadata</Menu.ItemText>
                  </Menu.Item>
                  <Menu.Item value="basemaps">
                    <Menu.ItemText>Offline Basemaps</Menu.ItemText>
                  </Menu.Item>
                </Menu.Content>
              </Menu.Positioner>
            </Portal>
          </Menu>
        {/if}
        </div>

        <Tabs.Content value="occurrences" class="flex overflow-hidden flex-col flex-1 min-h-0">
          <div class="h-full overflow-y-auto" bind:this={scrollElement} data-testid="occurrences-scroll-container">
            {#if currentView === 'table'}
              <Table
                {drawerState}
                {occurrenceCache}
                {occurrenceCacheVersion}
                count={filteredTotal}
                {scrollElement}
                onVisibleRangeChange={handleVisibleRangeChange}
                coreIdColumn={archive.coreIdColumn}
                archiveName={archive.name}
                availableColumns={archive.availableColumns}
                {visibleColumns}
                {scrollState}
                currentSortColumn={searchParams.sort_by}
                currentSortDirection={searchParams.sort_direction}
                onColumnHeaderClick={handleColumnHeaderClick}
                onVisibleColumnsChange={handleVisibleColumnsChange}
              />
            {:else if currentView === 'cards'}
              <Cards
                {drawerState}
                {occurrenceCache}
                {occurrenceCacheVersion}
                count={filteredTotal}
                {scrollElement}
                onVisibleRangeChange={handleVisibleRangeChange}
                coreIdColumn={archive.coreIdColumn}
                {scrollState}
              />
            {:else if currentView === 'map'}
              <MapView
                {drawerState}
                coreIdColumn={archive.coreIdColumn}
                params={searchParams}
                center={mapCenter}
                zoom={mapZoom}
                onMapMove={handleMapMove}
                onBoundsChange={(bounds) => {
                  if (bounds) {
                    const params = {
                      ...searchParams,
                      nelat: String(bounds.nelat),
                      nelng: String(bounds.nelng),
                      swlat: String(bounds.swlat),
                      swlng: String(bounds.swlng)
                    };
                    handleSearchChange(params);
                  } else {
                    const { nelat, nelng, swlat, swlng, ...rest} = searchParams;
                    handleSearchChange(rest);
                  }
                }}
              />
            {/if}
          </div>
          <BottomControls>
            <div class="w-1/4 max-md:grow max-md:text-sm">
              {#if filteredTotal < archive.coreCount}
                <strong>{filteredTotal}</strong> / {archive.coreCount}
                <span class="max-md:sr-only">occurrences</span>
              {/if}
            </div>
            <ViewSwitcher bind:view={currentView} {onViewChange} />
            {#if !mobile}
            <div class="w-1/4 flex justify-end">
              <Menu
                onSelect={details => {
                  switch (details.value) {
                  case 'kml':
                    handleExportKml();
                    break;
                  case 'archive':
                    handleExportArchive();
                    break;
                  default:
                    handleExportCsv();
                  }
                }}
              >
                <Menu.Trigger class="btn hover:preset-tonal">
                  <FileDown size={16} />
                  <span class="max-md:sr-only">Export</span>
                </Menu.Trigger>
                <Portal>
                  <Menu.Positioner>
                    <Menu.Content>
                      <Menu.Item value="csv">
                        <Menu.ItemText class="flex flex-row gap-1 items-center">
                          <Sheet size={16} />
                          CSV
                        </Menu.ItemText>
                      </Menu.Item>
                      <Menu.Item value="kml">
                        <Menu.ItemText class="flex flex-row gap-1 items-center">
                          <MapIcon size={16} />
                          KML
                        </Menu.ItemText>
                      </Menu.Item>
                      <Menu.Item value="archive" title={ARCHIVE_FORMAT_NAMES[archive.format]}>
                        <Menu.ItemText class="flex flex-row gap-1 items-center">
                          <Package size={16} />
                          {archive.format === 'dwca' ? 'DwC-A' : 'DwC-DP'}
                        </Menu.ItemText>
                      </Menu.Item>
                    </Menu.Content>
                  </Menu.Positioner>
                </Portal>
              </Menu>
            </div>
            {/if}
          </BottomControls>
        </Tabs.Content>

        <Tabs.Content value="groups" class="flex-1 overflow-auto">
          {#if activeTab === 'groups'}
            <Groups
              coreIdColumn={archive.coreIdColumn}
              {searchParams}
              {varcharFields}
              defaultSelectedField={
                archive?.availableColumns?.includes('scientificName') ? 'scientificName' : undefined}
              onCountClick={(fieldName: string, fieldValue: string | null) => {
                const params: SearchParams = {
                  ...searchParams,
                  [fieldName]: fieldValue ?? ''
                };
                handleSearchChange(params);
                activeTab = 'occurrences';
              }}
            />
          {/if}
        </Tabs.Content>
      </Tabs>
    </main>
  </div>
{:else}
  <div class="w-full h-screen flex flex-col justify-center items-center p-4 text-center">
    <p class="w-3/4 mb-5">Chuck is an application for viewing archives of biodiversity occurrences called DarwinCore Archives, and their successor, Darwin Core Data Packages. Open an existing archive to get started.</p>
    <div>
      <button
        type="button"
        class="btn preset-filled flex w-full"
        onclick={openArchive}
      >
        Open Archive
      </button>
      {#if mobile}
        <button
          type="button"
          class="btn preset-tonal mt-3 w-full"
          onclick={() => (overlay = 'basemaps')}
        >
          Offline Basemaps
        </button>
      {:else}
      <button
        type="button"
        class="btn preset-tonal mt-3"
        onclick={() => {
          new WebviewWindow('inat-download', {
            url: 'inat-download',
            width: 700,
            height: 800
          });
        }}
      >
        Download From iNaturalist
      </button>
      {/if}
    </div>
  </div>
{/if}

{#if overlay}
  <div
    class="fixed inset-0 z-40 bg-white dark:bg-surface-950 flex flex-col
      pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)]"
  >
    <button
      type="button"
      class="btn hover:preset-tonal self-start mx-2 mt-2"
      onclick={() => (overlay = null)}
    >
      <ArrowLeft size={18} />
      Back
    </button>
    <div class="grow overflow-y-auto">
      {#if overlay === 'metadata'}
        <Metadata />
      {:else}
        <OfflineBasemaps />
      {/if}
    </div>
  </div>
{/if}

{#if isDragOver}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center
      bg-surface-50/80 dark:bg-surface-900/80 pointer-events-none"
  >
    <div
      class="rounded-full w-[50vh] h-[50vh] flex flex-col justify-center items-center preset-filled-surface-500
        px-8 py-6 text-lg text-shadow-current dark:text-surface-300"
    >
      <div class="animate-bounce">
        <Import size={64} />
      </div>
      Drop archive to open
    </div>
  </div>
{/if}

<Dialog
  open={!!archiveLoadingError}
  onOpenChange={(details) => {
    if (!details.open) archiveLoadingError = null;
  }}
>
  <Portal>
    <Dialog.Backdrop class="fixed inset-0 z-50 bg-black/50" />
    <Dialog.Positioner class="fixed inset-0 z-50 flex items-center justify-center p-4">
      <Dialog.Content
        class="bg-surface-50 dark:bg-surface-900 rounded-lg p-6 max-w-md text-center shadow-xl"
      >
        <div class="text-xl mb-4 text-error-500">Error Opening Archive</div>
        <div class="text-sm mb-6">{archiveLoadingError}</div>
        <div class="flex gap-3 justify-center">
          <button
            type="button"
            class="btn preset-tonal"
            onclick={() => { archiveLoadingError = null; }}
          >
            Dismiss
          </button>
          <button
            type="button"
            class="btn preset-filled"
            onclick={() => {
              archiveLoadingError = null;
              openArchive();
            }}
          >
            Open Another Archive
          </button>
        </div>
      </Dialog.Content>
    </Dialog.Positioner>
  </Portal>
</Dialog>

<LogDrawer bind:open={showLogDrawer} />
