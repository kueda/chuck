//! Loads Darwin Core Data Package (DwC-DP) tables into the same tables Chuck
//! makes for a Darwin Core Archive, so everything that queries them works for
//! both formats.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chuck_core::darwin_core::Occurrence;
use duckdb::Connection;

use super::database::{Database, TYPE_OVERRIDES};
use crate::dwca::{DataPackage, Resource};
use crate::error::{ChuckError, Result};

/// Columns of the multimedia table and the media columns they come from, in
/// order of preference
const MULTIMEDIA_COLUMNS: [(&str, &[&str]); 10] = [
    ("identifier", &["accessURI"]),
    ("type", &["mediaType"]),
    ("format", &["format"]),
    ("title", &["title"]),
    ("description", &["description", "caption"]),
    ("created", &["createDate"]),
    ("references", &["furtherInformationURL"]),
    ("creator", &["creator"]),
    ("license", &["license"]),
    ("rightsHolder", &["owner"]),
];

/// A view of one of the package's tables
struct Table<'a> {
    resource: &'a Resource,
    view: String,
    columns: Vec<String>,
}

impl Table<'_> {
    /// Finds a column by name, ignoring case and punctuation
    fn column(&self, name: &str) -> Option<&str> {
        let name = normalize(name);
        self.columns.iter().find(|c| normalize(c) == name).map(|c| c.as_str())
    }

    /// Finds the first of several columns that exists
    fn first_column<'b>(&self, names: impl IntoIterator<Item = &'b str>) -> Option<&str> {
        names.into_iter().find_map(|name| self.column(name))
    }

    /// Finds the primary key. The 1.0 schemas use e.g. `event_pk`, while
    /// earlier packages use e.g. `eventID`.
    fn primary_key(&self, fallbacks: &[&str]) -> Option<&str> {
        let declared = match self.resource.schema.primary_key.as_slice() {
            [key] => Some(key.as_str()),
            _ => None,
        };
        self.first_column(declared.into_iter().chain(fallbacks.iter().copied()))
    }

    /// Finds the column that refers to another table and the column it refers to
    fn link(
        &self,
        other: &Table,
        fallbacks: &[&str],
        other_key: Option<&str>,
    ) -> Option<(String, String)> {
        let declared = self.resource.foreign_key(&other.resource.name);
        let column =
            self.first_column(declared.map(|(c, _)| c).into_iter().chain(fallbacks.iter().copied()))?;
        let referenced = declared.and_then(|(_, r)| other.column(r)).or(other_key)?;
        Some((quote(column), quote(referenced)))
    }
}

/// Creates the occurrences table and any extension tables. Returns the name of
/// the core ID column.
pub(super) fn create_tables(
    conn: &Connection,
    package: &DataPackage,
    storage_dir: &Path,
) -> Result<String> {
    let occurrence = create_view(conn, package, storage_dir, "occurrence")?
        .ok_or_else(|| ChuckError::InvalidDataPackage("no occurrence table".to_string()))?;
    let event = create_view(conn, package, storage_dir, "event")?;
    let identification = create_view(conn, package, storage_dir, "identification")?;
    let media = create_view(conn, package, storage_dir, "media")?;
    let occurrence_media = create_view(conn, package, storage_dir, "occurrence-media")?;
    let assertion = create_view(conn, package, storage_dir, "occurrence-assertion")?;
    let policy = create_view(conn, package, storage_dir, "usage-policy")?;
    let event_policy = create_view(conn, package, storage_dir, "event-usage-policy")?;
    let comment = create_view(conn, package, storage_dir, "comment")?;

    let occurrence_key =
        occurrence.primary_key(&["occurrence_pk", "occurrenceID"]).ok_or_else(|| {
            ChuckError::InvalidDataPackage("the occurrence table has no primary key".to_string())
        })?;
    // In 1.0, occurrenceID is optional and separate from the primary key, so
    // put the key in the column DwC-A uses when a core's ID has no term
    let core_id =
        if normalize(occurrence_key) == "occurrenceid" { "occurrenceID" } else { "id" };

    let mut has_media_links = false;
    if let (Some(media), Some(occurrence_media)) = (&media, &occurrence_media) {
        has_media_links =
            create_media_links(conn, &occurrence, occurrence_key, media, occurrence_media)?;
        if has_media_links {
            create_multimedia(conn, media, core_id)?;
        }
    }
    let mut accepted_columns = Vec::new();
    if let Some(identification) = &identification {
        accepted_columns = create_identifications(
            conn,
            &occurrence,
            occurrence_key,
            identification,
            media.as_ref().filter(|_| has_media_links),
            core_id,
        )?;
    }
    if let Some(comment) = &comment {
        create_comments(conn, &occurrence, occurrence_key, comment, core_id)?;
    }
    let mut details = Vec::new();
    if let Some(assertion) = &assertion {
        details.extend(captive_detail(&occurrence, occurrence_key, assertion));
    }
    if let (Some(event), Some(event_policy), Some(policy)) = (&event, &event_policy, &policy) {
        details.extend(license_detail(event, event_policy, policy));
    }
    create_occurrences(
        conn,
        &occurrence,
        occurrence_key,
        event.as_ref(),
        &accepted_columns,
        details,
        core_id,
    )?;
    Ok(core_id.to_string())
}

