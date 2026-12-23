//! Exports some of a Darwin Core Data Package's occurrences and everything to
//! do with them as another data package.
//!
//! This filters the package's own tables, including ones Chuck doesn't
//! otherwise read, by following the links between them. The one kind of link
//! that can end up broken is from a row that something else needs, like a tissue
//! sample's parent, to an occurrence that didn't match.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::Path;

use zip::write::FileOptions;

use super::dwca::{build_filter_description, modify_eml};
use super::table::{copy_rows, Dialect};
use super::zip_file::{copy_embedded_files, create_zip, save_zip};
use crate::dwca::data_package::Table;
use crate::dwca::{Archive, DataPackage, DESCRIPTOR_FILENAME};
use crate::error::{ChuckError, Result};
use crate::search_params::SearchParams;

/// Columns that link tables in packages that don't declare foreign keys
const IMPLICIT_LINKS: [(&str, &[&str]); 3] = [
    ("occurrence", &["occurrence_fk", "occurrenceID", "basedOnOccurrenceID"]),
    ("event", &["event_fk", "eventID"]),
    ("media", &["media_fk", "mediaID", "basedOnMediaID"]),
];

/// Tables that otherwise unrelated rows refer to, e.g. everything one person
/// recorded, so referring to the same row doesn't mean much
const SHARED_TABLES: [&str; 8] = [
    "agent",
    "bibliographic-resource",
    "geological-context",
    "molecular-protocol",
    "nucleotide-sequence",
    "protocol",
    "provenance",
    "usage-policy",
];

/// The index of a table and of one of its columns
type Column = (usize, usize);

struct ExportTable<'a> {
    table: Table<'a>,
    dialect: Dialect,
    /// Columns that refer to other columns
    links: Vec<(usize, Column)>,
    /// Columns that other tables refer to
    referenced: HashSet<usize>,
}

impl ExportTable<'_> {
    fn name(&self) -> &str {
        &self.table.resource.name
    }

    fn is_linked(&self) -> bool {
        !self.links.is_empty() || !self.referenced.is_empty()
    }
}

/// Works out which rows to export
struct Filter<'a> {
    tables: Vec<ExportTable<'a>>,
    occurrence_key: Column,
    occurrence_ids: HashSet<String>,
    /// Values of the referenced columns in the rows being exported
    kept: HashMap<Column, HashSet<Vec<u8>>>,
    /// Values that rows being exported refer to
    needed: HashMap<Column, HashSet<Vec<u8>>>,
}

impl Filter<'_> {
    /// Whether to export a row, going by the rows seen so far. That's when an
    /// exported row refers to it, or when it says something about one.
    fn keeps(&self, index: usize, row: &csv::ByteRecord) -> bool {
        let table = &self.tables[index];
        if index == self.occurrence_key.0 {
            return row
                .get(self.occurrence_key.1)
                .and_then(|id| std::str::from_utf8(id).ok())
                .is_some_and(|id| self.occurrence_ids.contains(id));
        }
        if !table.is_linked() {
            return true;
        }
        let is_needed = table.referenced.iter().any(|&column| {
            let needed = self.needed.get(&(index, column));
            row.get(column).is_some_and(|value| needed.is_some_and(|n| n.contains(value)))
        });
        // An event isn't about its parent event
        if is_needed || table.name() == "event" {
            return is_needed;
        }
        let mut is_about_kept = false;
        for &(column, to) in &table.links {
            let Some(value) = row.get(column).filter(|value| !value.is_empty()) else {
                continue;
            };
            let target = self.tables[to.0].name();
            if self.kept.get(&to).is_some_and(|kept| kept.contains(value)) {
                is_about_kept |= !SHARED_TABLES.contains(&target)
                    // e.g. agent-identifier, which is about agents
                    || table.name().starts_with(&format!("{target}-"));
            } else if target == "occurrence" || target == "event" {
                return false;
            }
        }
        is_about_kept
    }

    fn keep(&mut self, index: usize, row: &csv::ByteRecord) {
        let table = &self.tables[index];
        for &column in &table.referenced {
            insert(&mut self.kept, (index, column), row.get(column));
        }
        for &(column, to) in &table.links {
            insert(&mut self.needed, to, row.get(column));
        }
    }

    fn size(&self) -> usize {
        self.kept.values().chain(self.needed.values()).map(|values| values.len()).sum()
    }

    /// Goes through the tables until there's nothing more to keep. Links are
    /// rarely more than a few tables long, so this shouldn't take many passes.
    fn resolve(&mut self, source: &mut Source) -> Result<()> {
        let occurrence = self.occurrence_key.0;
        self.scan(occurrence, source)?;
        loop {
            let size = self.size();
            for index in 0..self.tables.len() {
                if index != occurrence && self.tables[index].is_linked() {
                    self.scan(index, source)?;
                }
            }
            if self.size() == size {
                return Ok(());
            }
        }
    }

    fn scan(&mut self, index: usize, source: &mut Source) -> Result<()> {
        let dialect = self.tables[index].dialect;
        for path in &self.tables[index].table.resource.paths {
            let mut reader = dialect.reader(source.open(path)?);
            let mut row = csv::ByteRecord::new();
            while reader.read_byte_record(&mut row).map_err(|e| read_error(path, e))? {
                if self.keeps(index, &row) {
                    self.keep(index, &row);
                }
            }
        }
        Ok(())
    }
}

