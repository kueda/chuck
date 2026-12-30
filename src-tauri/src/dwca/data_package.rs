//! Parses `datapackage.json`, the descriptor of a Darwin Core Data Package
//! (DwC-DP, https://dwc.tdwg.org/dp/).

use std::collections::HashSet;
use std::path::{Component, Path};

use serde::Deserialize;

use crate::error::{ChuckError, Result};

pub(crate) const DESCRIPTOR_FILENAME: &str = "datapackage.json";

/// Tables Chuck reads. Packages can have many others, which are ignored.
const SUPPORTED_RESOURCES: [&str; 9] = [
    "occurrence",
    "event",
    "identification",
    "media",
    "occurrence-media",
    "occurrence-assertion",
    "usage-policy",
    "event-usage-policy",
    // Not part of DwC-DP, but Chuck writes it
    "comment",
];

/// The parts of a `datapackage.json` that Chuck uses
#[derive(Debug)]
pub(crate) struct DataPackage {
    resources: Vec<Resource>,
}

/// A table in a data package
#[derive(Debug, Deserialize)]
pub(crate) struct Resource {
    pub name: String,
    /// Files relative to the package root, all with the same columns
    #[serde(rename = "path", default, deserialize_with = "one_or_many")]
    pub paths: Vec<String>,
    #[serde(default, deserialize_with = "inline_or_default")]
    dialect: Dialect,
    #[serde(default, deserialize_with = "inline_or_default")]
    pub schema: Schema,
}

#[derive(Debug, Default, Deserialize)]
struct Dialect {
    delimiter: Option<String>,
    #[serde(rename = "quoteChar")]
    quote_char: Option<String>,
    header: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Schema {
    #[serde(default)]
    pub fields: Vec<Field>,
    #[serde(rename = "primaryKey", default, deserialize_with = "one_or_many")]
    pub primary_key: Vec<String>,
    #[serde(rename = "foreignKeys", default)]
    foreign_keys: Vec<ForeignKey>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Field {
    pub name: String,
}

#[derive(Debug, Deserialize)]
struct ForeignKey {
    #[serde(deserialize_with = "one_or_many")]
    fields: Vec<String>,
    reference: Reference,
}

#[derive(Debug, Deserialize)]
struct Reference {
    #[serde(default)]
    resource: String,
    #[serde(deserialize_with = "one_or_many")]
    fields: Vec<String>,
}

/// Data Packages allow a bare string wherever they allow a list of strings
fn one_or_many<'de, D>(deserializer: D) -> std::result::Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(deserializer)? {
        OneOrMany::One(value) => vec![value],
        OneOrMany::Many(values) => values,
    })
}

/// Schemas and dialects can be references to other files or URLs. Chuck works
/// offline, so it treats those as absent and relies on the data's headers.
fn inline_or_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if value.is_object() {
        serde_json::from_value(value).map_err(serde::de::Error::custom)
    } else {
        Ok(T::default())
    }
}

impl DataPackage {
    /// Parses the tables Chuck reads, apart from any optional ones it can't make
    /// sense of
    pub fn parse(json: &str) -> Result<Self> {
        Self::parse_resources(json, false)
    }

    /// Parses every table, apart from any optional ones Chuck can't make sense of
    pub fn parse_all(json: &str) -> Result<Self> {
        Self::parse_resources(json, true)
    }

    fn parse_resources(json: &str, include_unsupported: bool) -> Result<Self> {
        #[derive(Deserialize)]
        struct Descriptor {
            resources: Vec<serde_json::Value>,
        }
        // Some tools write a byte order mark, which serde_json rejects
        let json = json.strip_prefix('\u{FEFF}').unwrap_or(json);
        let descriptor: Descriptor = serde_json::from_str(json).map_err(invalid)?;

        let mut resources = Vec::new();
        for value in descriptor.resources {
            // Unsupported resources can have any shape, so don't parse them
            let name = value.get("name").and_then(|name| name.as_str()).map(String::from);
            let name = name.as_deref();
            let is_supported = name.is_some_and(|name| SUPPORTED_RESOURCES.contains(&name));
            if !is_supported && !include_unsupported {
                continue;
            }
            // Occurrences are the only table Chuck can't do without
            match Resource::parse(value) {
                Ok(resource) => resources.push(resource),
                Err(e) if name == Some("occurrence") => return Err(e),
                Err(e) => log::warn!("Ignoring resource {name:?}: {e}"),
            }
        }
        Ok(Self { resources })
    }

    pub fn read(storage_dir: &Path) -> Result<Self> {
        let path = storage_dir.join(DESCRIPTOR_FILENAME);
        let json = std::fs::read_to_string(&path)
            .map_err(|source| ChuckError::FileRead { path, source })?;
        Self::parse(&json)
    }

    pub fn resources(&self) -> &[Resource] {
        &self.resources
    }