/// Gets the core ID column of a database made by `create_tables`, which always
/// puts it first
pub(super) fn core_id_column(conn: &Connection) -> Result<String> {
    Ok(conn.query_row(
        "SELECT column_name FROM information_schema.columns \
         WHERE table_name = 'occurrences' ORDER BY ordinal_position LIMIT 1",
        [],
        |row| row.get(0),
    )?)
}

/// Creates a view of a table's files, or returns None if the package doesn't
/// have that table
fn create_view<'a>(
    conn: &Connection,
    package: &'a DataPackage,
    storage_dir: &Path,
    name: &str,
) -> Result<Option<Table<'a>>> {
    let Some(resource) = package.resource(name).filter(|r| !r.paths.is_empty()) else {
        return Ok(None);
    };
    let mut paths = Vec::new();
    for path in &resource.paths {
        let path = storage_dir.join(path);
        if !path.exists() {
            log::warn!("Skipping {name} table because {} does not exist", path.display());
            return Ok(None);
        }
        paths.push(literal(path.to_str().ok_or(ChuckError::PathEncoding)?));
    }

    let source = format!(
        "read_csv([{}], all_varchar = true, nullstr = '', header = {}, delim = {}, \
         quote = {quote_char}, escape = {quote_char})",
        paths.join(", "),
        resource.has_header(),
        literal(&resource.delimiter()),
        quote_char = literal(resource.quote_char()),
    );
    let mut stmt = conn.prepare(&format!("SELECT column_name FROM (DESCRIBE FROM {source})"))?;
    let file_columns: Vec<String> = stmt
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let columns = rename_columns(&file_columns, resource);
    let select: Vec<String> = file_columns
        .iter()
        .zip(&columns)
        .map(|(from, to)| format!("{} AS {}", quote(from), quote(to)))
        .collect();
    let view = quote(&format!("dp_{name}"));
    // The row number keeps media in the order the package lists them
    conn.execute(
        &format!(
            "CREATE TEMP VIEW {view} AS SELECT {}, row_number() OVER () AS dp_row FROM {source}",
            select.join(", ")
        ),
        [],
    )?;
    Ok(Some(Table { resource, view, columns }))
}

/// Works out what to call a file's columns. Headers that only differ from one of
/// the descriptor's names or a known term in case or punctuation get that name.
fn rename_columns(file_columns: &[String], resource: &Resource) -> Vec<String> {
    let fields = &resource.schema.fields;
    if !resource.has_header() && fields.len() == file_columns.len() {
        return fields.iter().map(|f| f.name.clone()).collect();
    }
    let names: HashMap<String, &str> = Occurrence::FIELD_NAMES
        .iter()
        .copied()
        .chain(fields.iter().map(|f| f.name.as_str()))
        .map(|name| (normalize(name), name))
        .collect();
    let mut seen = HashSet::new();
    file_columns
        .iter()
        .map(|column| {
            let normalized = normalize(column);
            match names.get(&normalized) {
                Some(name) if seen.insert(normalized) => name.to_string(),
                _ => column.clone(),
            }
        })
        .collect()
}