fn insert(map: &mut HashMap<Column, HashSet<Vec<u8>>>, column: Column, value: Option<&[u8]>) {
    let Some(value) = value.filter(|value| !value.is_empty()) else { return };
    let values = map.entry(column).or_default();
    if !values.contains(value) {
        values.insert(value.to_vec());
    }
}

/// The package being exported from
struct Source(zip::ZipArchive<File>);

impl Source {
    fn has(&self, path: &str) -> bool {
        self.0.index_for_name(path).is_some()
    }

    fn open(&mut self, path: &str) -> Result<zip::read::ZipFile<'_, File>> {
        self.0.by_name(path).map_err(ChuckError::ArchiveExtraction)
    }
}

fn read_error(path: &str, error: csv::Error) -> ChuckError {
    ChuckError::FileRead { path: path.into(), source: error.into() }
}

pub(super) fn export_data_package(
    archive: &Archive,
    params: &SearchParams,
    dest: &Path,
) -> Result<()> {
    let archive_path = archive.storage_dir.join("archive.zip");
    let file = File::open(&archive_path)
        .map_err(|source| ChuckError::FileOpen { path: archive_path, source })?;
    let mut source =
        Source(zip::ZipArchive::new(file).map_err(ChuckError::ArchiveExtraction)?);

    let descriptor_path = archive.storage_dir.join(DESCRIPTOR_FILENAME);
    let descriptor = std::fs::read_to_string(&descriptor_path)
        .map_err(|source| ChuckError::FileRead { path: descriptor_path, source })?;
    let package = DataPackage::parse_all(&descriptor)?;
    let occurrence_ids = archive.query_matching_ids(params.clone())?;
    let count = occurrence_ids.len();

    let (tables, other_files) = read_tables(&package, &mut source)?;
    let mut filter = Filter {
        occurrence_key: occurrence_key(&tables)?,
        tables,
        occurrence_ids,
        kept: HashMap::new(),
        needed: HashMap::new(),
    };
    filter.resolve(&mut source)?;

    let mut zip = create_zip(dest)?;
    let options = FileOptions::<()>::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let write_error = |source| ChuckError::FileWrite { path: dest.to_path_buf(), source };

    zip.start_file(DESCRIPTOR_FILENAME, options).map_err(ChuckError::ArchiveExtraction)?;
    let descriptor = describe_filters(&descriptor, params, count)?;
    zip.write_all(descriptor.as_bytes()).map_err(write_error)?;

    if let Ok(eml) = std::fs::read_to_string(archive.storage_dir.join("eml.xml")) {
        zip.start_file("eml.xml", options).map_err(ChuckError::ArchiveExtraction)?;
        zip.write_all(modify_eml(&eml, params, count).as_bytes()).map_err(write_error)?;
    }

    let mut media_paths = Vec::new();
    for (index, table) in filter.tables.iter().enumerate() {
        let media_column =
            (table.name() == "media").then(|| table.table.column_index("accessURI")).flatten();
        for path in &table.table.resource.paths {
            zip.start_file(path, options).map_err(ChuckError::ArchiveExtraction)?;
            copy_rows(
                &mut table.dialect.reader(source.open(path)?),
                &mut table.dialect.writer(&mut zip),
                |row| {
                    let keeps = filter.keeps(index, row);
                    if let Some(uri) = media_column.filter(|_| keeps).and_then(|i| row.get(i)) {
                        let uri = String::from_utf8_lossy(uri);
                        if !uri.is_empty() && !uri.contains("://") {
                            media_paths.push(uri.into_owned());
                        }
                    }
                    keeps
                },
            )
            .map_err(|e| read_error(path, e))?;
        }
    }
    for path in other_files {
        zip.start_file(path, options).map_err(ChuckError::ArchiveExtraction)?;
        std::io::copy(&mut source.open(path)?, &mut zip).map_err(write_error)?;
    }
    copy_embedded_files(&archive.storage_dir, &media_paths, &mut zip);
    save_zip(zip, dest)
}