    pub fn resource(&self, name: &str) -> Option<&Resource> {
        self.resources.iter().find(|r| r.name == name)
    }

    /// Files Chuck needs to extract, relative to the package root
    pub fn data_files(&self) -> HashSet<String> {
        self.resources.iter().flat_map(|r| r.paths.iter().cloned()).collect()
    }
}

impl Resource {
    fn parse(value: serde_json::Value) -> Result<Self> {
        let mut resource: Self = serde_json::from_value(value).map_err(invalid)?;
        for path in &mut resource.paths {
            *path = normalize_path(path)?;
        }
        Ok(resource)
    }

    pub fn delimiter(&self) -> String {
        if let Some(delimiter) = &self.dialect.delimiter {
            return delimiter.clone();
        }
        let is_tsv = self.paths.first().is_some_and(|path| {
            let path = path.to_lowercase();
            let path = path.trim_end_matches(".gz");
            path.ends_with(".tsv") || path.ends_with(".tab")
        });
        if is_tsv { "\t" } else { "," }.to_string()
    }

    pub fn quote_char(&self) -> &str {
        self.dialect.quote_char.as_deref().unwrap_or("\"")
    }

    pub fn has_header(&self) -> bool {
        self.dialect.header.unwrap_or(true)
    }

    /// Returns the column that refers to `resource` and the column it refers to
    fn foreign_key(&self, resource: &str) -> Option<(&str, &str)> {
        self.foreign_keys()
            .find(|(_, name, _)| *name == resource)
            .map(|(field, _, referenced)| (field, referenced))
    }

    /// Lists columns that refer to other tables, with the name and column of
    /// the table each refers to. Leaves out keys made of several columns.
    pub fn foreign_keys(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.schema.foreign_keys.iter().filter_map(|key| {
            let ([field], [referenced]) =
                (key.fields.as_slice(), key.reference.fields.as_slice())
            else {
                return None;
            };
            // A blank resource means the table refers to itself
            let resource = match key.reference.resource.as_str() {
                "" => &self.name,
                name => name,
            };
            Some((field.as_str(), resource, referenced.as_str()))
        })
    }
}

/// A resource and the columns its files have
pub(crate) struct Table<'a> {
    pub resource: &'a Resource,
    pub columns: Vec<String>,
}

impl Table<'_> {
    /// Finds a column by name, ignoring case and punctuation
    pub fn column(&self, name: &str) -> Option<&str> {
        self.column_index(name).map(|i| self.columns[i].as_str())
    }

    pub fn column_index(&self, name: &str) -> Option<usize> {
        let name = normalize(name);
        self.columns.iter().position(|c| normalize(c) == name)
    }

    /// Finds the first of several columns that exists
    fn first_column<'b>(&self, names: impl IntoIterator<Item = &'b str>) -> Option<&str> {
        names.into_iter().find_map(|name| self.column(name))
    }

    /// Finds the primary key. The 1.0 schemas use e.g. `event_pk`, while
    /// earlier packages use e.g. `eventID`.
    pub fn primary_key(&self, fallbacks: &[&str]) -> Option<&str> {
        let declared = match self.resource.schema.primary_key.as_slice() {
            [key] => Some(key.as_str()),
            _ => None,
        };
        self.first_column(declared.into_iter().chain(fallbacks.iter().copied()))
    }

    /// Finds the column that refers to another table and the column it refers to
    pub fn link<'b>(
        &'b self,
        other: &'b Table,
        fallbacks: &[&str],
        other_key: Option<&'b str>,
    ) -> Option<(&'b str, &'b str)> {
        let declared = self.resource.foreign_key(&other.resource.name);
        let column = self
            .first_column(declared.map(|(c, _)| c).into_iter().chain(fallbacks.iter().copied()))?;
        let referenced = declared.and_then(|(_, r)| other.column(r)).or(other_key)?;
        Some((column, referenced))
    }
}