/// Creates a table of which media show which occurrences. Returns false if the
/// package doesn't say.
fn create_media_links(
    conn: &Connection,
    occurrence: &Table,
    occurrence_key: &str,
    media: &Table,
    occurrence_media: &Table,
) -> Result<bool> {
    let Some(media_key) = media.primary_key(&["media_pk", "mediaID"]) else {
        return Ok(false);
    };
    let (Some((to_media, media_ref)), Some((to_occurrence, occurrence_ref))) = (
        occurrence_media.link(media, &["media_fk", "mediaID"], Some(media_key)),
        occurrence_media.link(
            occurrence,
            &["occurrence_fk", "occurrenceID"],
            Some(occurrence_key),
        ),
    ) else {
        return Ok(false);
    };
    // The same media can be linked to an occurrence more than once, e.g. for
    // different parts of the organism
    conn.execute(
        &format!(
            "CREATE TEMP TABLE dp_media_links AS \
             SELECT o.{} AS occurrence_key, m.dp_row AS media_row, MIN(om.dp_row) AS position \
             FROM {} om \
             JOIN {} o ON om.{to_occurrence} = o.{occurrence_ref} \
             JOIN {} m ON om.{to_media} = m.{media_ref} \
             GROUP BY ALL",
            quote(occurrence_key),
            occurrence_media.view,
            occurrence.view,
            media.view,
        ),
        [],
    )?;
    Ok(true)
}

fn create_multimedia(conn: &Connection, media: &Table, core_id: &str) -> Result<()> {
    let columns: Vec<String> = MULTIMEDIA_COLUMNS
        .iter()
        .filter_map(|(name, sources)| {
            let sources: Vec<String> = sources
                .iter()
                .filter_map(|source| media.column(source))
                .map(|column| format!("m.{}", quote(column)))
                .collect();
            if sources.is_empty() {
                return None;
            }
            Some(format!(", COALESCE({}) AS {}", sources.join(", "), quote(name)))
        })
        .collect();
    conn.execute(
        &format!(
            "CREATE TABLE multimedia AS SELECT l.occurrence_key AS {}{} \
             FROM dp_media_links l JOIN {} m ON l.media_row = m.dp_row ORDER BY l.position",
            quote(core_id),
            columns.concat(),
            media.view,
        ),
        [],
    )?;
    Ok(())
}

/// Creates the identifications table, and a temp table of accepted
/// identifications with at most one row per occurrence. Returns the columns of
/// the latter that can fill in blanks in the occurrences table.
fn create_identifications(
    conn: &Connection,
    occurrence: &Table,
    occurrence_key: &str,
    identification: &Table,
    media: Option<&Table>,
    core_id: &str,
) -> Result<Vec<String>> {
    let mut links = Vec::new();
    if let Some((from, to)) = identification.link(
        occurrence,
        &["occurrence_fk", "occurrenceID", "basedOnOccurrenceID"],
        Some(occurrence_key),
    ) {
        links.push(format!(
            "SELECT o.{} AS occurrence_key, i.dp_row FROM {} i JOIN {} o ON i.{from} = o.{to}",
            quote(occurrence_key),
            identification.view,
            occurrence.view,
        ));
    }
    let media_link = media.and_then(|media| {
        let key = media.primary_key(&["media_pk", "mediaID"]);
        identification
            .link(media, &["media_fk", "mediaID", "basedOnMediaID"], key)
            .map(|link| (media, link))
    });
    if let Some((media, (from, to))) = media_link {
        // If media show several occurrences, e.g. a bee on a flower, there's
        // no telling which of them was identified
        links.push(format!(
            "SELECT l.occurrence_key, i.dp_row FROM {} i \
             JOIN {} m ON i.{from} = m.{to} \
             JOIN (\
                SELECT media_row, ANY_VALUE(occurrence_key) AS occurrence_key \
                FROM dp_media_links GROUP BY media_row HAVING COUNT(*) = 1\
             ) l ON l.media_row = m.dp_row",
            identification.view, media.view,
        ));
    }
    if links.is_empty() {
        return Ok(Vec::new());
    }

    let columns: Vec<&String> = identification
        .columns
        .iter()
        .filter(|c| !is_key(c) && normalize(c) != normalize(core_id))
        .collect();
    let select: String = columns.iter().map(|c| format!(", i.{}", quote(c))).collect();
    conn.execute(
        &format!(
            "CREATE TABLE identifications AS SELECT l.occurrence_key AS {}{select} \
             FROM ({}) l JOIN {} i ON l.dp_row = i.dp_row ORDER BY l.dp_row",
            quote(core_id),
            links.join(" UNION "),
            identification.view,
        ),
        [],
    )?;

    let Some(accepted) = identification.column("isAcceptedIdentification") else {
        return Ok(Vec::new());
    };
    let date = identification.column("dateIdentified").map(quote);
    let order = date.map(|d| format!(", {d} DESC NULLS LAST")).unwrap_or_default();
    conn.execute(
        &format!(
            "CREATE TEMP TABLE dp_accepted AS SELECT DISTINCT ON ({key}) * FROM identifications \
             WHERE TRY_CAST({} AS BOOLEAN) ORDER BY {key}{order}, rowid",
            quote(accepted),
            key = quote(core_id),
        ),
        [],
    )?;
    Ok(columns
        .into_iter()
        .filter(|c| Occurrence::FIELD_NAMES.contains(&c.as_str()) && *c != "occurrenceID")
        .cloned()
        .collect())
}

