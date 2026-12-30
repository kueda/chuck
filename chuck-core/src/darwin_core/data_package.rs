//! Writes the tables of a Darwin Core Data Package (DwC-DP,
//! https://dwc.tdwg.org/dp/)
//!
//! Some of what goes in a Darwin Core Archive has no place in DwC-DP 1.0, so
//! these get left out: basisOfRecord, taxonomicStatus (of occurrences and
//! identifications), higherClassification, accessRights, and the creator and
//! publisher of media.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::{json, Value};
use zip::write::{FileOptions, ZipWriter};

use super::archive::ArchiveTables;
use super::{Audiovisual, Comment, Identification, Metadata, Multimedia, Occurrence};
use crate::DwcaExtension;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub const DESCRIPTOR_FILENAME: &str = "datapackage.json";

const PROFILE: &str = "https://rs.tdwg.org/dwc-dp/1.0/dwc-dp-profile.json";

/// Definitions of the tables Chuck writes, in the order they get written. All
/// but `comment` come from https://rs.tdwg.org/dwc-dp/1.0/table-schemas/, minus
/// the fields Chuck has no data for.
static SCHEMAS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("data_package_tables.json"))
        .expect("data_package_tables.json should be an array")
});

/// Explains where the accepted identification of each observation came from
const OBSERVATION_TAXON_REMARKS: &str = "iNaturalist Observation Taxon, based on the community's \
    identifications or the observer's own choice";

/// iNat's term for observations of captive or cultivated organisms
const CAPTIVE_IRI: &str = "https://www.inaturalist.org/terms/captive";

/// The term media tables use for when a record last changed
const MODIFIED_IRI: &str = "http://purl.org/dc/terms/modified";

/// The coordinateUncertaintyInMeters that DwC-DP allows. The most is half of
/// Earth's circumference.
const VALID_UNCERTAINTY: RangeInclusive<f64> = 1.0..=20_037_509.0;

/// A row's values by column name
type Row = HashMap<&'static str, String>;

struct Table {
    schema: &'static Value,
    columns: Vec<&'static str>,
    writer: csv::Writer<File>,
    path: PathBuf,
}

impl Table {
    fn create(schema: &'static Value, dir: &Path) -> Result<Self> {
        let columns = columns(schema);
        let path = dir.join(filename(schema));
        let mut writer = csv::Writer::from_path(&path)?;
        writer.write_record(&columns)?;
        Ok(Self { schema, columns, writer, path })
    }

    /// Writes the values this table has columns for
    fn write(&mut self, row: &Row) -> Result<()> {
        self.writer.write_record(
            self.columns.iter().map(|column| row.get(column).map_or("", |v| v.as_str())),
        )?;
        Ok(())
    }
}