pub(crate) fn normalize(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

fn invalid(error: serde_json::Error) -> ChuckError {
    ChuckError::InvalidDataPackage(error.to_string())
}

/// Checks that a resource's path stays inside the package, as the Data Package
/// spec requires, and strips any leading `./` so it matches the zip's entries
fn normalize_path(path: &str) -> Result<String> {
    let mut parts = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) if !path.contains("://") => {
                parts.push(part.to_string_lossy().into_owned());
            }
            _ => {
                return Err(ChuckError::InvalidDataPackage(format!(
                    "{path} is not a file inside the package"
                )))
            }
        }
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::{Path, PathBuf};

    use crate::dwca::Archive;
    use crate::error::{ChuckError, Result};
    use crate::search_params::SearchParams;

    struct Package {
        _temp: tempfile::TempDir,
        path: PathBuf,
        base_dir: PathBuf,
    }

    impl Package {
        fn new(files: &[(&str, &str)]) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("package.zip");
            let base_dir = temp.path().join("base");
            write_zip(&path, files);
            Self { _temp: temp, path, base_dir }
        }

        fn open(&self) -> Result<Archive> {
            Archive::open(&self.path, &self.base_dir, |_| {})
        }

        fn into_archive(self) -> OpenPackage {
            OpenPackage { archive: self.open().unwrap(), _package: self }
        }
    }

    /// Keeps the package's temp dir around for as long as its archive is open
    struct OpenPackage {
        archive: Archive,
        _package: Package,
    }

    impl std::ops::Deref for OpenPackage {
        type Target = Archive;

        fn deref(&self) -> &Archive {
            &self.archive
        }
    }

    fn write_zip(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, content) in files {
            zip.start_file(*name, zip::write::FileOptions::<()>::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    type Row = serde_json::Map<String, serde_json::Value>;

    fn rows(archive: &Archive) -> Vec<Row> {
        archive.search(100, 0, SearchParams::default(), None).unwrap().results
    }

    fn columns(archive: &Archive) -> Vec<String> {
        archive.info().unwrap().available_columns
    }

    /// Two occurrences using the key names from the 1.0 schemas
    const DESCRIPTOR_1_0: &str = r#"{
        "profile": "https://rs.tdwg.org/dwc-dp/1.0/dwc-dp-profile.json",
        "resources": [
            {
                "name": "event", "path": "event.csv", "profile": "tabular-data-resource",
                "schema": {
                    "fields": [{"name": "event_pk"}, {"name": "eventID"}],
                    "primaryKey": "event_pk"
                }
            },
            {
                "name": "occurrence", "path": "occurrence.csv",
                "profile": "tabular-data-resource",
                "schema": {
                    "fields": [{"name": "occurrence_pk"}, {"name": "event_fk"}],
                    "primaryKey": "occurrence_pk",
                    "foreignKeys": [{
                        "fields": "event_fk",
                        "reference": {"resource": "event", "fields": "event_pk"}
                    }]
                }
            },
            {
                "name": "identification", "path": "identification.csv",
                "schema": {
                    "fields": [],
                    "primaryKey": "identification_pk",
                    "foreignKeys": [
                        {
                            "fields": "occurrence_fk",
                            "reference": {"resource": "occurrence", "fields": "occurrence_pk"}
                        },
                        {
                            "fields": "media_fk",
                            "reference": {"resource": "media", "fields": "media_pk"}
                        }
                    ]
                }
            },
            {
                "name": "media", "path": "media.csv",
                "schema": {"fields": [], "primaryKey": "media_pk"}
            },
            {
                "name": "occurrence-media", "path": "occurrence-media.csv",
                "schema": {
                    "fields": [],
                    "foreignKeys": [
                        {
                            "fields": "media_fk",
                            "reference": {"resource": "media", "fields": "media_pk"}
                        },
                        {
                            "fields": "occurrence_fk",
                            "reference": {"resource": "occurrence", "fields": "occurrence_pk"}
                        }
                    ]
                }
            }
        ]
    }"#;

    const EVENT_1_0: &str = "event_pk,eventID,eventDate,decimalLatitude,decimalLongitude,recordedBy\n\
        e1,urn:event:1,2026-01-02,37.5,-122.5,Ada\n\
        e2,urn:event:2,2026-01-03,38.5,-121.5,Bo\n";
    const OCCURRENCE_1_0: &str = "occurrence_pk,occurrenceID,event_fk,sex,scientificName\n\
        o1,urn:occ:1,e1,female,Calypte anna\n\
        o2,,e2,,\n";
    const IDENTIFICATION_1_0: &str = "identification_pk,occurrence_fk,media_fk,\
        isAcceptedIdentification,identifiedBy,dateIdentified,scientificName,taxonRank,family\n\
        i1,o1,,false,Cy,2026-01-01,Selasphorus rufus,species,Wrongidae\n\
        i2,o1,,true,Di,2026-01-02,Calypte anna (Lesson),species,Trochilidae\n\
        i3,,m3,true,Ed,2026-01-03,Pontia protodice,species,Pieridae\n";
    const MEDIA_1_0: &str = "media_pk,mediaType,accessURI,format,createDate,license\n\
        m1,StillImage,photos/z.jpg,image/jpeg,2026-01-02,CC0\n\
        m2,Sound,https://example.org/a.mp3,audio/mpeg,,\n\
        m3,StillImage,https://example.org/b.jpg,image/jpeg,,\n";
    const OCCURRENCE_MEDIA_1_0: &str = "media_fk,occurrence_fk,subjectPart\n\
        m1,o1,head\n\
        m1,o1,wing\n\
        m2,o1,\n\
        m3,o2,\n";

    fn package_1_0() -> Package {
        Package::new(&[
            ("datapackage.json", DESCRIPTOR_1_0),
            ("eml.xml", "<eml/>"),
            ("event.csv", EVENT_1_0),
            ("occurrence.csv", OCCURRENCE_1_0),
            ("identification.csv", IDENTIFICATION_1_0),
            ("media.csv", MEDIA_1_0),
            ("occurrence-media.csv", OCCURRENCE_MEDIA_1_0),
            ("photos/z.jpg", "jpeg bytes"),
        ])
    }

    /// A descriptor with no schemas, so keys have to be inferred from headers
    fn bare_descriptor(resources: &[(&str, &str)]) -> String {
        let resources: Vec<_> = resources
            .iter()
            .map(|(name, path)| serde_json::json!({"name": name, "path": path}))
            .collect();
        serde_json::json!({"profile": "data-package", "resources": resources}).to_string()
    }

    #[test]
    fn test_joins_events_to_occurrences() {
        let archive = package_1_0().into_archive();
        assert_eq!(archive.core_count().unwrap(), 2);
        assert_eq!(archive.core_id_column, "id");

        let rows = rows(&archive);
        assert_eq!(rows[0]["id"], "o1");
        assert_eq!(rows[0]["occurrenceID"], "urn:occ:1");
        assert_eq!(rows[0]["eventID"], "urn:event:1");
        assert_eq!(rows[0]["eventDate"], "2026-01-02");
        assert_eq!(rows[0]["recordedBy"], "Ada");
        assert_eq!(rows[0]["decimalLatitude"], 37.5);
        assert_eq!(rows[1]["id"], "o2");
        assert_eq!(rows[1]["decimalLongitude"], -121.5);

        let columns = columns(&archive);
        assert!(!columns.iter().any(|c| c.ends_with("_pk") || c.ends_with("_fk")), "{columns:?}");
    }

    #[test]
    fn test_reopens_current_package() {
        let package = package_1_0();
        package.open().unwrap();
        let archive = Archive::current(&package.base_dir).unwrap();
        assert_eq!(archive.core_id_column, "id");
        let occurrence = archive.get_occurrence("o1").unwrap();
        assert_eq!(occurrence["multimedia"].as_array().unwrap().len(), 2);
        assert_eq!(occurrence["identifications"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn test_removes_extracted_data_files() {
        let archive = package_1_0().into_archive();
        assert!(archive.storage_dir.join("datapackage.json").exists());
        assert!(archive.storage_dir.join("eml.xml").exists());
        assert!(!archive.storage_dir.join("occurrence.csv").exists());
        assert!(!archive.storage_dir.join("event.csv").exists());
    }

    #[test]
    fn test_fills_taxonomy_from_accepted_identification() {
        let archive = package_1_0().into_archive();
        let rows = rows(&archive);
        // The occurrence's own name wins, but blanks are filled in
        assert_eq!(rows[0]["scientificName"], "Calypte anna");
        assert_eq!(rows[0]["family"], "Trochilidae");
        assert_eq!(rows[0]["identifiedBy"], "Di");
        // This one is only identified through its photo
        assert_eq!(rows[1]["scientificName"], "Pontia protodice");
        assert_eq!(rows[1]["family"], "Pieridae");
    }

    #[test]
    fn test_does_not_fill_taxonomy_from_unaccepted_identification() {
        let descriptor = bare_descriptor(&[
            ("occurrence", "occurrence.csv"),
            ("identification", "identification.csv"),
        ]);
        let archive = Package::new(&[
            ("datapackage.json", &descriptor),
            ("occurrence.csv", "occurrence_pk,sex\no1,male\n"),
            (
                "identification.csv",
                "identification_pk,occurrence_fk,isAcceptedIdentification,family\n\
                 i1,o1,false,Wrongidae\n",
            ),
        ])
        .into_archive();
        assert!(!rows(&archive)[0].contains_key("family"));
        assert_eq!(rows(&archive)[0]["identifications"][0]["family"], "Wrongidae");
    }

    #[test]
    fn test_ignores_identification_of_media_showing_several_occurrences() {
        let descriptor = bare_descriptor(&[
            ("occurrence", "occurrence.csv"),
            ("identification", "identification.csv"),
            ("media", "media.csv"),
            ("occurrence-media", "occurrence-media.csv"),
        ]);
        let archive = Package::new(&[
            ("datapackage.json", &descriptor),
            ("occurrence.csv", "occurrence_pk,organismRemarks\nbird,a\nflower,b\n"),
            (
                "identification.csv",
                "identification_pk,media_fk,isAcceptedIdentification,scientificName\n\
                 i1,m1,true,Calypte anna\n",
            ),
            ("media.csv", "media_pk,accessURI\nm1,https://example.org/a.jpg\n"),
            ("occurrence-media.csv", "media_fk,occurrence_fk\nm1,bird\nm1,flower\n"),
        ])
        .into_archive();
        for row in rows(&archive) {
            assert!(!row.contains_key("scientificName"));
            assert_eq!(row["identifications"], serde_json::json!([]));
            assert_eq!(row["multimedia"].as_array().unwrap().len(), 1);
        }
    }

    #[test]
    fn test_loads_media_in_order_without_duplicates() {
        let package = package_1_0();
        let archive = package.open().unwrap();
        let rows = rows(&archive);
        let media = rows[0]["multimedia"].as_array().unwrap();
        assert_eq!(media.len(), 2);
        assert_eq!(media[0]["identifier"], "photos/z.jpg");
        assert_eq!(media[0]["type"], "StillImage");
        assert_eq!(media[0]["format"], "image/jpeg");
        assert_eq!(media[0]["created"], "2026-01-02");
        assert_eq!(media[0]["license"], "CC0");
        assert_eq!(media[1]["type"], "Sound");

        let photo = archive.get_photo("photos/z.jpg").unwrap();
        assert_eq!(std::fs::read_to_string(photo).unwrap(), "jpeg bytes");
    }

    #[test]
    fn test_reads_keys_from_before_1_0() {
        let descriptor = serde_json::json!({
            "resources": [
                {
                    "name": "occurrence", "path": ["data/occurrence.tsv"],
                    "dialect": {"delimiter": "\t"},
                    "schema": {
                        "fields": [{"name": "occurrenceID"}, {"name": "eventID"}],
                        "primaryKey": ["occurrenceID"],
                        "foreignKeys": [{
                            "fields": ["eventID"],
                            "reference": {"resource": "event", "fields": ["eventID"]}
                        }]
                    }
                },
                // No dialect, so the delimiter has to come from the extension
                {"name": "event", "path": "./data/event.tsv"},
                {"name": "identification", "path": "data/identification.tsv"}
            ]
        })
        .to_string();
        let archive = Package::new(&[
            ("datapackage.json", &descriptor),
            ("data/occurrence.tsv", "occurrenceID\teventID\trecordedBy\no1\te1\tAda, Bo\n"),
            ("data/event.tsv", "eventID\tdecimalLatitude\tlocality\ne1\t1.5\t\"Say \"\"hi\"\"\"\n"),
            (
                "data/identification.tsv",
                "identificationID\tbasedOnOccurrenceID\tisAcceptedIdentification\tgenus\n\
                 i1\to1\tt\tSalmo\n",
            ),
        ])
        .into_archive();
        assert_eq!(archive.core_id_column, "occurrenceID");
        let row = &rows(&archive)[0];
        assert_eq!(row["occurrenceID"], "o1");
        assert_eq!(row["eventID"], "e1");
        assert_eq!(row["recordedBy"], "Ada, Bo");
        assert_eq!(row["locality"], "Say \"hi\"");
        assert_eq!(row["genus"], "Salmo");
    }

    /// GBIF's iNaturalist example has snake_case headers that don't match its
    /// descriptor
    #[test]
    fn test_matches_headers_that_differ_in_case_and_underscores() {
        let descriptor = serde_json::json!({
            "resources": [{
                "name": "occurrence", "path": "occurrence.csv",
                "schema": {
                    "fields": [{"name": "occurrenceID"}, {"name": "scientificName"}],
                    "primaryKey": "occurrenceID"
                }
            }]
        })
        .to_string();
        let archive = Package::new(&[
            ("datapackage.json", &descriptor),
            (
                "occurrence.csv",
                "occurrence_id,scientific_name,vernacular_name\no1,Salmo trutta,brown trout\n",
            ),
        ])
        .into_archive();
        assert_eq!(archive.core_id_column, "occurrenceID");
        assert_eq!(rows(&archive)[0]["scientificName"], "Salmo trutta");
        // Not in the descriptor, but still a term Chuck knows
        assert_eq!(rows(&archive)[0]["vernacularName"], "brown trout");
    }

    #[test]
    fn test_duplicate_event_keys_do_not_duplicate_occurrences() {
        let archive = Package::new(&[
            (
                "datapackage.json",
                &bare_descriptor(&[("occurrence", "occurrence.csv"), ("event", "event.csv")]),
            ),
            ("occurrence.csv", "occurrence_pk,event_fk\no1,e1\n"),
            ("event.csv", "event_pk,locality\ne1,here\ne1,there\n"),
        ])
        .into_archive();
        assert_eq!(archive.core_count().unwrap(), 1);
    }

    #[test]
    fn test_opens_package_without_coordinates() {
        let archive = Package::new(&[
            ("datapackage.json", &bare_descriptor(&[("occurrence", "occurrence.csv")])),
            ("occurrence.csv", "occurrence_pk,sex\no1,male\n"),
        ])
        .into_archive();
        assert_eq!(archive.core_count().unwrap(), 1);
        for zoom in [1, 12] {
            let tile = archive
                .query_tile(-180.0, -90.0, 180.0, 90.0, zoom, SearchParams::default())
                .unwrap();
            assert!(tile.is_empty());
        }
    }

    #[test]
    fn test_maps_occurrences_without_scientific_names() {
        let archive = Package::new(&[
            ("datapackage.json", &bare_descriptor(&[
                ("occurrence", "occurrence.csv"),
                ("event", "event.csv"),
            ])),
            ("occurrence.csv", "occurrence_pk,event_fk\no1,e1\n"),
            ("event.csv", "event_pk,decimalLatitude,decimalLongitude\ne1,1.5,2.5\n"),
        ])
        .into_archive();
        for zoom in [1, 12] {
            let tile = archive
                .query_tile(-180.0, -90.0, 180.0, 90.0, zoom, SearchParams::default())
                .unwrap();
            assert_eq!(tile, vec![("o1".to_string(), 1.5, 2.5, None)]);
        }
    }

    #[test]
    fn test_rejects_package_without_occurrences_and_keeps_current_archive() {
        let package = package_1_0();
        package.open().unwrap();
        let other = package.path.with_file_name("other.zip");
        write_zip(&other, &[
            ("datapackage.json", &bare_descriptor(&[("event", "event.csv")])),
            ("event.csv", "event_pk\ne1\n"),
        ]);
        let result = Archive::open(&other, &package.base_dir, |_| {});
        assert!(matches!(result, Err(ChuckError::NoOccurrencesInDataPackage(_))));
        assert_eq!(Archive::current(&package.base_dir).unwrap().core_count().unwrap(), 2);
    }

    #[test]
    fn test_rejects_missing_or_unsafe_occurrence_file() {
        for path in ["missing.csv", "../occurrence.csv", "https://example.org/occurrence.csv"] {
            let package = Package::new(&[(
                "datapackage.json",
                &bare_descriptor(&[("occurrence", path)]),
            )]);
            let result = package.open();
            assert!(matches!(result, Err(ChuckError::InvalidDataPackage(_))), "{path}");
            assert!(!package.base_dir.exists(), "{path}");
        }
    }

    #[test]
    fn test_ignores_missing_optional_table() {
        let archive = Package::new(&[
            ("datapackage.json", &bare_descriptor(&[
                ("occurrence", "occurrence.csv"),
                ("event", "event.csv"),
            ])),
            ("occurrence.csv", "occurrence_pk,sex\no1,male\n"),
        ])
        .into_archive();
        assert_eq!(archive.core_count().unwrap(), 1);
    }

    #[test]
    fn test_ignores_optional_tables_it_cannot_parse() {
        let descriptor = r#"{"resources": [
            {"name": "occurrence", "path": "occurrence.csv"},
            {
                "name": "media", "path": "media.csv",
                "schema": {"fields": [], "foreignKeys": [{"fields": "agent_fk"}]}
            },
            {"name": "comment", "path": "../comment.csv"}
        ]}"#;
        let archive = Package::new(&[
            ("datapackage.json", descriptor),
            ("occurrence.csv", "occurrence_pk,sex\no1,male\n"),
            ("media.csv", "media_pk,occurrence_fk\nm1,o1\n"),
        ])
        .into_archive();
        assert_eq!(rows(&archive)[0]["sex"], "male");
    }

    #[test]
    fn test_groups_occurrences_when_media_have_no_urls() {
        let archive = Package::new(&[
            ("datapackage.json", &bare_descriptor(&[
                ("occurrence", "occurrence.csv"),
                ("media", "media.csv"),
                ("occurrence-media", "occurrence-media.csv"),
            ])),
            ("occurrence.csv", "occurrence_pk,sex\no1,male\n"),
            ("media.csv", "media_pk,caption\nm1,A bird\n"),
            ("occurrence-media.csv", "media_fk,occurrence_fk\nm1,o1\n"),
        ])
        .into_archive();
        assert_eq!(rows(&archive)[0]["multimedia"][0]["description"], "A bird");

        let groups =
            archive.aggregate_by_field("sex", &SearchParams::default(), None).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].value.as_deref(), Some("male"));
        assert_eq!(groups[0].photo_url, None);
    }

    #[test]
    fn test_only_offers_columns_that_can_be_searched() {
        let archive = Package::new(&[
            ("datapackage.json", &bare_descriptor(&[
                ("event", "event.csv"),
                ("occurrence", "occurrence.csv"),
            ])),
            ("event.csv", "event_pk,eventCategory,eventDate\ne1,occurrence,2026-01-02\n"),
            ("occurrence.csv", "occurrence_pk,event_fk,sex\no1,e1,male\n"),
        ])
        .into_archive();
        let columns = columns(&archive);
        assert!(!columns.contains(&"eventCategory".to_string()));
        assert!(columns.contains(&"eventDate".to_string()));
        let core_id_column = archive.info().unwrap().core_id_column;
        assert!(columns.contains(&core_id_column));
        // It should still be visible in the occurrence's details
        assert_eq!(archive.get_occurrence("o1").unwrap()["eventCategory"], "occurrence");
    }

    #[test]
    fn test_finds_media_with_relative_paths() {
        let archive = Package::new(&[
            ("datapackage.json", &bare_descriptor(&[("occurrence", "occurrence.csv")])),
            ("occurrence.csv", "occurrence_pk,sex\no1,male\n"),
            ("photos/1.jpg", "one"),
            ("./photos/2.jpg", "two"),
        ])
        .into_archive();
        for (path, content) in [("./photos/1.jpg", "one"), ("./photos/2.jpg", "two")] {
            let photo = archive.get_photo(path).unwrap();
            assert_eq!(std::fs::read_to_string(photo).unwrap(), content);
        }
    }

    #[test]
    fn test_prefers_dwca_when_both_descriptors_exist() {
        let archive = Package::new(&[
            ("datapackage.json", &bare_descriptor(&[("event", "event.csv")])),
            ("meta.xml", "<archive><core><files><location>occurrence.csv</location></files>\
                </core></archive>"),
            ("occurrence.csv", "occurrenceID,sex\no1,male\n"),
        ])
        .into_archive();
        assert_eq!(archive.core_id_column, "occurrenceID");
    }

    #[test]
    fn test_reads_tables_without_headers_split_across_files() {
        let descriptor = serde_json::json!({
            "resources": [{
                "name": "occurrence", "path": ["1.csv", "2.csv"],
                "dialect": {"header": false, "delimiter": ";", "quoteChar": "'"},
                "schema": {
                    "fields": [{"name": "occurrence_pk"}, {"name": "sex"}],
                    "primaryKey": "occurrence_pk"
                }
            }]
        })
        .to_string();
        let archive = Package::new(&[
            ("datapackage.json", &format!("\u{FEFF}{descriptor}")),
            ("1.csv", "o1;'male; probably'\n"),
            ("2.csv", "o2;female\n"),
        ])
        .into_archive();
        let rows = rows(&archive);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["sex"], "male; probably");
        assert_eq!(rows[1]["id"], "o2");
    }

    #[test]
    fn test_reads_modified_assertions() {
        let descriptor = bare_descriptor(&[
            ("occurrence", "occurrence.csv"),
            ("occurrence-assertion", "occurrence-assertion.csv"),
        ]);
        let archive = Package::new(&[
            ("datapackage.json", &descriptor),
            ("occurrence.csv", "occurrence_pk\no1\no2\n"),
            (
                "occurrence-assertion.csv",
                "occurrence_fk,assertionType,assertionTypeIRI,assertionValue\n\
                 o1,modified,http://purl.org/dc/terms/modified,2026-01-02T03:04:05Z\n\
                 o2,modified,https://example.org/habitat-modified,yes\n",
            ),
        ])
        .into_archive();
        let modified = |id: &str| archive.get_occurrence(id).unwrap()["modified"].clone();
        assert_eq!(modified("o1"), "2026-01-02T03:04:05Z");
        assert_eq!(modified("o2"), serde_json::Value::Null, "it isn't about the record");
    }

    #[test]
    fn test_reads_licenses_captivity_and_comments() {
        let descriptor = bare_descriptor(&[
            ("event", "event.csv"),
            ("occurrence", "occurrence.csv"),
            ("usage-policy", "usage-policy.csv"),
            ("event-usage-policy", "event-usage-policy.csv"),
            ("occurrence-assertion", "occurrence-assertion.csv"),
            ("comment", "comment.csv"),
        ]);
        let archive = Package::new(&[
            ("datapackage.json", &descriptor),
            ("event.csv", "event_pk\ne1\ne2\n"),
            ("occurrence.csv", "occurrence_pk,event_fk\no1,e1\no2,e2\n"),
            ("usage-policy.csv", "usagePolicy_pk,license\np1,cc-by\np2,cc0\n"),
            ("event-usage-policy.csv", "event_fk,usagePolicy_fk\ne1,p1\ne1,p2\n"),
            (
                "occurrence-assertion.csv",
                "occurrence_fk,assertionType,assertionValue\n\
                 o1,wing length,12\no1,captive,true\no2,wing length,13\n",
            ),
            ("comment.csv", "occurrence_fk,text,author\no1,Nice,kim\no1,Thanks,jo\n"),
        ])
        .into_archive();

        let rows = rows(&archive);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["license"], "cc-by | cc0");
        assert_eq!(rows[1]["license"], serde_json::Value::Null);
        let occurrence = archive.get_occurrence("o1").unwrap();
        assert_eq!(occurrence["captive"], true);
        assert_eq!(occurrence["comments"][0]["text"], "Nice");
        assert_eq!(occurrence["comments"][1]["author"], "jo");
        assert_eq!(archive.get_occurrence("o2").unwrap()["comments"], serde_json::json!([]));
    }

    /// A package Chuck writes should look the same as the equivalent DwC-A,
    /// apart from what data packages have no place for
    #[tokio::test]
    async fn test_reads_what_chuck_writes() {
        use chuck_core::darwin_core::{ArchiveBuilder, Metadata, Occurrence};
        use chuck_core::downloader::{
            convert_to_comments, convert_to_identifications, convert_to_photo_multimedia,
        };
        use chuck_core::{ArchiveFormat, DwcaExtension};

        let observation: inaturalist::models::Observation =
            serde_json::from_value(serde_json::json!({
                "id": 1,
                "taxon": {"id": 3, "name": "Aus bus", "rank": "species", "ancestor_ids": [2, 3]},
                "user": {"id": 5, "login": "kim"},
                "observed_on": "2026-01-02",
                "description": "One\ntwo, \"three\"",
                "geojson": {"type": "Point", "coordinates": [-122.5, 37.5]},
                "public_positional_accuracy": 10,
                "license_code": "cc-by",
                "captive": true,
                "updated_at": "2026-01-03T04:05:06-08:00",
                "photos": [{"id": 7, "url": "https://example.org/square.jpg"}],
                "identifications": [{"id": 8, "taxon": {"id": 3, "name": "Aus bus"}}],
                "comments": [{"id": 9, "body": "Nice"}],
            }))
            .unwrap();
        let taxa = serde_json::from_value(serde_json::json!({
            "2": {"id": 2, "name": "Animalia", "rank": "kingdom"},
            "3": {"id": 3, "name": "Aus bus", "rank": "species"},
        }))
        .unwrap();
        let observations = [observation];
        let extensions = vec![
            DwcaExtension::SimpleMultimedia,
            DwcaExtension::Identifications,
            DwcaExtension::Comments,
        ];

        let temp = tempfile::tempdir().unwrap();
        let mut results = Vec::new();
        for format in [ArchiveFormat::DwcA, ArchiveFormat::DwcDp] {
            let path = temp.path().join(format!("{format:?}.zip"));
            let mut builder = ArchiveBuilder::with_format(
                format, extensions.clone(), Metadata::default(), &path,
            )
            .unwrap();
            let occurrence = Occurrence::from((&observations[0], &taxa));
            let id = occurrence.occurrence_id.clone();
            builder.add_occurrences(&[occurrence]).await.unwrap();
            let photos = Default::default();
            builder
                .add_multimedia(&convert_to_photo_multimedia(&observations, &photos))
                .await
                .unwrap();
            builder
                .add_identifications(&convert_to_identifications(&observations, &taxa))
                .await
                .unwrap();
            builder.add_comments(&convert_to_comments(&observations)).await.unwrap();
            builder.build().await.unwrap();

            let base_dir = temp.path().join(format!("{format:?}"));
            let archive = Archive::open(&path, &base_dir, |_| {}).unwrap();
            assert_eq!(archive.format, format);
            results.push(archive.get_occurrence(&id).unwrap());
        }

        let [dwca, dwcdp] = &results[..] else { panic!("expected two results") };
        for (key, value) in dwca {
            match key.as_str() {
                "basisOfRecord" | "taxonomicStatus" => {
                    assert!(!dwcdp.contains_key(key))
                }
                "multimedia" | "identifications" | "comments" => {}
                "license" => {
                    assert_eq!(value, "cc-by");
                    assert_eq!(dwcdp[key], "https://creativecommons.org/licenses/by/4.0/");
                }
                _ => assert_eq!(dwcdp.get(key), Some(value), "{key} differs"),
            }
        }
        for key in ["type", "identifier", "references", "license", "rightsHolder"] {
            assert_eq!(dwcdp["multimedia"][0][key], dwca["multimedia"][0][key]);
        }
        for key in ["identifier", "text"] {
            assert_eq!(dwcdp["comments"][0][key], dwca["comments"][0][key]);
        }
        let identifications = dwcdp["identifications"].as_array().unwrap();
        assert_eq!(identifications.len(), 2);
        assert_eq!(identifications[0]["isAcceptedIdentification"], "true");
        assert_eq!(identifications[0]["identifiedBy"], "iNaturalist");
        assert_eq!(identifications[1]["scientificName"], "Aus bus");
    }

    #[test]
    fn test_info_reports_format() {
        let info = serde_json::to_value(package_1_0().into_archive().info().unwrap()).unwrap();
        assert_eq!(info["format"], "dwcdp");
    }
}