fn create_comments(
    conn: &Connection,
    occurrence: &Table,
    occurrence_key: &str,
    comment: &Table,
    core_id: &str,
) -> Result<()> {
    let Some((from, to)) =
        comment.link(occurrence, &["occurrence_fk", "occurrenceID"], Some(occurrence_key))
    else {
        return Ok(());
    };
    let columns: String = comment
        .columns
        .iter()
        .filter(|c| !is_key(c) && normalize(c) != normalize(core_id))
        .map(|c| format!(", c.{}", quote(c)))
        .collect();
    conn.execute(
        &format!(
            "CREATE TABLE comments AS SELECT o.{} AS {}{columns} \
             FROM {} c JOIN {} o ON c.{from} = o.{to} ORDER BY c.dp_row",
            quote(occurrence_key),
            quote(core_id),
            comment.view,
            occurrence.view,
        ),
        [],
    )?;
    Ok(())
}

/// An occurrence column that comes from a table with many rows per occurrence
struct Detail {
    column: &'static str,
    /// A query for `detail_key` and `detail_value`, with one row per key
    query: String,
    /// The table that has the key, by its alias in the query for occurrences,
    /// and the key's column
    key: (&'static str, String),
}

/// Finds out if occurrences were captive, which iNaturalist data has assertions
/// about
fn captive_detail(occurrence: &Table, occurrence_key: &str, assertion: &Table) -> Option<Detail> {
    let (from, to) =
        assertion.link(occurrence, &["occurrence_fk", "occurrenceID"], Some(occurrence_key))?;
    Some(Detail {
        column: "captive",
        query: format!(
            "SELECT {from} AS detail_key, ANY_VALUE({}) AS detail_value FROM {} \
             WHERE LOWER({}) = 'captive' GROUP BY {from}",
            quote(assertion.column("assertionValue")?),
            assertion.view,
            quote(assertion.column("assertionType")?),
        ),
        key: ("o", to),
    })
}

fn license_detail(event: &Table, event_policy: &Table, policy: &Table) -> Option<Detail> {
    let (to_event, event_ref) =
        event_policy.link(event, &["event_fk", "eventID"], event.primary_key(&["event_pk"]))?;
    let (to_policy, policy_ref) = event_policy.link(
        policy,
        &["usagePolicy_fk", "usagePolicyID"],
        policy.primary_key(&["usagePolicy_pk", "usagePolicyID"]),
    )?;
    let license = quote(policy.column("license")?);
    Some(Detail {
        column: "license",
        query: format!(
            "SELECT ep.{to_event} AS detail_key, \
             STRING_AGG(DISTINCT p.{license}, ' | ' ORDER BY p.{license}) AS detail_value \
             FROM {} ep JOIN {} p ON ep.{to_policy} = p.{policy_ref} GROUP BY ep.{to_event}",
            event_policy.view, policy.view,
        ),
        key: ("e", event_ref),
    })
}

/// Creates the occurrences table by adding each occurrence's event, accepted
/// identification, and details to it. Where tables share a column, the occurrence's value
/// comes first, then the event's, then the identification's, then the detail's.
fn create_occurrences(
    conn: &Connection,
    occurrence: &Table,
    occurrence_key: &str,
    event: Option<&Table>,
    accepted_columns: &[String],
    details: Vec<Detail>,
    core_id: &str,
) -> Result<()> {
    let event_link = event.and_then(|event| {
        let key = event.primary_key(&["event_pk", "eventID"]);
        occurrence.link(event, &["event_fk", "eventID"], key).map(|link| (event, link))
    });

    // DuckDB ignores case in column names, so do the same here
    let mut order: Vec<&str> = Vec::new();
    let mut values: HashMap<String, Vec<String>> = HashMap::new();
    let occurrence_columns = occurrence.columns.iter().map(|c| ("o", c));
    let event_columns =
        event_link.iter().flat_map(|(event, _)| event.columns.iter().map(|c| ("e", c)));
    let accepted_columns = accepted_columns.iter().map(|c| ("i", c));
    let mut has_accepted = false;
    for (alias, column) in occurrence_columns.chain(event_columns).chain(accepted_columns) {
        has_accepted |= alias == "i";
        if is_key(column) || column.eq_ignore_ascii_case(core_id) || column == occurrence_key {
            continue;
        }
        let sources = values.entry(column.to_lowercase()).or_insert_with(|| {
            order.push(column);
            Vec::new()
        });
        sources.push(format!("{alias}.{}", quote(column)));
    }
    let details: Vec<Detail> = details
        .into_iter()
        .filter(|detail| detail.key.0 != "e" || event_link.is_some())
        .collect();
    for (i, detail) in details.iter().enumerate() {
        values
            .entry(detail.column.to_lowercase())
            .or_insert_with(|| {
                order.push(detail.column);
                Vec::new()
            })
            .push(format!("d{i}.detail_value"));
    }
    let select: String = order
        .iter()
        .map(|column| {
            let value = format!("COALESCE({})", values[&column.to_lowercase()].join(", "));
            let value = match TYPE_OVERRIDES.iter().find(|(name, _)| name == column) {
                Some((_, column_type)) => format!("TRY_CAST({value} AS {column_type})"),
                None => value,
            };
            format!(", {value} AS {}", quote(column))
        })
        .collect();

    let mut joins = String::new();
    if let Some((event, (from, to))) = &event_link {
        let duplicates: bool = conn.query_row(
            &format!("SELECT COUNT({to}) > COUNT(DISTINCT {to}) FROM {}", event.view),
            [],
            |row| row.get(0),
        )?;
        let source = if duplicates {
            log::warn!("Event keys are not unique, using the first event for each");
            format!("(SELECT DISTINCT ON ({to}) * FROM {} ORDER BY {to}, dp_row)", event.view)
        } else {
            event.view.clone()
        };
        joins.push_str(&format!(" LEFT JOIN {source} e ON o.{from} = e.{to}"));
    }
    if has_accepted {
        joins.push_str(&format!(
            " LEFT JOIN dp_accepted i ON o.{} = i.{}",
            quote(occurrence_key),
            quote(core_id),
        ));
    }
    for (i, Detail { query, key: (alias, key), .. }) in details.iter().enumerate() {
        joins.push_str(&format!(" LEFT JOIN ({query}) d{i} ON {alias}.{key} = d{i}.detail_key"));
    }
    conn.execute(
        &format!(
            "CREATE TABLE occurrences AS SELECT o.{} AS {}{select} FROM {} o{joins} \
             ORDER BY o.dp_row",
            quote(occurrence_key),
            quote(core_id),
            occurrence.view,
        ),
        [],
    )?;
    Ok(())
}

/// Whether a column only exists to link tables together, like `event_fk`
fn is_key(column: &str) -> bool {
    column.ends_with("_pk") || column.ends_with("_fk")
}

fn normalize(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// Quotes a column name from a package, which could contain anything
fn quote(identifier: &str) -> String {
    Database::quote_identifier(&identifier.replace('"', "\"\""))
}

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}
