<script lang="ts">
import { Dialog, Portal } from '@skeletonlabs/skeleton-svelte';
import {
  ArrowLeft,
  ArrowLeftCircle,
  ArrowRight,
  ArrowRightCircle,
  Calendar,
  Globe,
  Heading,
  Info,
  MapPin,
  User,
  X,
} from 'lucide-svelte';
import Agent from '$lib/components/Agent.svelte';
import Markup from '$lib/components/Markup.svelte';
import Taxon from '$lib/components/Taxon.svelte';
import { closeOnBack } from '$lib/composables/closeOnBack.svelte';
import { invoke } from '$lib/tauri-api';
import type {
  Audiovisual,
  Comment as CommentType,
  Identification as IdentificationType,
  Multimedia,
  Occurrence,
} from '$lib/types/archive';
import { isSoundMedia } from '$lib/utils/media';
import Comment from './Comment.svelte';
import Identification from './Identification.svelte';
import MediaItem from './MediaItem.svelte';
import OccurrenceMap from './OccurrenceMap.svelte';
import PhotoViewer from './PhotoViewer.svelte';

interface Props {
  open: boolean;
  occurrenceId: string | number | null;
  coreIdColumn: string;
  onClose: () => void;
  onPrevious?: () => void;
  onNext?: () => void;
}

let {
  open = $bindable(false),
  occurrenceId,
  coreIdColumn,
  onClose,
  onPrevious,
  onNext,
}: Props = $props();

let occurrence = $state<Occurrence | null>(null);
let loading = $state(false);
let error = $state<string | null>(null);
let photoViewerOpen = $state(false);
let photoUrls = $state<string[]>([]);
let selectedPhotoIndex = $state(0);
let drawerContent: HTMLDivElement;
type ActivityItem =
  | { type: 'identification'; date: number; item: IdentificationType }
  | { type: 'comment'; date: number; item: CommentType };

const activity = $derived.by(() => {
  const items: ActivityItem[] = [];
  if (occurrence?.identifications) {
    for (const ident of occurrence.identifications) {
      const date = ident.dateIdentified ? Date.parse(ident.dateIdentified) : 0;
      items.push({ type: 'identification', date, item: ident });
    }
  }
  if (occurrence?.comments) {
    for (const comment of occurrence.comments) {
      const date = comment.created ? Date.parse(comment.created) : 0;
      items.push({ type: 'comment', date, item: comment });
    }
  }
  items.sort((a, b) => a.date - b.date);
  return items;
});
const displayLocality = $derived.by(() => {
  if (!occurrence) return;
  if (occurrence.verbatimLocality && occurrence.verbatimLocality.length > 0) {
    return occurrence.verbatimLocality;
  }
  if (occurrence.locality && occurrence.locality.length > 0) {
    return occurrence.locality;
  }
  if (occurrence.higherGeography && occurrence.higherGeography.length > 0) {
    return occurrence.higherGeography;
  }
  if (occurrence.locationRemarks && occurrence.locationRemarks.length > 0) {
    return occurrence.locationRemarks;
  }
});

// Load occurrence when occurrenceId changes
$effect(() => {
  if (occurrenceId && open) {
    loadOccurrence();
  }
});

// Pause other audio elements when one starts playing
$effect(() => {
  open;
  occurrenceId;
  if (!drawerContent) return;
  function pauseAll(e: Event) {
    for (const audio of drawerContent.querySelectorAll<HTMLAudioElement>(
      'audio',
    )) {
      if (audio !== e.target) {
        audio.pause();
      }
    }
  }
  drawerContent.addEventListener('play', pauseAll, true);
  return () => drawerContent.removeEventListener('play', pauseAll, true);
});

// Stop audio when drawer closes or switches occurrence
$effect(() => {
  // We want to pause audio when open or occurrenceId change, even if they're blank
  // eslint-disable-next-line @typescript-eslint/no-unused-expressions
  open;
  occurrenceId;
  if (drawerContent) {
    for (const audio of drawerContent.querySelectorAll<HTMLAudioElement>(
      'audio',
    )) {
      audio.pause();
    }
  }
});