fn columns(schema: &Value) -> Vec<&str> {
    schema["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|field| field["name"].as_str())
        .collect()
}

fn filename(schema: &Value) -> String {
    format!("{}.csv", schema["name"].as_str().unwrap_or_default())
}

/// Which column of each table's CSV says what its rows belong to. That's the
/// observation where possible, so all of an observation's rows can be replaced
/// when it's updated, or the table's own key where rows can be shared.
pub(crate) fn id_columns() -> HashMap<String, usize> {
    SCHEMAS
        .iter()
        .filter_map(|schema| {
            let column = match schema["name"].as_str()? {
                "event" => "event_pk",
                "occurrence" => "occurrence_pk",
                "event-usage-policy" => "event_fk",
                "media" => "media_pk",
                "usage-policy" => "usagePolicy_pk",
                _ => "occurrence_fk",
            };
            let index = columns(schema).iter().position(|name| *name == column)?;
            Some((filename(schema), index))
        })
        .collect()
}

pub(super) struct DataPackageTables {
    tables: Vec<Table>,
    extensions: Vec<DwcaExtension>,
    /// Photos can belong to several observations but should only be listed once
    media_keys: HashSet<String>,
    licenses: HashSet<String>,
}

impl DataPackageTables {
    pub fn new(extensions: Vec<DwcaExtension>, dir: &Path) -> Result<Self> {
        let tables = SCHEMAS
            .iter()
            .filter(|schema| match schema["name"].as_str() {
                Some("media" | "occurrence-media") => {
                    extensions.contains(&DwcaExtension::SimpleMultimedia)
                        || extensions.contains(&DwcaExtension::Audiovisual)
                }
                Some("comment") => extensions.contains(&DwcaExtension::Comments),
                _ => true,
            })
            .map(|schema| Table::create(schema, dir))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self { tables, extensions, media_keys: HashSet::new(), licenses: HashSet::new() })
    }

    fn write(&mut self, table: &str, row: &Row) -> Result<()> {
        self.tables
            .iter_mut()
            .find(|t| t.schema["name"] == table)
            .ok_or_else(|| format!("No {table} table"))?
            .write(row)
    }

    fn flush(&mut self) -> Result<()> {
        for table in &mut self.tables {
            table.writer.flush()?;
        }
        Ok(())
    }

    fn add_media(&mut self, key: String, occurrence_id: &str, mut row: Row) -> Result<()> {
        self.write(
            "occurrence-media",
            &Row::from([("media_fk", key.clone()), ("occurrence_fk", occurrence_id.to_string())]),
        )?;
        if self.media_keys.insert(key.clone()) {
            row.insert("media_pk", key.clone());
            row.insert("mediaID", key);
            if let Some(license) = row.get_mut("license") {
                *license = license_url(license);
            }
            self.write("media", &row)?;
        }
        Ok(())
    }

    fn descriptor(&self, metadata: &Metadata) -> Value {
        let resources: Vec<Value> = self
            .tables
            .iter()
            .map(|table| {
                json!({
                    "name": table.schema["name"],
                    "path": filename(table.schema),
                    "profile": "tabular-data-resource",
                    "format": "csv",
                    "mediatype": "text/csv",
                    "encoding": "utf-8",
                    "schema": table.schema,
                })
            })
            .collect();
        let mut descriptor = json!({
            "profile": PROFILE,
            "title": super::meta::DATA_PACKAGE_TITLE,
            "created": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "resources": resources,
        });
        if !metadata.abstract_lines.is_empty() {
            descriptor["description"] = json!(metadata.abstract_lines.join("\n"));
        }
        descriptor
    }
}

/// Names a record's values
fn row(headers: Vec<&'static str>, values: Vec<String>) -> Row {
    headers.into_iter().zip(values).collect()
}

/// Where to read the license that an iNat license code stands for. These are the
/// links and versions iNat uses. Unknown codes stay as they are.
fn license_url(code: &str) -> String {
    match code.to_lowercase().as_str() {
        "cc0" => "https://creativecommons.org/publicdomain/zero/1.0/".to_string(),
        "pd" => "https://en.wikipedia.org/wiki/Public_domain".to_string(),
        "gfdl" => "https://www.gnu.org/copyleft/fdl.html".to_string(),
        lowercase => match lowercase.strip_prefix("cc-") {
            Some(terms) => format!("https://creativecommons.org/licenses/{terms}/4.0/"),
            None => code.to_string(),
        },
    }
}

/// The closest value in https://dwc.tdwg.org/doe/. iNat's captive also means
/// cultivated, so this assumes that plants are cultivated and that everything
/// else is captive. There's no value for organisms that are just wild.
fn degree_of_establishment(occurrence: &Occurrence) -> Option<&'static str> {
    if occurrence.captive != Some(true) {
        return None;
    }
    match occurrence.kingdom.as_deref()? {
        "Plantae" => Some("cultivated"),
        _ => Some("captive"),
    }
}