/// Finds the package's tables and how they're linked. Also returns the paths of
/// resources that aren't delimited text, which can't be filtered.
fn read_tables<'a>(
    package: &'a DataPackage,
    source: &mut Source,
) -> Result<(Vec<ExportTable<'a>>, Vec<&'a String>)> {
    let mut tables = Vec::new();
    let mut other_files = Vec::new();
    for resource in package.resources() {
        // Chuck ignores tables with missing files when it opens a package too
        if resource.paths.is_empty() || !resource.paths.iter().all(|path| source.has(path)) {
            continue;
        }
        let first_path = &resource.paths[0];
        let extension = first_path.rsplit('.').next().unwrap_or_default().to_lowercase();
        match extension.as_str() {
            "csv" | "tsv" | "tab" | "txt" => {}
            "gz" => {
                return Err(ChuckError::InvalidDataPackage(format!(
                    "Chuck can't export compressed tables like {first_path}"
                )))
            }
            _ => {
                other_files.extend(&resource.paths);
                continue;
            }
        }
        let dialect = Dialect {
            delimiter: resource.delimiter().bytes().next().unwrap_or(b','),
            quote: resource.quote_char().bytes().next(),
            has_header: resource.has_header(),
        };
        let columns = if dialect.has_header {
            let mut reader = dialect.reader(source.open(first_path)?);
            let headers = reader.byte_headers().map_err(|e| read_error(first_path, e))?;
            headers.iter().map(|name| String::from_utf8_lossy(name).into_owned()).collect()
        } else {
            resource.schema.fields.iter().map(|field| field.name.clone()).collect()
        };
        tables.push(ExportTable {
            table: Table { resource, columns },
            dialect,
            links: Vec::new(),
            referenced: HashSet::new(),
        });
    }

    let links: Vec<Vec<(usize, Column)>> =
        tables.iter().map(|table| find_links(table, &tables)).collect();
    for (index, links) in links.into_iter().enumerate() {
        for (_, (to, column)) in &links {
            tables[*to].referenced.insert(*column);
        }
        tables[index].links = links;
    }
    Ok((tables, other_files))
}

fn find_links(table: &ExportTable, tables: &[ExportTable]) -> Vec<(usize, Column)> {
    let find = |name: &str| tables.iter().position(|t| t.name() == name);
    let mut links: Vec<(usize, Column)> = table
        .table
        .resource
        .foreign_keys()
        .filter_map(|(field, name, referenced)| {
            let to = find(name)?;
            let referenced = tables[to].table.column_index(referenced)?;
            Some((table.table.column_index(field)?, (to, referenced)))
        })
        .collect();
    for (name, columns) in IMPLICIT_LINKS {
        let Some(to) = find(name) else { continue };
        if name == table.name() || links.iter().any(|(_, (index, _))| *index == to) {
            continue;
        }
        let column = columns.iter().find_map(|column| table.table.column_index(column));
        if let (Some(column), Some(key)) = (column, key_index(&tables[to])) {
            links.push((column, (to, key)));
        }
    }
    links
}

