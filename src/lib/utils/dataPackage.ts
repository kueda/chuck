export interface DataPackageField {
  name: string;
  description?: string;
  term?: string;
  /** Whether this is the primary key, or the column it refers to */
  key?: string;
}

export interface DataPackageTable {
  name: string;
  paths: string[];
  fields: DataPackageField[];
}

export interface DataPackageData {
  title?: string;
  profile?: string;
  tables: DataPackageTable[];
}

// Data packages allow a bare string wherever they allow a list of strings
type OneOrMany = string | string[] | undefined;

interface RawResource {
  name: string;
  path?: OneOrMany;
  // Can be a path or URL instead of an object
  schema?:
    | string
    | {
        fields?: {
          name: string;
          description?: string;
          'dcterms:isVersionOf'?: string;
        }[];
        primaryKey?: OneOrMany;
        foreignKeys?: {
          fields: OneOrMany;
          reference: { resource?: string; fields: OneOrMany };
        }[];
      };
}

function toArray(value: OneOrMany): string[] {
  if (value === undefined) return [];
  return Array.isArray(value) ? value : [value];
}

function parseTable(resource: RawResource): DataPackageTable {
  const schema = typeof resource.schema === 'object' ? resource.schema : {};
  const keys: Record<string, string> = {};
  for (const { fields, reference } of schema.foreignKeys ?? []) {
    const referenced = toArray(reference.fields);
    toArray(fields).forEach((field, i) => {
      // A blank resource means the table refers to itself
      keys[field] = `${reference.resource || resource.name}.${referenced[i]}`;
    });
  }
  for (const field of toArray(schema.primaryKey)) keys[field] = 'Primary key';

  return {
    name: resource.name,
    paths: toArray(resource.path),
    fields: (schema.fields ?? []).map((field) => ({
      name: field.name,
      description: field.description,
      term: field['dcterms:isVersionOf'],
      key: keys[field.name],
    })),
  };
}

/**
 * Parse datapackage.json, the descriptor of a Darwin Core Data Package
 */
export function parseDataPackage(json: string): DataPackageData | null {
  try {
    const { title, profile, resources } = JSON.parse(json);
    return { title, profile, tables: resources.map(parseTable) };
  } catch (e) {
    console.error('Failed to parse datapackage.json:', e);
    return null;
  }
}