impl ArchiveTables for DataPackageTables {
    fn add_occurrences(&mut self, occurrences: &[Occurrence]) -> Result<()> {
        for occurrence in occurrences {
            let id = &occurrence.occurrence_id;
            let mut row = row(Occurrence::csv_headers(), occurrence.to_csv_record());
            // An iNat observation is both an event and an occurrence, so they
            // share an ID
            row.insert("event_pk", id.clone());
            row.insert("event_fk", id.clone());
            row.insert("occurrence_pk", id.clone());
            row.insert("occurrence_fk", id.clone());
            row.insert("eventCategory", "occurrence".to_string());
            row.insert("occurrenceStatus", "detected".to_string());
            if occurrence
                .coordinate_uncertainty_in_meters
                .is_some_and(|value| !VALID_UNCERTAINTY.contains(&value))
            {
                row.remove("coordinateUncertaintyInMeters");
            }
            if let Some(degree) = degree_of_establishment(occurrence) {
                row.insert("degreeOfEstablishment", degree.to_string());
            }
            self.write("event", &row)?;
            self.write("occurrence", &row)?;

            // Higher taxa can only go in an identification, so this adds one
            // for iNat's Observation Taxon. No single person made it, so it's
            // attributed to iNat.
            if occurrence.scientific_name.is_some() {
                row.insert("identification_pk", format!("{id}#observation-taxon"));
                row.insert("identifiedBy", "iNaturalist".to_string());
                row.insert("identifiedByID", "https://www.inaturalist.org".to_string());
                row.insert("identificationRemarks", OBSERVATION_TAXON_REMARKS.to_string());
                row.insert("isAcceptedIdentification", "true".to_string());
                self.write("identification", &row)?;
            }
            // degreeOfEstablishment is only our best guess, so this has what
            // iNat says, including when it isn't captive
            if let Some(captive) = occurrence.captive {
                row.insert("assertionType", "captive".to_string());
                row.insert("assertionTypeIRI", CAPTIVE_IRI.to_string());
                row.insert("assertionValue", captive.to_string());
                self.write("occurrence-assertion", &row)?;
            }
            // Occurrences have no modified column, but this lets others find
            // the ones that have changed on iNat since
            if let Some(modified) = &occurrence.modified {
                row.insert("assertionType", "modified".to_string());
                row.insert("assertionTypeIRI", MODIFIED_IRI.to_string());
                row.insert("assertionValue", modified.clone());
                self.write("occurrence-assertion", &row)?;
            }
            if let Some(code) = occurrence.license.as_ref().filter(|l| !l.is_empty()) {
                let license = license_url(code);
                row.insert("license", license.clone());
                row.insert("usagePolicy_pk", license.clone());
                row.insert("usagePolicy_fk", license.clone());
                self.write("event-usage-policy", &row)?;
                if self.licenses.insert(license) {
                    self.write("usage-policy", &row)?;
                }
            }
        }
        self.flush()
    }

