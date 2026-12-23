import { describe, expect, it } from 'vitest';
import { parseDataPackage } from './dataPackage';

describe('parseDataPackage', () => {
  it('extracts tables, fields, and keys', () => {
    const json = JSON.stringify({
      profile: 'https://rs.tdwg.org/dwc-dp/1.0/dwc-dp-profile.json',
      title: 'My package',
      resources: [
        {
          name: 'occurrence',
          path: 'occurrence.csv',
          schema: {
            fields: [
              {
                name: 'occurrence_pk',
                description: 'A unique identifier',
                'dcterms:isVersionOf':
                  'http://rs.tdwg.org/dwc/terms/occurrenceID',
              },
              { name: 'event_fk' },
            ],
            primaryKey: 'occurrence_pk',
            foreignKeys: [
              {
                fields: 'event_fk',
                reference: { resource: 'event', fields: 'event_pk' },
              },
            ],
          },
        },
      ],
    });
    expect(parseDataPackage(json)).toEqual({
      title: 'My package',
      profile: 'https://rs.tdwg.org/dwc-dp/1.0/dwc-dp-profile.json',
      tables: [
        {
          name: 'occurrence',
          paths: ['occurrence.csv'],
          fields: [
            {
              name: 'occurrence_pk',
              description: 'A unique identifier',
              term: 'http://rs.tdwg.org/dwc/terms/occurrenceID',
              key: 'Primary key',
            },
            { name: 'event_fk', key: 'event.event_pk' },
          ],
        },
      ],
    });
  });

  it('handles list paths and keys, self references, and missing schemas', () => {
    const json = JSON.stringify({
      resources: [
        {
          name: 'event',
          path: ['1.csv', '2.csv'],
          schema: {
            fields: [{ name: 'eventID' }, { name: 'parentEventID' }],
            primaryKey: ['eventID'],
            foreignKeys: [
              {
                fields: ['parentEventID'],
                reference: { resource: '', fields: ['eventID'] },
              },
            ],
          },
        },
        { name: 'media', path: 'media.csv', schema: 'media-schema.json' },
      ],
    });
    const tables = parseDataPackage(json)?.tables;
    expect(tables?.[0].paths).toEqual(['1.csv', '2.csv']);
    expect(tables?.[0].fields[0].key).toBe('Primary key');
    expect(tables?.[0].fields[1].key).toBe('event.eventID');
    expect(tables?.[1].fields).toEqual([]);
  });

  it('returns null for anything that is not a data package', () => {
    expect(parseDataPackage('nope')).toBeNull();
    expect(parseDataPackage('null')).toBeNull();
    expect(parseDataPackage('{}')).toBeNull();
  });
});