closeOnBack(
  () => open,
  () => {
    open = false;
    onClose();
  },
);

async function loadOccurrence() {
  if (!occurrenceId) return;

  loading = true;
  error = null;

  try {
    const result = await invoke<Occurrence>('get_occurrence', {
      occurrenceId: String(occurrenceId),
    });
    occurrence = result;
  } catch (e) {
    error = e instanceof Error ? e.message : String(e);
    console.error('Error loading occurrence:', e);
  } finally {
    loading = false;
  }
}

function openPhotoViewer(photoUrl: string) {
  // Build array of all photo URLs from multimedia and audiovisual
  const allPhotos: string[] = [];

  // Add multimedia photos (exclude sounds)
  if (occurrence?.multimedia) {
    for (const media of occurrence.multimedia) {
      if (isSoundMedia(media)) continue;
      const url = getPhotoUrl(media);
      if (url) allPhotos.push(url);
    }
  }

  // Add audiovisual photos
  if (occurrence?.audiovisual) {
    for (const av of occurrence.audiovisual) {
      const url = getPhotoUrl(av);
      if (url) allPhotos.push(url);
    }
  }

  // Find index of clicked photo
  selectedPhotoIndex = allPhotos.indexOf(photoUrl);
  if (selectedPhotoIndex === -1) selectedPhotoIndex = 0;

  photoUrls = allPhotos;
  photoViewerOpen = true;
}

// Helper to get photo URL from multimedia or audiovisual
function getPhotoUrl(item: {
  identifier?: string | null;
  accessURI?: string | null;
}): string | null {
  return item.identifier || item.accessURI || null;
}

// Core fields to display in main view
const coreFields = {
  what: [
    'scientificName',
    'vernacularName',
    'taxonRank',
    'taxonomicStatus',
    'kingdom',
    'phylum',
    'class',
    'order',
    'superfamily',
    'family',
    'subfamily',
    'tribe',
    'subtribe',
    'genus',
    'subgenus',
    'infragenericEpithet',
    'specificEpithet',
    'infraspecificEpithet',
    'cultivarEpithet',
  ],
  where: [
    'decimalLatitude',
    'decimalLongitude',
    'coordinateUncertaintyInMeters',
    'locality',
    'verbatimLocality',
    'stateProvince',
    'country',
  ],
  when: ['eventDate', 'eventTime', 'year', 'month', 'day'],
  who: ['recordedBy', 'recordedById', 'identifiedBy', 'dateIdentified'],
};
</script>

