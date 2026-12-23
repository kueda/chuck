/**
 * Mock data fixtures for testing.
 * Types are imported from the main application code.
 */

import type {
  ArchiveInfo,
  Occurrence,
  SearchResult,
} from '../../src/lib/types/archive';

export const mockArchive: ArchiveInfo = {
  name: 'Test Darwin Core Archive',
  format: 'dwca',
  coreCount: 1000,
  coreIdColumn: 'occurrenceID',
  availableColumns: [
    'occurrenceID',
    'scientificName',
    'decimalLatitude',
    'decimalLongitude',
    'eventDate',
    'eventTime',
  ],
};

export const mockOccurrences: Occurrence[] = [
  {
    occurrenceID: 'TEST-001',
    scientificName: 'Quercus lobata',
    decimalLatitude: 37.7749,
    decimalLongitude: -122.4194,
    eventDate: '2024-01-15',
    eventTime: '10:30:00',
    recordedBy: 'Jane Smith',
    basisOfRecord: 'HumanObservation',
  },
  {
    occurrenceID: 'TEST-002',
    scientificName: 'Sequoia sempervirens',
    decimalLatitude: 37.8044,
    decimalLongitude: -122.2712,
    eventDate: '2024-01-16',
    eventTime: '14:20:00',
    recordedBy: 'John Doe',
    basisOfRecord: 'HumanObservation',
  },
  {
    occurrenceID: 'TEST-003',
    scientificName: 'Pinus ponderosa',
    decimalLatitude: 38.5816,
    decimalLongitude: -121.4944,
    eventDate: '2024-01-17',
    eventTime: '09:15:00',
    recordedBy: 'Jane Smith',
    basisOfRecord: 'HumanObservation',
  },
  {
    occurrenceID: 'TEST-004',
    scientificName: 'Quercus agrifolia',
    decimalLatitude: 34.0522,
    decimalLongitude: -118.2437,
    eventDate: '2024-01-18',
    eventTime: '11:45:00',
    recordedBy: 'Bob Johnson',
    basisOfRecord: 'HumanObservation',
  },
  {
    occurrenceID: 'TEST-005',
    scientificName: 'Sequoia sempervirens',
    decimalLatitude: 40.8021,
    decimalLongitude: -124.1637,
    eventDate: '2024-01-19',
    eventTime: '13:30:00',
    recordedBy: 'Alice Williams',
    basisOfRecord: 'HumanObservation',
  },
];

// Generate additional mock occurrences to simulate a larger dataset
function generateMockOccurrences(count: number): Occurrence[] {
  const species = [
    'Quercus lobata',
    'Sequoia sempervirens',
    'Pinus ponderosa',
    'Quercus agrifolia',
    'Arctostaphylos manzanita',
    'Arbutus menziesii',
    'Chrysolepis chrysophylla',
    'Juniperus californica',
    'Heteromeles arbutifolia',
    'Baccharis pilularis',
    'Fraxinus dipetala',
    'Umbellularia californica',
  ];
  const observers = [
    'Mary Bowerman',
    'John Thomas Howell',
    'Alice Eastwood',
    'Helen Sharsmith',
    'Sara Plummer Lemmon',
  ];

  const occurrences: Occurrence[] = [...mockOccurrences];

  for (let i = mockOccurrences.length; i < count - 1; i++) {
    occurrences.push({
      occurrenceID: `TEST-${String(i + 1).padStart(3, '0')}`,
      scientificName: species[i % species.length],
      decimalLatitude: 34 + Math.random() * 8,
      decimalLongitude: -124 + Math.random() * 6,
      eventDate: `2024-01-${String((i % 28) + 1).padStart(2, '0')}`,
      eventTime: `${String(Math.floor(Math.random() * 24)).padStart(2, '0')}:${String(
        Math.floor(Math.random() * 60),
      ).padStart(2, '0')}:00`,
      recordedBy: observers[i % observers.length],
      basisOfRecord: 'HumanObservation',
    });
  }

  // Add an occurrence of a unique species to test certain filter conditions
  occurrences.push({
    occurrenceID: `TEST-${count.toString().padStart(3, '0')}`,
    scientificName: 'Allium unifolium',
    decimalLatitude: 34 + Math.random() * 8,
    decimalLongitude: -124 + Math.random() * 6,
    eventDate: `2024-01-${String((count % 28) + 1).padStart(2, '0')}`,
    eventTime: `${String(Math.floor(Math.random() * 24)).padStart(2, '0')}:${String(
      Math.floor(Math.random() * 60),
    ).padStart(2, '0')}:00`,
    recordedBy: 'Eunice Singleton',
    basisOfRecord: 'HumanObservation',
  });

  return occurrences;
}