fn key_index(table: &ExportTable) -> Option<usize> {
    let name = table.name();
    let key = table.table.primary_key(&[&format!("{name}_pk"), &format!("{name}ID")])?;
    table.table.column_index(key)
}

fn occurrence_key(tables: &[ExportTable]) -> Result<Column> {
    tables
        .iter()
        .position(|table| table.name() == "occurrence")
        .and_then(|index| Some((index, key_index(&tables[index])?)))
        .ok_or_else(|| ChuckError::InvalidDataPackage("no occurrence table".to_string()))
}

/// Adds the filters to the package's description, and removes details about its
/// files that are no longer true
fn describe_filters(descriptor: &str, params: &SearchParams, count: usize) -> Result<String> {
    let invalid = |e: serde_json::Error| ChuckError::InvalidDataPackage(e.to_string());
    let json = descriptor.strip_prefix('\u{FEFF}').unwrap_or(descriptor);
    let mut descriptor: serde_json::Value = serde_json::from_str(json).map_err(invalid)?;
    let filters = build_filter_description(params, count);
    let description = match descriptor["description"].as_str() {
        Some(description) if !description.is_empty() => format!("{description}\n{filters}"),
        _ => filters,
    };
    descriptor["description"] = description.into();
    let resources = descriptor["resources"].as_array_mut().into_iter().flatten();
    for resource in resources.filter_map(|resource| resource.as_object_mut()) {
        resource.remove("bytes");
        resource.remove("hash");
    }
    serde_json::to_string_pretty(&descriptor).map_err(invalid)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::Write;
    use std::path::Path;

    use serde_json::{json, Value};

    use super::export_data_package;
    use crate::dwca::Archive;
    use crate::search_params::SearchParams;

    /// Exports occurrences of a species from a package with these files, and
    /// checks that Chuck can open the result
    fn export(files: &[(&str, &str)], scientific_name: &str) -> HashMap<String, String> {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&source).unwrap());
        for (name, content) in files {
            zip.start_file(*name, zip::write::FileOptions::<()>::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let archive = Archive::open(&source, &temp.path().join("archives"), |_| {}).unwrap();

        let dest = temp.path().join("dest.zip");
        let params = SearchParams {
            filters: [("scientificName".to_string(), scientific_name.to_string())].into(),
            ..Default::default()
        };
        export_data_package(&archive, &params, &dest).unwrap();
        let expected = archive.query_matching_ids(params).unwrap().len();
        let exported = Archive::open(&dest, &temp.path().join("reopened"), |_| {}).unwrap();
        assert_eq!(exported.core_count().unwrap(), expected);
        read_zip(&dest)
    }

    fn read_zip(path: &Path) -> HashMap<String, String> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        (0..zip.len())
            .map(|i| {
                let file = zip.by_index(i).unwrap();
                (file.name().to_string(), std::io::read_to_string(file).unwrap())
            })
            .collect()
    }

    /// Makes a resource from its name, primary key, and foreign keys
    fn resource(name: &str, key: Option<&str>, links: &[(&str, &str, &str)]) -> Value {
        let foreign_keys: Vec<Value> = links
            .iter()
            .map(|(field, resource, referenced)| {
                json!({
                    "fields": field,
                    "reference": {"resource": resource, "fields": referenced},
                })
            })
            .collect();
        let mut schema = json!({"fields": [], "foreignKeys": foreign_keys});
        if let Some(key) = key {
            schema["primaryKey"] = json!(key);
        }
        json!({"name": name, "path": format!("{name}.csv"), "schema": schema})
    }

    fn descriptor(resources: &[Value]) -> String {
        json!({"profile": "data-package", "resources": resources}).to_string()
    }

    const OCCURRENCE: &str = "occurrence_pk,event_fk,scientificName\n\
        o1,e1,Aus bus\no2,e1,Cus dus\no3,e2,Cus dus\n";

    fn core_resources() -> Vec<Value> {
        vec![
            resource("event", Some("event_pk"), &[("parentEvent_fk", "", "event_pk")]),
            resource("occurrence", Some("occurrence_pk"), &[("event_fk", "event", "event_pk")]),
        ]
    }

    const EVENT: &str = "event_pk,parentEvent_fk\nproject,\ne1,project\ne2,project\ne3,project\n";

    #[test]
    fn test_keeps_events_of_matching_occurrences_and_their_parents() {
        let files = export(
            &[
                ("datapackage.json", &descriptor(&core_resources())),
                ("event.csv", EVENT),
                ("occurrence.csv", OCCURRENCE),
            ],
            "Aus bus",
        );
        assert_eq!(files["occurrence.csv"], "occurrence_pk,event_fk,scientificName\no1,e1,Aus bus\n");
        assert_eq!(files["event.csv"], "event_pk,parentEvent_fk\nproject,\ne1,project\n");
    }

    #[test]
    fn test_keeps_media_of_matching_occurrences_and_embedded_files() {
        let mut resources = core_resources();
        resources.push(resource("media", Some("media_pk"), &[]));
        resources.push(resource(
            "occurrence-media",
            None,
            &[("media_fk", "media", "media_pk"), ("occurrence_fk", "occurrence", "occurrence_pk")],
        ));
        let files = export(
            &[
                ("datapackage.json", &descriptor(&resources)),
                ("event.csv", EVENT),
                ("occurrence.csv", OCCURRENCE),
                (
                    "media.csv",
                    "media_pk,accessURI\nm1,photos/1.jpg\nm2,./photos/2.jpg\n\
                     m3,https://example.org/3.jpg\nm4,photos/4.jpg\n",
                ),
                (
                    "occurrence-media.csv",
                    "media_fk,occurrence_fk\nm1,o1\nm2,o1\nm2,o2\nm3,o1\nm4,o2\n",
                ),
                ("photos/1.jpg", "one"),
                ("photos/2.jpg", "two"),
                ("photos/4.jpg", "four"),
            ],
            "Aus bus",
        );
        assert_eq!(
            files["media.csv"],
            "media_pk,accessURI\nm1,photos/1.jpg\nm2,./photos/2.jpg\nm3,https://example.org/3.jpg\n"
        );
        assert_eq!(
            files["occurrence-media.csv"],
            "media_fk,occurrence_fk\nm1,o1\nm2,o1\nm3,o1\n"
        );
        assert_eq!(files["photos/1.jpg"], "one");
        assert_eq!(files["photos/2.jpg"], "two");
        assert!(!files.contains_key("photos/4.jpg"));
    }

    #[test]
    fn test_follows_links_through_tables_chuck_does_not_read() {
        let mut resources = core_resources();
        resources.push(resource("agent", Some("agent_pk"), &[]));
        resources.push(resource("agent-identifier", None, &[("agent_fk", "agent", "agent_pk")]));
        resources.push(resource(
            "event-assertion",
            Some("assertion_pk"),
            &[("event_fk", "event", "event_pk"), ("assertionBy_fk", "agent", "agent_pk")],
        ));
        resources.push(resource(
            "organism-interaction",
            Some("interaction_pk"),
            &[
                ("subjectOccurrence_fk", "occurrence", "occurrence_pk"),
                ("relatedOccurrence_fk", "occurrence", "occurrence_pk"),
            ],
        ));
        resources.push(resource("glossary", None, &[]));
        let files = export(
            &[
                ("datapackage.json", &descriptor(&resources)),
                ("event.csv", EVENT),
                ("occurrence.csv", OCCURRENCE),
                ("agent.csv", "agent_pk\na1\na2\n"),
                ("agent-identifier.csv", "agent_fk,identifier\na1,x\na2,y\n"),
                (
                    "event-assertion.csv",
                    // Sharing an agent with something that's kept isn't enough
                    "assertion_pk,event_fk,assertionBy_fk\nas1,e1,a1\nas2,e2,a1\nas3,e2,a2\n",
                ),
                (
                    "organism-interaction.csv",
                    "interaction_pk,subjectOccurrence_fk,relatedOccurrence_fk\n\
                     i1,o1,o2\ni2,o1,\ni3,o2,o3\n",
                ),
                ("glossary.csv", "term\nbus\n"),
            ],
            "Aus bus",
        );
        assert_eq!(
            files["event-assertion.csv"],
            "assertion_pk,event_fk,assertionBy_fk\nas1,e1,a1\n"
        );
        assert_eq!(files["agent.csv"], "agent_pk\na1\n");
        assert_eq!(files["agent-identifier.csv"], "agent_fk,identifier\na1,x\n");
        // An interaction would make no sense without one of its occurrences
        assert_eq!(
            files["organism-interaction.csv"],
            "interaction_pk,subjectOccurrence_fk,relatedOccurrence_fk\ni2,o1,\n"
        );
        assert_eq!(files["glossary.csv"], "term\nbus\n", "not linked to anything");
    }

    #[test]
    fn test_works_without_schemas() {
        let descriptor = json!({"resources": [
            {"name": "event", "path": "event.tsv"},
            {"name": "occurrence", "path": "occurrence.tsv"},
            {"name": "identification", "path": "identification.tsv"},
        ]})
        .to_string();
        let files = export(
            &[
                ("datapackage.json", &descriptor),
                ("event.tsv", "eventID\ne1\ne2\n"),
                (
                    "occurrence.tsv",
                    "occurrenceID\teventID\tscientificName\no1\te1\tAus bus\no2\te2\tCus dus\n",
                ),
                (
                    "identification.tsv",
                    "identificationID\toccurrenceID\tidentificationRemarks\n\
                     i1\to1\t\"one\ntwo\"\ni2\to2\tthree\n",
                ),
            ],
            "Aus bus",
        );
        assert_eq!(files["event.tsv"], "eventID\ne1\n");
        assert_eq!(
            files["identification.tsv"],
            "identificationID\toccurrenceID\tidentificationRemarks\ni1\to1\t\"one\ntwo\"\n"
        );
    }

    #[test]
    fn test_works_without_headers_and_with_several_files() {
        let descriptor = json!({"resources": [{
            "name": "occurrence",
            "path": ["data/1.csv", "data/2.csv"],
            "dialect": {"header": false, "delimiter": ";"},
            "schema": {
                "fields": [{"name": "occurrence_pk"}, {"name": "scientificName"}],
                "primaryKey": "occurrence_pk",
            },
        }]})
        .to_string();
        let files = export(
            &[
                ("datapackage.json", &descriptor),
                ("data/1.csv", "o1;Aus bus\no2;Cus dus\n"),
                ("data/2.csv", "o3;Cus dus\no4;Aus bus\n"),
            ],
            "Aus bus",
        );
        assert_eq!(files["data/1.csv"], "o1;Aus bus\n");
        assert_eq!(files["data/2.csv"], "o4;Aus bus\n");
    }

    #[test]
    fn test_describes_filters_in_metadata() {
        let mut descriptor: Value = serde_json::from_str(&descriptor(&core_resources())).unwrap();
        descriptor["description"] = json!("Birds");
        descriptor["resources"][0]["hash"] = json!("abc");
        descriptor["resources"][0]["bytes"] = json!(12);
        let files = export(
            &[
                ("datapackage.json", &descriptor.to_string()),
                ("eml.xml", "<eml><dataset><title>Birds</title></dataset></eml>"),
                ("chuck.json", r#"{"inat_query": "taxon_id=3"}"#),
                ("event.csv", EVENT),
                ("occurrence.csv", OCCURRENCE),
            ],
            "Aus bus",
        );
        let exported: Value = serde_json::from_str(&files["datapackage.json"]).unwrap();
        let description = exported["description"].as_str().unwrap();
        assert!(description.starts_with("Birds\n"), "{description}");
        assert!(description.contains("Aus bus"), "{description}");
        assert!(exported["resources"][0].get("hash").is_none(), "the file changed");
        assert!(exported["resources"][0].get("bytes").is_none(), "the file changed");
        assert_eq!(exported["resources"][0]["schema"], descriptor["resources"][0]["schema"]);
        assert!(files["eml.xml"].contains("Aus bus"));
        // Updating a filtered archive would add what was filtered out
        assert!(!files.contains_key("chuck.json"));
    }
}