<!-- Lets long names wrap between words, e.g. coordinateUncertainty / InMeters -->
{#snippet label(name: string)}
  {#each name.match(/[A-Z]*[^A-Z]+|[A-Z]+/g) ?? [] as word, i}{#if i > 0}<wbr />{/if}{word}{/each}
{/snippet}

<Dialog
  {open}
  closeOnInteractOutside={true}
  onOpenChange={(details) => { open = details.open; if (!details.open) onClose(); }}
>
  <Portal>
    <Dialog.Backdrop
      class="fixed inset-0 z-50 bg-black/50"
    />
    <Dialog.Positioner class="fixed inset-0 z-50 flex justify-end">
      <Dialog.Content
        class="h-dvh w-full md:w-[70%] bg-white dark:bg-gray-800 shadow-xl overflow-y-auto animate-slide-in-right"
        data-testid="occurrence-drawer"
        tabindex={0}
        onkeydown={(e) => {
          // Only handle arrow keys when PhotoViewer is not open
          if (photoViewerOpen) return;

          if (e.key === 'ArrowLeft' && onPrevious) {
            e.preventDefault();
            onPrevious();
          } else if (e.key === 'ArrowRight' && onNext) {
            e.preventDefault();
            onNext();
          }
        }}
      >
        <header class="sticky top-0 bg-white dark:bg-gray-800 p-safe-4 md:pl-6 md:pr-[max(1.5rem,var(--safe-right))] gap-2 flex items-center justify-between z-10">
          <div class="flex items-center gap-2 md:gap-4">
            {#if onPrevious}
              <button
                type="button"
                class="btn btn-sm preset-outlined-surface-300-700 shadow"
                onclick={onPrevious}
              >
                <ArrowLeft size={20} />
                <span class="max-md:sr-only">Prev</span>
              </button>
            {/if}
            {#if onNext}
              <button
                type="button"
                class="btn btn-sm preset-outlined-surface-300-700 shadow flex-row-reverse"
                onclick={onNext}
              >
                <ArrowRight size={20} />
                <span class="max-md:sr-only">Next</span>
              </button>
            {/if}
          </div>
          <div class="center max-md:truncate max-md:text-sm"><Markup text={`${coreIdColumn}: ${occurrenceId}`} /></div>
          <Dialog.CloseTrigger class="btn btn-sm">
            <X size={20} />
            <span class="max-md:sr-only">Close</span>
          </Dialog.CloseTrigger>
        </header>

        <!-- Content -->
        <div bind:this={drawerContent} class="break-words px-4 md:pl-6 md:pr-[max(1.5rem,var(--safe-right))] pb-[max(1.5rem,var(--safe-bottom))]">
          {#if loading}
            <div class="flex justify-center items-center h-64">
              <div class="text-gray-500 dark:text-gray-400">Loading...</div>
            </div>
          {:else if error}
            <div class="text-red-600 dark:text-red-400">Error: {error}</div>
          {:else if occurrence}
            <div class="mb-4">
              <h1 class="text-2xl font-bold mb-2">
                <Taxon item={occurrence} />
              </h1>
              <div class="flex max-md:flex-wrap text-gray-500 dark:text-gray-400 gap-4 max-md:gap-y-1">
                <Agent name={occurrence.recordedBy} id={occurrence.recordedByID} />
                <span class="flex flex-row items-center gap-1 text-nowrap">
                  <Calendar size={16} />
                  {occurrence.eventDate}
                </span>
                <span class="flex flex-row items-center gap-1 overflow-hidden">
                  <MapPin size={16} />
                  <span class="text-nowrap overflow-hidden overflow-ellipsis">
                    {displayLocality}
                  </span>
                </span>
              </div>
            </div>

            {#if occurrence.multimedia?.length || occurrence.audiovisual?.length}
              <section class="mb-8">
                <h2 class="text-xl font-bold mb-4">Media</h2>
                <div class="grid grid-cols-[repeat(auto-fit,minmax(min(200px,calc(50%-0.5rem)),0.5fr))] gap-4">
                  {#each occurrence.multimedia || [] as media}
                    {@const photoUrl = getPhotoUrl(media)}
                    {#if photoUrl}
                      {#if isSoundMedia(media)}
                        <div class="overflow-hidden rounded shadow-lg flex items-center self-center">
                          <MediaItem multimediaItem={media} alt={media.title || 'Sound'} />
                        </div>
                      {:else}
                        <button
                          type="button"
                          class="aspect-square overflow-hidden rounded shadow-lg hover:opacity-80 transition-opacity relative"
                          onclick={() => openPhotoViewer(photoUrl)}
                        >
                          <MediaItem multimediaItem={media} alt={media.title || 'Photo'} inatImageSize="large" />
                        </button>
                      {/if}
                    {/if}
                  {/each}
                  {#each occurrence.audiovisual || [] as av}
                    {@const photoUrl = getPhotoUrl(av)}
                    {#if photoUrl}
                      <button
                        type="button"
                        class="aspect-square overflow-hidden rounded shadow-lg hover:opacity-80 transition-opacity relative"
                        onclick={() => openPhotoViewer(photoUrl)}
                      >
                        <MediaItem audiovisualItem={av} alt={av.title || 'Photo'} inatImageSize="large" />
                      </button>
                    {/if}
                  {/each}
                </div>
              </section>
            {/if}

            <section class="mb-8">
              <h2 class="text-xl font-bold mb-4">What</h2>
              {#if occurrence.occurrenceRemarks}
                <div class="mb-4">
                  <dt class="text-sm text-gray-500 dark:text-gray-400">occurrenceRemarks</dt>
                  <dd class="font-medium"><Markup text={occurrence.occurrenceRemarks} /></dd>
                </div>
              {/if}
              <dl class="table">
                {#each coreFields.what as field}
                  {#if occurrence[field as keyof Occurrence]}
                    <div class="table-row ">
                      <dt class="table-cell table-auto text-sm text-gray-500 dark:text-gray-400">{field}</dt>
                      <dd class="table-cell w-full pb-2 ps-4 font-medium">{occurrence[field as keyof Occurrence]}</dd>
                    </div>
                  {/if}
                {/each}
              </dl>
            </section>

            <section class="mb-8">
              <h2 class="text-xl font-bold mb-4">Where</h2>
              {#if occurrence.decimalLatitude && occurrence.decimalLongitude}
                <div class="mb-4">
                  <OccurrenceMap
                    latitude={Number(occurrence.decimalLatitude)}
                    longitude={Number(occurrence.decimalLongitude)}
                    uncertainty={occurrence.coordinateUncertaintyInMeters
                      ? Number(occurrence.coordinateUncertaintyInMeters)
                      : undefined}
                  />
                </div>
              {/if}
              <dl class="grid grid-cols-2 md:grid-cols-3 gap-4">
                {#each coreFields.where as field}
                  {#if occurrence[field as keyof Occurrence]}
                    <div>
                      <dt class="text-sm text-gray-500 dark:text-gray-400">{@render label(field)}</dt>
                      <dd class="font-medium">{occurrence[field as keyof Occurrence]}</dd>
                    </div>
                  {/if}
                {/each}
              </dl>
            </section>

            <section class="mb-8">
              <h2 class="text-xl font-bold mb-4">When</h2>
              <dl class="grid grid-cols-2 gap-4">
                {#each coreFields.when as field}
                  {#if occurrence[field as keyof Occurrence]}
                    <div>
                      <dt class="text-sm text-gray-500 dark:text-gray-400">{@render label(field)}</dt>
                      <dd class="font-medium">{occurrence[field as keyof Occurrence]}</dd>
                    </div>
                  {/if}
                {/each}
              </dl>
            </section>

            <section class="mb-8">
              <h2 class="text-xl font-bold mb-4">Who</h2>
              <dl class="grid grid-cols-2 gap-4">
                {#each coreFields.who as field}
                  {#if occurrence[field as keyof Occurrence]}
                    <div>
                      <dt class="text-sm text-gray-500 dark:text-gray-400">{@render label(field)}</dt>
                      <dd class="font-medium">{occurrence[field as keyof Occurrence]}</dd>
                    </div>
                  {/if}
                {/each}
              </dl>
            </section>

            {#if activity.length > 0}
              <section>
                <h2 class="text-xl font-bold mb-4">Activity</h2>
                <div class="grid gap-2">
                  {#each activity as entry}
                    {#if entry.type === 'identification'}
                      <Identification identification={entry.item} />
                    {:else}
                      <Comment comment={entry.item} />
                    {/if}
                  {/each}
                </div>
              </section>
            {/if}

            <!-- All Fields (expandable) -->
            <details class="mt-8">
              <summary class="text-lg font-semibold cursor-pointer">All Fields</summary>
              <dl class="mt-4 grid grid-cols-2 gap-4">
                {#each Object.entries(occurrence) as [key, value]}
                  {#if value && !['multimedia', 'audiovisual', 'identifications', 'comments'].includes(key)}
                    <div>
                      <dt class="text-sm text-gray-500 dark:text-gray-400">{@render label(key)}</dt>
                      <dd class="font-medium text-sm"><Markup text={value.toString()} /></dd>
                    </div>
                  {/if}
                {/each}
              </dl>
            </details>
          {/if}
        </div>
      </Dialog.Content>
    </Dialog.Positioner>
  </Portal>
</Dialog>

<PhotoViewer
  bind:open={photoViewerOpen}
  photos={photoUrls}
  initialIndex={selectedPhotoIndex}
/>

<style>
  :global(.animate-slide-in-right) {
    animation: slide-in-right 0.3s ease-out;
  }

  @keyframes slide-in-right {
    from {
      transform: translateX(100%);
    }
    to {
      transform: translateX(0);
    }
  }
</style>