export const mockSearchResult: SearchResult = {
  total: 1000,
  results: generateMockOccurrences(1000),
};

// Smaller dataset for quick tests
export const mockSearchResultSmall: SearchResult = {
  total: 5,
  results: mockOccurrences,
};

// Second archive with different data for testing archive switching
export const mockArchive2: ArchiveInfo = {
  name: 'Second Test Archive',
  format: 'dwca',
  coreCount: 500,
  coreIdColumn: 'occurrenceID',
  availableColumns: [
    'occurrenceID',
    'scientificName',
    'decimalLatitude',
    'decimalLongitude',
    'eventDate',
    'eventTime',
  ],
};

export const mockOccurrences2: Occurrence[] = [
  {
    occurrenceID: 'ARCHIVE2-001',
    scientificName: 'Puma concolor',
    decimalLatitude: 36.7783,
    decimalLongitude: -119.4179,
    eventDate: '2024-02-01',
    eventTime: '08:00:00',
    recordedBy: 'Wildlife Tracker',
    basisOfRecord: 'HumanObservation',
  },
  {
    occurrenceID: 'ARCHIVE2-002',
    scientificName: 'Ursus arctos',
    decimalLatitude: 37.5,
    decimalLongitude: -119.5,
    eventDate: '2024-02-02',
    eventTime: '09:30:00',
    recordedBy: 'Wildlife Tracker',
    basisOfRecord: 'HumanObservation',
  },
  {
    occurrenceID: 'ARCHIVE2-003',
    scientificName: 'Canis lupus',
    decimalLatitude: 38.0,
    decimalLongitude: -120.0,
    eventDate: '2024-02-03',
    eventTime: '10:15:00',
    recordedBy: 'Wildlife Tracker',
    basisOfRecord: 'HumanObservation',
  },
];

export const mockSearchResult2: SearchResult = {
  total: 3,
  results: mockOccurrences2,
};

// Large-scale archives for performance testing
export const mockArchiveLarge: ArchiveInfo = {
  name: 'Large Test Archive - 1M records',
  format: 'dwca',
  coreCount: 1000000,
  coreIdColumn: 'occurrenceID',
  availableColumns: [
    'occurrenceID',
    'scientificName',
    'decimalLatitude',
    'decimalLongitude',
    'eventDate',
    'eventTime',
  ],
};

export const mockSearchResultLarge: SearchResult = {
  total: 1000000,
  results: generateMockOccurrences(100), // Only generate first 100 for initial display
};

export const mockArchiveSmall: ArchiveInfo = {
  name: 'Small Test Archive - 1K records',
  format: 'dwca',
  coreCount: 1000,
  coreIdColumn: 'occurrenceID',
  availableColumns: [
    'occurrenceID',
    'scientificName',
    'decimalLatitude',
    'decimalLongitude',
    'eventDate',
    'eventTime',
  ],
};

export const mockSearchResultSmallScale: SearchResult = {
  total: 1000,
  results: generateMockOccurrences(100),
};

// Archive with gbifID as core ID column (instead of occurrenceID)
export const mockArchiveWithGbifID: ArchiveInfo = {
  name: 'GBIF Test Archive',
  format: 'dwca',
  coreCount: 100,
  coreIdColumn: 'gbifID',
  availableColumns: [
    'gbifID',
    'scientificName',
    'decimalLatitude',
    'decimalLongitude',
    'eventDate',
    'eventTime',
  ],
};

export const mockOccurrencesWithGbifID: Occurrence[] = [
  {
    gbifID: 'GBIF-001',
    scientificName: 'Lynx rufus',
    decimalLatitude: 37.7749,
    decimalLongitude: -122.4194,
    eventDate: '2024-03-15',
    eventTime: '14:30:00',
    recordedBy: 'Field Biologist',
    basisOfRecord: 'HumanObservation',
  },
  {
    gbifID: 'GBIF-002',
    scientificName: 'Odocoileus hemionus',
    decimalLatitude: 38.5816,
    decimalLongitude: -121.4944,
    eventDate: '2024-03-16',
    eventTime: '08:15:00',
    recordedBy: 'Wildlife Observer',
    basisOfRecord: 'HumanObservation',
  },
  {
    gbifID: 'GBIF-003',
    scientificName: 'Vulpes vulpes',
    decimalLatitude: 34.0522,
    decimalLongitude: -118.2437,
    eventDate: '2024-03-17',
    eventTime: '19:45:00',
    recordedBy: 'Field Biologist',
    basisOfRecord: 'HumanObservation',
  },
];

export const mockSearchResultWithGbifID: SearchResult = {
  total: 3,
  results: mockOccurrencesWithGbifID,
};

// Export types for use in other test files
export type { ArchiveInfo, Occurrence, SearchResult };