    fn add_multimedia(&mut self, multimedia: &[Multimedia]) -> Result<()> {
        for media in multimedia {
            let Some(key) = media.references.clone().or_else(|| media.identifier.clone()) else {
                continue;
            };
            let mut row = row(Multimedia::csv_headers(), media.to_csv_record());
            row.insert("mediaType", media.r#type.clone().unwrap_or_default());
            row.insert("accessURI", media.identifier.clone().unwrap_or_default());
            row.insert("furtherInformationURL", media.references.clone().unwrap_or_default());
            row.insert("owner", media.rights_holder.clone().unwrap_or_default());
            self.add_media(key, &media.occurrence_id, row)?;
        }
        self.flush()
    }

    fn add_audiovisual(&mut self, audiovisual: &[Audiovisual]) -> Result<()> {
        // There's only one kind of media table, so when both extensions are
        // enabled the multimedia records, which include sounds, fill it
        if self.extensions.contains(&DwcaExtension::SimpleMultimedia) {
            return Ok(());
        }
        for media in audiovisual {
            let Some(key) = media.identifier.clone().or_else(|| media.access_uri.clone()) else {
                continue;
            };
            let mut row = row(Audiovisual::csv_headers(), media.to_csv_record());
            row.insert("mediaType", media.r#type.clone().unwrap_or_default());
            row.insert(
                "furtherInformationURL",
                media.attribution_link_url.clone().unwrap_or_default(),
            );
            row.insert("license", media.rights.clone().unwrap_or_default());
            self.add_media(key, &media.occurrence_id, row)?;
        }
        self.flush()
    }

    fn add_identifications(&mut self, identifications: &[Identification]) -> Result<()> {
        for identification in identifications {
            let mut row = row(Identification::csv_headers(), identification.to_csv_record());
            let id = identification.identification_id.as_deref().unwrap_or_default();
            row.insert(
                "identification_pk",
                format!("https://www.inaturalist.org/identifications/{id}"),
            );
            row.insert("occurrence_fk", identification.occurrence_id.clone());
            // There's no identificationCurrent
            if identification.identification_current == Some(false) {
                row.insert("identificationVerificationStatus", "withdrawn".to_string());
            }
            self.write("identification", &row)?;
        }
        self.flush()
    }

    fn add_comments(&mut self, comments: &[Comment]) -> Result<()> {
        for comment in comments {
            let mut row = row(Comment::csv_headers(), comment.to_csv_record());
            row.insert("occurrence_fk", comment.occurrence_id.clone());
            self.write("comment", &row)?;
        }
        self.flush()
    }

    fn finish(
        self: Box<Self>,
        zip: &mut ZipWriter<File>,
        options: FileOptions<()>,
        metadata: &Metadata,
    ) -> Result<()> {
        zip.start_file(DESCRIPTOR_FILENAME, options)?;
        zip.write_all(serde_json::to_string_pretty(&self.descriptor(metadata))?.as_bytes())?;
        for mut table in self.tables {
            table.writer.flush()?;
            zip.start_file(filename(table.schema), options)?;
            std::io::copy(&mut File::open(&table.path)?, zip)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use inaturalist::models::{
        Comment as InatComment, Identification as InatIdentification, Observation, ObservationTaxon,
        Photo, ShowTaxon, User,
    };

    use super::*;
    use crate::darwin_core::ArchiveBuilder;
    use crate::downloader::{
        convert_to_comments, convert_to_identifications, convert_to_photo_multimedia,
    };
    use crate::ArchiveFormat;

    const ALL: [DwcaExtension; 3] = [
        DwcaExtension::SimpleMultimedia,
        DwcaExtension::Identifications,
        DwcaExtension::Comments,
    ];

    fn observation(id: i32) -> Observation {
        Observation {
            id: Some(id),
            taxon: Some(Box::new(ObservationTaxon {
                id: Some(3),
                name: Some("Aus bus".to_string()),
                rank: Some("species".to_string()),
                ancestor_ids: Some(vec![1, 3]),
                ..Default::default()
            })),
            user: Some(Box::new(User { login: Some("kim".to_string()), ..Default::default() })),
            captive: Some(false),
            license_code: Some("cc-by".to_string()),
            public_positional_accuracy: Some(0),
            photos: Some(vec![Photo {
                id: Some(7),
                url: Some("https://example.org/7/square.jpg".to_string()),
                license_code: Some("cc0".to_string()),
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    fn taxa() -> HashMap<i32, ShowTaxon> {
        [(1, "Animalia", "kingdom"), (2, "Plantae", "kingdom"), (3, "Aus bus", "species")]
            .into_iter()
            .map(|(id, name, rank)| {
                let taxon = ShowTaxon {
                    id: Some(id),
                    name: Some(name.to_string()),
                    rank: Some(rank.to_string()),
                    ..Default::default()
                };
                (id, taxon)
            })
            .collect()
    }

    /// A finished package's files
    struct Package(HashMap<String, String>);

    impl Package {
        async fn write(observations: &[Observation], extensions: &[DwcaExtension]) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("package.zip");
            let metadata = Metadata {
                abstract_lines: vec!["All of it".to_string()],
                inat_query: Some("user_id=kim".to_string()),
            };
            let mut builder = ArchiveBuilder::with_format(
                ArchiveFormat::DwcDp,
                extensions.to_vec(),
                metadata,
                &path,
            )
            .unwrap();
            let taxa = taxa();
            let occurrences: Vec<Occurrence> =
                observations.iter().map(|o| Occurrence::from((o, &taxa))).collect();
            builder.add_occurrences(&occurrences).await.unwrap();
            if extensions.contains(&DwcaExtension::SimpleMultimedia) {
                let media = convert_to_photo_multimedia(observations, &HashMap::new());
                builder.add_multimedia(&media).await.unwrap();
            }
            if extensions.contains(&DwcaExtension::Identifications) {
                let identifications = convert_to_identifications(observations, &taxa);
                builder.add_identifications(&identifications).await.unwrap();
            }
            if extensions.contains(&DwcaExtension::Comments) {
                builder.add_comments(&convert_to_comments(observations)).await.unwrap();
            }
            builder.build().await.unwrap();

            let mut zip = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
            let files = (0..zip.len())
                .map(|i| {
                    let file = zip.by_index(i).unwrap();
                    (file.name().to_string(), std::io::read_to_string(file).unwrap())
                })
                .collect();
            Self(files)
        }

        fn descriptor(&self) -> Value {
            serde_json::from_str(&self.0[DESCRIPTOR_FILENAME]).unwrap()
        }

        fn table_names(&self) -> Vec<String> {
            self.descriptor()["resources"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["name"].as_str().unwrap().to_string())
                .collect()
        }

        fn rows(&self, table: &str) -> Vec<HashMap<String, String>> {
            csv::Reader::from_reader(self.0[&format!("{table}.csv")].as_bytes())
                .deserialize()
                .collect::<csv::Result<_>>()
                .unwrap()
        }
    }

    const ID: &str = "https://www.inaturalist.org/observations/1";

    #[tokio::test]
    async fn test_tables_match_descriptor() {
        let package = Package::write(&[observation(1)], &ALL).await;
        let descriptor = package.descriptor();
        assert_eq!(descriptor["profile"], PROFILE);
        assert_eq!(descriptor["description"], "All of it");
        assert_eq!(
            package.table_names(),
            [
                "event", "occurrence", "identification", "media", "occurrence-media",
                "occurrence-assertion", "usage-policy", "event-usage-policy", "comment",
            ]
        );
        for resource in descriptor["resources"].as_array().unwrap() {
            let fields: Vec<&str> = resource["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["name"].as_str().unwrap())
                .collect();
            let contents = &package.0[resource["path"].as_str().unwrap()];
            assert_eq!(contents.lines().next().unwrap(), fields.join(","));
        }
    }

    /// What the 1.0 profile requires beyond a plain data package
    #[test]
    fn test_schemas_have_what_the_profile_requires() {
        for schema in SCHEMAS.iter() {
            for field in schema["fields"].as_array().unwrap() {
                for key in ["name", "title", "description", "type"] {
                    assert!(field[key].is_string(), "{key} missing from {field}");
                }
                assert!(field["dcterms:isVersionOf"].as_str().unwrap().starts_with("http"));
            }
        }
    }

    #[tokio::test]
    async fn test_references_resolve_and_keys_are_unique() {
        // The same photo in two observations
        let package = Package::write(&[observation(2), observation(1)], &ALL).await;
        for resource in package.descriptor()["resources"].as_array().unwrap() {
            let table = resource["name"].as_str().unwrap();
            let rows = package.rows(table);
            assert!(!rows.is_empty() || table == "comment", "{table} is empty");
            if let Some(key) = resource["schema"]["primaryKey"].as_str() {
                let keys: HashSet<&String> = rows.iter().map(|r| &r[key]).collect();
                assert_eq!(keys.len(), rows.len(), "{table} has duplicate keys");
            }
            for key in resource["schema"]["foreignKeys"].as_array().into_iter().flatten() {
                let referenced = package.rows(key["reference"]["resource"].as_str().unwrap());
                let referenced: HashSet<&String> = referenced
                    .iter()
                    .map(|r| &r[key["reference"]["fields"].as_str().unwrap()])
                    .collect();
                for row in &rows {
                    let value = &row[key["fields"].as_str().unwrap()];
                    assert!(referenced.contains(value), "{table} refers to missing {value}");
                }
            }
        }
        assert_eq!(package.rows("media").len(), 1);
        assert_eq!(package.rows("occurrence-media").len(), 2);
    }

    #[tokio::test]
    async fn test_observation_becomes_event_and_occurrence() {
        let package = Package::write(&[observation(1)], &[]).await;
        let event = &package.rows("event")[0];
        assert_eq!(event["event_pk"], ID);
        assert_eq!(event["eventCategory"], "occurrence");
        assert_eq!(event["recordedBy"], "kim");
        assert_eq!(event["coordinateUncertaintyInMeters"], "", "zero isn't valid");
        let occurrence = &package.rows("occurrence")[0];
        assert_eq!(occurrence["occurrence_pk"], ID);
        assert_eq!(occurrence["occurrenceID"], ID);
        assert_eq!(occurrence["event_fk"], ID);
        assert_eq!(occurrence["occurrenceStatus"], "detected");
        assert_eq!(occurrence["scientificName"], "Aus bus");
    }

    #[tokio::test]
    async fn test_details_without_occurrence_columns_go_in_other_tables() {
        let package = Package::write(&[observation(1)], &[]).await;
        let identification = &package.rows("identification")[0];
        assert_eq!(identification["isAcceptedIdentification"], "true");
        assert_eq!(identification["scientificName"], "Aus bus");
        assert_eq!(identification["kingdom"], "Animalia");
        let assertion = &package.rows("occurrence-assertion")[0];
        assert_eq!(assertion["assertionType"], "captive");
        assert_eq!(assertion["assertionTypeIRI"], "https://www.inaturalist.org/terms/captive");
        assert_eq!(assertion["assertionValue"], "false");
        let policy = &package.rows("usage-policy")[0];
        assert_eq!(policy["license"], "https://creativecommons.org/licenses/by/4.0/");
        assert_eq!(
            package.rows("event-usage-policy")[0]["usagePolicy_fk"], policy["usagePolicy_pk"],
        );
    }

    #[tokio::test]
    async fn test_leaves_out_invalid_coordinate_uncertainty() {
        for (accuracy, expected) in [
            (0, ""),
            (1, "1"),
            (20_037_509, "20037509"),
            (20_037_510, ""),
        ] {
            let mut observation = observation(1);
            observation.public_positional_accuracy = Some(accuracy);
            let package = Package::write(&[observation], &[]).await;
            assert_eq!(package.rows("event")[0]["coordinateUncertaintyInMeters"], expected);
        }
    }

    #[tokio::test]
    async fn test_modified_is_an_assertion() {
        let mut modified = observation(1);
        modified.updated_at = Some("2026-01-02T03:04:05-08:00".to_string());
        let package = Package::write(&[modified, observation(2)], &[]).await;
        let assertions = package.rows("occurrence-assertion");
        assert_eq!(assertions.len(), 3, "both have captive, but only one has modified");
        let assertion = assertions.iter().find(|a| a["assertionType"] == "modified").unwrap();
        assert_eq!(assertion["occurrence_fk"], ID);
        assert_eq!(assertion["assertionTypeIRI"], "http://purl.org/dc/terms/modified");
        assert_eq!(assertion["assertionValue"], "2026-01-02T03:04:05-08:00");
    }

    #[tokio::test]
    async fn test_degree_of_establishment() {
        for (captive, kingdom_id, expected) in [
            (Some(true), Some(2), "cultivated"),
            (Some(true), Some(1), "captive"),
            // Can't tell which it is
            (Some(true), None, ""),
            // There's no value for wild
            (Some(false), Some(2), ""),
            (None, Some(1), ""),
        ] {
            let mut observation = observation(1);
            observation.captive = captive;
            observation.taxon.as_mut().unwrap().ancestor_ids =
                Some(kingdom_id.into_iter().chain([3]).collect());
            let package = Package::write(&[observation], &[]).await;
            assert_eq!(
                package.rows("occurrence")[0]["degreeOfEstablishment"], expected,
                "captive {captive:?}, kingdom {kingdom_id:?}",
            );
            let assertions = package.rows("occurrence-assertion");
            assert_eq!(
                assertions.first().map(|a| a["assertionValue"].clone()),
                captive.map(|c| c.to_string()),
            );
        }
    }

    #[tokio::test]
    async fn test_observation_taxon_is_attributed_to_inat() {
        let package = Package::write(&[observation(1)], &[]).await;
        let identification = &package.rows("identification")[0];
        assert_eq!(identification["identification_pk"], format!("{ID}#observation-taxon"));
        assert_eq!(identification["identifiedBy"], "iNaturalist");
        assert_eq!(identification["identifiedByID"], "https://www.inaturalist.org");
        assert_eq!(
            identification["identificationRemarks"],
            "iNaturalist Observation Taxon, based on the community's identifications or the \
             observer's own choice",
        );
    }

    /// iNat sometimes uses an empty string when there's no license
    #[tokio::test]
    async fn test_blank_licenses_are_not_policies() {
        let mut observation = observation(1);
        observation.license_code = Some(String::new());
        let package = Package::write(&[observation], &[]).await;
        assert!(package.rows("usage-policy").is_empty());
        assert!(package.rows("event-usage-policy").is_empty());
    }

    #[tokio::test]
    async fn test_media() {
        let package = Package::write(&[observation(1)], &ALL).await;
        let media = &package.rows("media")[0];
        assert_eq!(media["media_pk"], "http://www.inaturalist.org/photos/7");
        assert_eq!(media["mediaType"], "StillImage");
        assert_eq!(media["accessURI"], "https://example.org/7/original.jpg");
        assert_eq!(media["owner"], "kim");
        assert_eq!(media["license"], "https://creativecommons.org/publicdomain/zero/1.0/");
    }

    #[tokio::test]
    async fn test_audiovisual_license() {
        let observation = observation(1);
        let photo = observation.photos.as_ref().unwrap()[0].clone();
        let media = Audiovisual::from((&photo, ID, &observation, &HashMap::new()));
        let dir = tempfile::tempdir().unwrap();
        let mut tables =
            DataPackageTables::new(vec![DwcaExtension::Audiovisual], dir.path()).unwrap();
        tables.add_audiovisual(&[media]).unwrap();
        let rows: Vec<HashMap<String, String>> =
            csv::Reader::from_path(dir.path().join("media.csv"))
                .unwrap()
                .deserialize()
                .collect::<csv::Result<_>>()
                .unwrap();
        assert_eq!(rows[0]["license"], "https://creativecommons.org/publicdomain/zero/1.0/");
    }

    #[test]
    fn test_license_url() {
        for (code, url) in [
            ("cc-by-nc-sa", "https://creativecommons.org/licenses/by-nc-sa/4.0/"),
            ("CC-BY-ND", "https://creativecommons.org/licenses/by-nd/4.0/"),
            ("cc0", "https://creativecommons.org/publicdomain/zero/1.0/"),
            ("pd", "https://en.wikipedia.org/wiki/Public_domain"),
            ("gfdl", "https://www.gnu.org/copyleft/fdl.html"),
            ("something-new", "something-new"),
            ("", ""),
        ] {
            assert_eq!(license_url(code), url);
        }
    }

    #[tokio::test]
    async fn test_identifications_and_comments() {
        let mut observation = observation(1);
        observation.identifications = Some(vec![InatIdentification {
            id: Some(9),
            taxon: observation.taxon.clone(),
            current: Some(false),
            ..Default::default()
        }]);
        observation.comments = Some(vec![InatComment {
            id: Some(5),
            body: Some("Nice".to_string()),
            ..Default::default()
        }]);
        let package = Package::write(&[observation], &ALL).await;
        let identifications = package.rows("identification");
        assert_eq!(identifications.len(), 2);
        let identification = &identifications[1];
        assert_eq!(
            identification["identification_pk"],
            "https://www.inaturalist.org/identifications/9"
        );
        assert_eq!(identification["occurrence_fk"], ID);
        assert_eq!(identification["identificationVerificationStatus"], "withdrawn");
        let comment = &package.rows("comment")[0];
        assert_eq!(comment["occurrence_fk"], ID);
        assert_eq!(comment["text"], "Nice");
    }

    #[tokio::test]
    async fn test_disabled_extensions_have_no_tables() {
        let package = Package::write(&[observation(1)], &[]).await;
        for table in ["media", "occurrence-media", "comment"] {
            assert!(!package.table_names().contains(&table.to_string()));
            assert!(!package.0.contains_key(&format!("{table}.csv")));
        }
    }

    #[tokio::test]
    async fn test_metadata_files() {
        let package = Package::write(&[], &ALL).await;
        assert!(!package.0.contains_key("meta.xml"));
        assert!(package.0["eml.xml"].contains("<title>Chuck Darwin Core Data Package</title>"));
        let chuck: Value = serde_json::from_str(&package.0["chuck.json"]).unwrap();
        assert_eq!(chuck["inat_query"], "user_id=kim");
        assert_eq!(
            chuck["extensions"],
            json!(["SimpleMultimedia", "Identifications", "Comments"])
        );
    }
}
