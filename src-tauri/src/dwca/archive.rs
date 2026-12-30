use rayon::prelude::*;
use roxmltree::Node;
use std::collections::HashSet;
use std::io::{BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use chuck_core::ArchiveFormat;

use crate::search_params::SearchParams;
use crate::db::Database;
use crate::dwca::{DataPackage, DESCRIPTOR_FILENAME};
use crate::error::{ChuckError, Result};

/// Parsed contents of a DarwinCore Archive meta.xml file
pub(crate) struct MetaXmlInfo {
    pub core_files: Vec<PathBuf>,
    pub core_id_column: String,
    pub core_delimiter: char,
    pub core_quote: Option<u8>,
    pub extensions: Vec<ExtensionInfo>,
}

/// Information about an extension in a DarwinCore Archive
#[derive(Debug, Clone)]
pub struct ExtensionInfo {
    /// The rowType from meta.xml (e.g., "http://rs.gbif.org/terms/1.0/Multimedia")
    // This does get used in the frontend after being serialized
    #[allow(dead_code)]
    pub row_type: String,
    /// Path to the extension CSV file
    pub location: PathBuf,
    /// The DwcaExtension enum variant for this extension
    pub extension: chuck_core::DwcaExtension,
    /// The core ID column name that extensions reference (e.g., "gbifID" or "occurrenceID")
    pub core_id_column: String,
    /// Field declarations from meta.xml: (column index, term name)
    /// Used to rename CSV columns to canonical term names during import
    pub fields: Vec<(usize, String)>,
    /// Field delimiter parsed from fieldsTerminatedBy attribute (default: ',')
    pub delimiter: char,
}

/// Parses the `fieldsTerminatedBy` XML attribute value into a delimiter char.
/// DwC-A uses escape sequences like `\t` (literal two chars) for tab.
pub(crate) fn parse_delimiter(attr: Option<&str>) -> char {
    match attr {
        Some(r"\t") => '\t',
        Some(r"\n") => '\n',
        Some(r"\\") => '\\',
        Some(s) if s.len() == 1 => s.chars().next().unwrap_or(','),
        _ => ',',
    }
}

/// Parses the `fieldsEnclosedBy` XML attribute value, which is empty when a
/// file doesn't quote its fields
pub(crate) fn parse_quote(attr: Option<&str>) -> Option<u8> {
    match attr {
        Some(s) => s.bytes().next(),
        None => Some(b'"'),
    }
}

#[derive(Debug)]
struct ZipFileInfo {
    index: usize,
    path: PathBuf,
    is_dir: bool,
    #[cfg(unix)]
    unix_mode: Option<u32>,
}

/// Represents a Darwin Core Archive or Data Package
pub struct Archive {
    /// Directory where archive contents are stored
    pub storage_dir: PathBuf,

    pub name: String,

    pub core_id_column: String,

    pub format: ArchiveFormat,

    /// Internal database for querying archive data
    db: Database,
}

impl Archive {
    /// Opens and extracts a Darwin Core Archive or Data Package with progress callback
    pub fn open<F>(
        archive_path: &Path,
        base_dir: &Path,
        mut progress_callback: F,
    ) -> Result<Self>
    where
        F: FnMut(&str),
    {
        // Validate the zip before any destructive operations
        let format = detect_format(archive_path)?;

        // Create storage directory based on archive hash
        progress_callback("importing");
        let storage_dir = create_storage_dir(archive_path, base_dir)?;

        // Remove all other archive directories in the base directory
        remove_other_archives(base_dir, &storage_dir)?;

        // Keep a copy of the original archive for lazy photo extraction.
        // On desktop, a hard link is instant and avoids duplicating data.
        // On Android/iOS, hard links are denied, but the file picker already made a copy
        // for us, so we move that.
        let archive_copy_path = storage_dir.join("archive.zip");
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        std::fs::hard_link(archive_path, &archive_copy_path).map_err(|e| ChuckError::FileOpen {
            path: archive_copy_path.clone(),
            source: e,
        })?;
        #[cfg(any(target_os = "android", target_os = "ios"))]
        std::fs::rename(archive_path, &archive_copy_path)
            .or_else(|_| std::fs::copy(archive_path, &archive_copy_path).map(|_| ()))
            .map_err(|e| ChuckError::FileOpen { path: archive_copy_path.clone(), source: e })?;

        progress_callback("extracting");
        extract_archive(&archive_copy_path, &storage_dir, format)?;

        // Create database from the extracted files
        let db_name = archive_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("archive");
        let db_path = storage_dir.join(format!("{db_name}.db"));
        let db = match format {
            ArchiveFormat::DwcA => {
                let meta = parse_meta_xml(&storage_dir)?;
                log::debug!("extensions: {:?}", meta.extensions);
                progress_callback("creating_database");
                let db = Database::create_from_core_files(
                    &meta.core_files,
                    &meta.extensions,
                    &db_path,
                    &meta.core_id_column,
                )?;
                // Remove CSV/TXT data files now that they've been imported into the database
                remove_data_files(&meta.core_files, &meta.extensions);
                db
            }
            ArchiveFormat::DwcDp => {
                let package = DataPackage::read(&storage_dir)?;
                progress_callback("creating_database");
                let db = Database::create_from_data_package(&package, &storage_dir, &db_path)?;
                let data_files: Vec<PathBuf> = package
                    .data_files()
                    .iter()
                    .map(|path| storage_dir.join(path))
                    .filter(|path| path.exists())
                    .collect();
                remove_data_files(&data_files, &[]);
                db
            }
        };

        let core_id_column = db.core_id_column().to_string();

        Ok(Self {
            // archive_path: archive_path.to_path_buf(),
            storage_dir,
            name: archive_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string(),
            core_id_column,
            format,
            db,
        })
    }

    /// Returns an Archive representing the currently-open archive
    /// (i.e. the archive that is already unzipped and has a DuckDB database)
    pub fn current(base_dir: &Path) -> Result<Self> {
        if !base_dir.exists() {
            return Err(ChuckError::NoArchiveFound(base_dir.to_path_buf()));
        }

        // Find the first directory in base_dir
        let storage_dir = std::fs::read_dir(base_dir)
            .map_err(|e| ChuckError::FileRead {
                path: base_dir.to_path_buf(),
                source: e,
            })?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| p.is_dir())
            .ok_or_else(|| ChuckError::NoArchiveFound(base_dir.to_path_buf()))?;

        // Extract name from the directory name (format: "filename-hash")
        let dir_name = storage_dir
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| ChuckError::InvalidFileName(storage_dir.clone()))?;

        let name = dir_name
            .rsplit_once('-')
            .map(|(name, _everything_else)| name)
            .unwrap_or("unknown")
            .to_string();

        // Find the first .db file in the storage directory
        let db_path = std::fs::read_dir(&storage_dir)
            .map_err(|e| ChuckError::FileRead {
                path: storage_dir.clone(),
                source: e,
            })?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|s| s.to_str()) == Some("db"))
            .ok_or_else(|| ChuckError::NoArchiveFound(storage_dir.clone()))?;

        let is_data_package = !storage_dir.join("meta.xml").exists()
            && storage_dir.join(DESCRIPTOR_FILENAME).exists();
        let (format, db) = if is_data_package {
            (ArchiveFormat::DwcDp, Database::open_data_package(&db_path)?)
        } else {
            // Parse meta.xml to get extension information
            let meta = parse_meta_xml(&storage_dir)?;
            let db = Database::open(&db_path, meta.core_id_column, &meta.extensions)?;
            (ArchiveFormat::DwcA, db)
        };
        let core_id_column = db.core_id_column().to_string();

        Ok(Self {
            storage_dir,
            name,
            core_id_column,
            format,
            db,
        })
    }

    /// Returns the number of core records in the archive
    pub fn core_count(&self) -> Result<usize> {
        self.db.count_records()
    }

    /// Returns archive information
    pub fn info(&self) -> Result<crate::commands::archive::ArchiveInfo> {
        let available_columns = self.db.get_available_columns()?;

        Ok(crate::commands::archive::ArchiveInfo {
            name: self.name.clone(),
            format: self.format,
            core_count: self.core_count()?,
            core_id_column: self.core_id_column.clone(),
            available_columns,
        })
    }

    /// Searches for occurrences in the archive
    pub fn search(
        &self,
        limit: usize,
        offset: usize,
        search_params: SearchParams,
        fields: Option<Vec<String>>,
    ) -> Result<crate::commands::archive::SearchResult> {
        let params = SearchParams {
            sort_by: search_params.sort_by.clone().or(Some(self.core_id_column.clone())),
            ..search_params
        };
        self.db.search(
            limit,
            offset,
            params,
            fields
        )
    }

    /// Calls `f` once per occurrence matching `search_params`.
    /// See `Database::for_each_occurrence` for details.
    pub fn for_each_occurrence<F>(
        &self,
        search_params: SearchParams,
        f: F,
    ) -> Result<()>
    where
        F: FnMut(&[String], serde_json::Map<String, serde_json::Value>) -> Result<()>,
    {
        self.db.for_each_occurrence(search_params, f)
    }

    /// Get autocomplete suggestions for a given column
    pub fn get_autocomplete_suggestions(
        &self,
        column_name: &str,
        search_term: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        self.db.get_autocomplete_suggestions(column_name, search_term, limit)
    }

    /// Returns the extension table metadata (extension type + core ID column)
    pub fn extension_tables(&self) -> &[(chuck_core::DwcaExtension, String)] {
        self.db.extension_tables()
    }

    /// Returns all core IDs matching the given search params (for export filtering)
    pub fn query_matching_ids(
        &self,
        search_params: SearchParams,
    ) -> Result<std::collections::HashSet<String>> {
        self.db.query_matching_ids(search_params)
    }

    /// Aggregates occurrences by a field (GROUP BY)
    pub fn aggregate_by_field(
        &self,
        field_name: &str,
        search_params: &SearchParams,
        limit: Option<usize>,
    ) -> Result<Vec<crate::db::AggregationResult>> {
        self.db.aggregate_by_field(field_name, search_params, limit, &self.core_id_column)
    }

    /// Retrieves a single occurrence by its core ID with all fields and extensions
    pub fn get_occurrence(
        &self,
        occurrence_id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>> {
        self.db.get_occurrence(&self.core_id_column, occurrence_id)
    }

    /// Query occurrences within a bounding box for tile generation
    /// Returns (core_id, latitude, longitude, scientificName) tuples
    ///
    /// Uses grid-based sampling at low zoom levels to reduce data volume while
    /// preserving spatial extent (showing where observations exist across the tile)
    #[allow(clippy::type_complexity)]
    pub fn query_tile(
        &self,
        west: f64,
        south: f64,
        east: f64,
        north: f64,
        zoom: u8,
        search_params: SearchParams,
    ) -> Result<Vec<(String, f64, f64, Option<String>)>> {
        let conn = self.db.connection();

        // Not every archive has coordinates or names
        let columns = self.db.get_available_columns()?;
        let has_column = |name: &str| columns.iter().any(|c| c == name);
        if !has_column("decimalLatitude") || !has_column("decimalLongitude") {
            return Ok(Vec::new());
        }
        let scientific_name = if has_column("scientificName") {
            "scientificName"
        } else {
            "NULL::VARCHAR"
        };

        let (
            _,
            where_clause,
            mut where_interpolations,
            _
        ) = Database::sql_parts(
            search_params,
            None,
            self.core_id_column.as_ref(),
            &[]
        );

        // Determine grid cell size based on zoom level
        // At low zoom, use coarse grid to reduce points while preserving spatial extent
        // At high zoom, return all points (no sampling)
        let grid_size = match zoom {
            0..=2 => Some(1.0),    // ~111km cells - very coarse sampling
            3..=5 => Some(0.1),    // ~11km cells - moderate sampling
            6..=8 => Some(0.01),   // ~1km cells - fine sampling
            _ => None              // No sampling at zoom 9+
        };

        let query = if let Some(grid) = grid_size {
            // Grid-based sampling: pick one point per grid cell
            format!(
                "SELECT
                    ANY_VALUE({}) as core_id,
                    ANY_VALUE(decimalLatitude) as decimalLatitude,
                    ANY_VALUE(decimalLongitude) as decimalLongitude,
                    ANY_VALUE({scientific_name}) as scientificName
                 FROM occurrences
                 {}
                     decimalLatitude BETWEEN ? AND ?
                     AND decimalLongitude BETWEEN ? AND ?
                     AND decimalLatitude IS NOT NULL
                     AND decimalLongitude IS NOT NULL
                 GROUP BY
                     FLOOR(decimalLatitude / {}),
                     FLOOR(decimalLongitude / {})",
                self.core_id_column,
                if where_clause.is_empty() {
                    String::from("WHERE")
                } else {
                    format!("{where_clause} AND")
                },
                grid,
                grid
            )
        } else {
            // No sampling at high zoom - return all points
            format!(
                "SELECT {}, decimalLatitude, decimalLongitude, {scientific_name}
                 FROM occurrences
                 {}
                     decimalLatitude BETWEEN ? AND ?
                     AND decimalLongitude BETWEEN ? AND ?
                     AND decimalLatitude IS NOT NULL
                     AND decimalLongitude IS NOT NULL",
                self.core_id_column,
                if where_clause.is_empty() {
                    String::from("WHERE")
                } else {
                    format!("{where_clause} AND")
                }
            )
        };
        // log::debug!("query_tile, query: {}", query);

        let mut stmt = conn.prepare(&query).map_err(ChuckError::Database)?;
        where_interpolations.push(Box::new(south));
        where_interpolations.push(Box::new(north));
        where_interpolations.push(Box::new(west));
        where_interpolations.push(Box::new(east));
        let select_param_refs: Vec<&dyn duckdb::ToSql> = where_interpolations
            .iter()
            .map(|p| p.as_ref())
            .collect();
        let rows = stmt
            // .query_map([south, north, west, east], |row| {
            .query_map(select_param_refs.as_slice(), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(ChuckError::Database)?;

        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(ChuckError::Database)
    }

    /// Gets a photo from the cache or extracts it from the archive
    /// Returns the absolute path to the cached photo file
    pub fn get_photo(&self, photo_path: &str) -> Result<String> {
        // Create photo cache directory
        let cache_dir = self.storage_dir.join("photo_cache");
        std::fs::create_dir_all(&cache_dir).map_err(|e| ChuckError::DirectoryCreate {
            path: cache_dir.clone(),
            source: e,
        })?;

        let photo_cache = crate::photo_cache::PhotoCache::new(&cache_dir);

        // Check if photo is already cached
        if let Some(cached_path) = photo_cache.get_cached_photo(photo_path)? {
            // Update access time and return cached path
            photo_cache.touch_file(&cached_path)?;
            return Ok(cached_path.to_string_lossy().to_string());
        }

        // Photo not cached - extract it from the archive
        let archive_zip_path = self.storage_dir.join("archive.zip");
        let cached_file_path = photo_cache.get_cache_path(photo_path);

        // Extract the photo from the ZIP using the path from the multimedia table
        extract_single_file(
            &archive_zip_path,
            photo_path,
            &cached_file_path,
        )?;

        // Evict LRU photos if cache is too large (2GB default)
        const MAX_CACHE_SIZE: u64 = 2 * 1024 * 1024 * 1024; // 2GB
        photo_cache.evict_lru(MAX_CACHE_SIZE)?;

        Ok(cached_file_path.to_string_lossy().to_string())
    }
}

/// Works out which format a zip is in from the descriptor it contains.
/// Called before any destructive operations so a zip Chuck can't open doesn't
/// destroy the currently-open archive.
fn detect_format(archive_path: &Path) -> Result<ArchiveFormat> {
    let file = std::fs::File::open(archive_path).map_err(|e| ChuckError::FileOpen {
        path: archive_path.to_path_buf(),
        source: e,
    })?;
    let mut zip = zip::ZipArchive::new(file).map_err(ChuckError::ArchiveExtraction)?;
    if zip.index_for_name("meta.xml").is_some() {
        return Ok(ArchiveFormat::DwcA);
    }

    let mut descriptor = String::new();
    zip.by_name(DESCRIPTOR_FILENAME)
        .map_err(|e| match e {
            zip::result::ZipError::FileNotFound => {
                ChuckError::NotADarwinCoreArchive(archive_path.to_path_buf())
            }
            other => ChuckError::ArchiveExtraction(other),
        })?
        .read_to_string(&mut descriptor)
        .map_err(|e| ChuckError::FileRead {
            path: archive_path.join(DESCRIPTOR_FILENAME),
            source: e,
        })?;
    let package = DataPackage::parse(&descriptor)?;
    let occurrences = package
        .resource("occurrence")
        .filter(|resource| !resource.paths.is_empty())
        .ok_or_else(|| ChuckError::NoOccurrencesInDataPackage(archive_path.to_path_buf()))?;
    for path in &occurrences.paths {
        if zip.index_for_name(path).is_none() {
            return Err(ChuckError::InvalidDataPackage(format!("{path} is missing")));
        }
    }
    Ok(ArchiveFormat::DwcDp)
}

fn create_storage_dir(archive_path: &Path, base_dir: &Path) -> Result<PathBuf> {
    let fname = archive_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| ChuckError::InvalidFileName(archive_path.to_path_buf()))?;

    // Generate unique ID using timestamp (microseconds since epoch)
    // SystemTimeError is extremely unlikely (only if clock is before Unix epoch)
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("System clock should be after Unix epoch")
        .as_micros();

    let unique_dir_name = format!("{fname}-{timestamp:x}");
    let target_dir = base_dir.join(unique_dir_name);

    std::fs::create_dir_all(&target_dir).map_err(|e| ChuckError::DirectoryCreate {
        path: target_dir.clone(),
        source: e,
    })?;

    Ok(target_dir)
}

fn remove_data_files(core_files: &[PathBuf], extensions: &[ExtensionInfo]) {
    for path in core_files {
        if let Err(e) = std::fs::remove_file(path) {
            log::warn!("Failed to remove core data file {}: {}", path.display(), e);
        }
    }
    for ext in extensions {
        if let Err(e) = std::fs::remove_file(&ext.location) {
            log::warn!("Failed to remove extension data file {}: {}", ext.location.display(), e);
        }
    }
}

fn remove_other_archives(base_dir: &Path, current_storage_dir: &Path) -> Result<()> {
    if !base_dir.exists() {
        return Ok(());
    }

    let entries = std::fs::read_dir(base_dir).map_err(|e| ChuckError::FileRead {
        path: base_dir.to_path_buf(),
        source: e,
    })?;

    for entry in entries {
        let entry = entry.map_err(|e| ChuckError::FileRead {
            path: base_dir.to_path_buf(),
            source: e,
        })?;

        let path = entry.path();
        if path.is_dir() && path != current_storage_dir {
            std::fs::remove_dir_all(&path).map_err(|e| ChuckError::DirectoryCreate {
                path: path.clone(),
                source: e,
            })?;
        }
    }

    Ok(())
}

fn extract_archive(
    archive_path: &Path,
    target_dir: &Path,
    format: ArchiveFormat,
) -> Result<()> {
    let files_to_extract = get_files_to_extract(archive_path, target_dir, format)?;
    let archive_path = Arc::new(archive_path.to_path_buf());
    let errors: Arc<Mutex<Vec<ChuckError>>> = Arc::new(Mutex::new(Vec::new()));

    // Extract files in parallel
    files_to_extract.par_iter().for_each(|file_info| {
        let result = (|| -> Result<()> {
            if file_info.is_dir {
                std::fs::create_dir_all(&file_info.path).map_err(|e| ChuckError::DirectoryCreate {
                    path: file_info.path.clone(),
                    source: e,
                })?;
            } else {
                // Create parent directories if needed
                if let Some(p) = file_info.path.parent() {
                    std::fs::create_dir_all(p).map_err(|e| ChuckError::DirectoryCreate {
                        path: p.to_path_buf(),
                        source: e,
                    })?;
                }

                // Open a new archive instance for this thread
                let file = std::fs::File::open(&*archive_path).map_err(|e| ChuckError::FileOpen {
                    path: archive_path.as_ref().clone(),
                    source: e,
                })?;

                let mut archive = zip::ZipArchive::new(file).map_err(ChuckError::ArchiveExtraction)?;
                let zip_file = archive.by_index(file_info.index).map_err(ChuckError::ArchiveExtraction)?;

                let outfile = std::fs::File::create(&file_info.path).map_err(|e| ChuckError::FileOpen {
                    path: file_info.path.clone(),
                    source: e,
                })?;

                // Use buffered I/O with 64KB buffers for better performance
                let mut reader = BufReader::with_capacity(64 * 1024, zip_file);
                let mut writer = BufWriter::with_capacity(64 * 1024, outfile);
                std::io::copy(&mut reader, &mut writer).map_err(|e| ChuckError::FileRead {
                    path: file_info.path.clone(),
                    source: e,
                })?;

                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Some(mode) = file_info.unix_mode {
                        std::fs::set_permissions(&file_info.path, std::fs::Permissions::from_mode(mode))
                            .ok();
                    }
                }
            }
            Ok(())
        })();

        if let Err(e) = result {
            errors.lock().unwrap().push(e);
        }
    });

    // Check for errors
    let errors = Arc::try_unwrap(errors).unwrap().into_inner().unwrap();
    if let Some(err) = errors.into_iter().next() {
        return Err(err);
    }

    Ok(())
}

/// Finds a file in a zip from the path an archive's data uses for it, which can
/// have backslashes or start with ./ even if the name in the zip doesn't
pub(crate) fn find_in_zip<R: std::io::Read + std::io::Seek>(
    zip: &zip::ZipArchive<R>,
    path: &str,
) -> Result<usize> {
    // ZIP files use forward slashes
    let path = path.replace('\\', "/");
    zip.index_for_name(&path)
        .or_else(|| zip.index_for_name(path.trim_start_matches("./")))
        .ok_or(ChuckError::ArchiveExtraction(zip::result::ZipError::FileNotFound))
}

/// Extracts a single file from the archive to a target path
/// Returns the size of the extracted file in bytes
pub(crate) fn extract_single_file(
    archive_path: &Path,
    file_path_in_zip: &str,
    target_path: &Path,
) -> Result<u64> {
    let file = std::fs::File::open(archive_path).map_err(|e| ChuckError::FileOpen {
        path: archive_path.to_path_buf(),
        source: e,
    })?;

    let mut archive = zip::ZipArchive::new(file).map_err(ChuckError::ArchiveExtraction)?;

    // Find the file in the archive by name
    let index = find_in_zip(&archive, file_path_in_zip)?;
    let zip_file = archive.by_index(index).map_err(ChuckError::ArchiveExtraction)?;

    // Create parent directories if needed
    if let Some(p) = target_path.parent()
        && !p.exists() {
            std::fs::create_dir_all(p).map_err(|e| ChuckError::DirectoryCreate {
                path: p.to_path_buf(),
                source: e,
            })?;
        }

    // Extract the file with buffered I/O
    let outfile = std::fs::File::create(target_path).map_err(|e| ChuckError::FileOpen {
        path: target_path.to_path_buf(),
        source: e,
    })?;

    // Use buffered I/O with 64KB buffers for better performance
    let mut reader = BufReader::with_capacity(64 * 1024, zip_file);
    let mut writer = BufWriter::with_capacity(64 * 1024, outfile);
    let bytes_written = std::io::copy(&mut reader, &mut writer).map_err(|e| {
        ChuckError::FileRead {
            path: target_path.to_path_buf(),
            source: e,
        }
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(mode) = reader.get_ref().unix_mode() {
            std::fs::set_permissions(target_path, std::fs::Permissions::from_mode(mode)).ok();
        }
    }

    Ok(bytes_written)
}

/// Metadata of files in the archive that we need to extract
fn get_files_to_extract(
    archive_path: &Path,
    target_dir: &Path,
    format: ArchiveFormat,
) -> Result<Vec<ZipFileInfo>> {
    // Phase 1: Extract the descriptor first to determine which files we need
    let descriptor = match format {
        ArchiveFormat::DwcA => "meta.xml",
        ArchiveFormat::DwcDp => DESCRIPTOR_FILENAME,
    };
    extract_single_file(archive_path, descriptor, &target_dir.join(descriptor))?;

    // Also extract all other .xml files in the archive root (potential metadata files)
    let file = std::fs::File::open(archive_path).map_err(|e| ChuckError::FileOpen {
        path: archive_path.to_path_buf(),
        source: e,
    })?;
    let mut archive = zip::ZipArchive::new(file).map_err(ChuckError::ArchiveExtraction)?;

    for i in 0..archive.len() {
        if let Ok(file) = archive.by_index(i)
            && let Some(enclosed_path) = file.enclosed_name() {
                let path_str = enclosed_path.to_string_lossy().to_string();
                // Extract .xml files that are in the root directory (not meta.xml, already extracted)
                if path_str.ends_with(".xml")
                    && path_str != "meta.xml"
                    && !path_str.contains('/')
                    && !file.is_dir()
                {
                    let outpath = target_dir.join(&path_str);
                    let _ = extract_single_file(archive_path, &path_str, outpath.as_path());
                }
            }
    }

    // Parse the descriptor to determine needed files
    let needed_files = match format {
        ArchiveFormat::DwcA => get_needed_files_from_meta(target_dir)?,
        ArchiveFormat::DwcDp => DataPackage::read(target_dir)?.data_files(),
    };

    // Phase 2: Collect information about files to extract
    let file = std::fs::File::open(archive_path).map_err(|e| ChuckError::FileOpen {
        path: archive_path.to_path_buf(),
        source: e,
    })?;

    let mut archive = zip::ZipArchive::new(file).map_err(ChuckError::ArchiveExtraction)?;

    let files_to_extract: Vec<ZipFileInfo> = (0..archive.len())
        .filter_map(|i| {
            let file = archive.by_index(i).ok()?;
            let path = file.enclosed_name()?.to_path_buf();
            let outpath = target_dir.join(&path);

            // Only extract files we actually need
            if !file.is_dir() && !needed_files.contains(path.to_str()?) {
                return None;
            }

            Some(ZipFileInfo {
                index: i,
                path: outpath,
                is_dir: file.is_dir(),
                #[cfg(unix)]
                unix_mode: file.unix_mode(),
            })
        })
        .collect();
    Ok(files_to_extract)
}

/// Parses meta.xml to determine which files we need to extract
/// Returns a HashSet of file paths (relative to archive root)
fn get_needed_files_from_meta(storage_dir: &Path) -> Result<std::collections::HashSet<String>> {
    let meta_path = storage_dir.join("meta.xml");
    let contents = std::fs::read_to_string(&meta_path).map_err(|e| ChuckError::FileRead {
        path: meta_path.clone(),
        source: e,
    })?;

    let doc = roxmltree::Document::parse(&contents).map_err(|e| ChuckError::XmlParse {
        path: meta_path,
        source: e,
    })?;

    let mut needed_files = HashSet::new();

    // Get core files
    if let Some(core_node) = doc.descendants().find(|n| n.has_tag_name("core")) {
        for location_node in core_node.descendants().filter(|n| n.has_tag_name("location")) {
            if let Some(text) = location_node.text() {
                needed_files.insert(text.to_string());
            }
        }
    }

    // Get extension files (only for supported types)
    for ext_node in doc.descendants().filter(|n| n.has_tag_name("extension")) {
        if let Some(row_type) = ext_node.attribute("rowType") {
            // Only include supported extension types
            if chuck_core::DwcaExtension::from_row_type(row_type).is_some() {
                for location_node in ext_node.descendants().filter(|n| n.has_tag_name("location")) {
                    if let Some(text) = location_node.text() {
                        needed_files.insert(text.to_string());
                    }
                }
            }
        }
    }

    Ok(needed_files)
}

fn parse_core_id_column(node: Node, index_elt_name: &str) -> Option<String> {
    // Parse core ID field - this is the column that extensions will reference
    let index_elt_index = node
        .descendants()
        .find(|n| n.has_tag_name(index_elt_name))
        .and_then(|id_node| id_node.attribute("index"))
        .and_then(|idx| idx.parse::<usize>().ok());

    // Find the core ID column name by looking up the field at that index
    if let Some(id_index) = index_elt_index {
        let mut col = node
            .descendants()
            .filter(|n| n.has_tag_name("field"))
            .find(|field_node| {
                field_node
                    .attribute("index")
                    .and_then(|idx| idx.parse::<usize>().ok())
                == Some(id_index)
            })
            .and_then(|field_node| field_node.attribute("term"))
            .and_then(|term| {
                // Extract the column name from the term URL
                // e.g., "http://rs.gbif.org/terms/1.0/gbifID" -> "gbifID"
                term.rsplit('/')
                    .next()
                    .or_else(|| term.rsplit('#').next())
            })
            .map(|s| s.to_string());
        // If there's no <field> element matching the index, make sure the
        // index elt (<id> or <coreid>) is present
        if col.is_none() {
            let idx_elt = node.descendants()
                .filter(|n| n.has_tag_name(index_elt_name))
                .find(|field_node| {
                    field_node
                        .attribute("index")
                        .and_then(|idx| idx.parse::<usize>().ok())
                    == Some(id_index)
                });
            if idx_elt.is_some() {
                col = Some(index_elt_name.to_string());
            }
        }
        col
    } else {
        None
    }
}

pub(crate) fn parse_meta_xml(storage_dir: &Path) -> Result<MetaXmlInfo> {
    let meta_path = storage_dir.join("meta.xml");
    let contents = std::fs::read_to_string(&meta_path).map_err(|e| ChuckError::FileRead {
        path: meta_path.clone(),
        source: e,
    })?;

    let doc = roxmltree::Document::parse(&contents).map_err(|e| ChuckError::XmlParse {
        path: meta_path,
        source: e,
    })?;

    // Find the core element
    let core_node = doc
        .descendants()
        .find(|n| n.has_tag_name("core"))
        .ok_or(ChuckError::NoCoreFiles)?;

    // Parse core files
    let core_files: Vec<PathBuf> = core_node
        .descendants()
        .filter(|n| n.has_tag_name("location"))
        .filter_map(|n| n.text())
        .map(|text| storage_dir.join(text))
        .collect();

    if core_files.is_empty() {
        return Err(ChuckError::NoCoreFiles);
    }

    let core_id_column = parse_core_id_column(core_node, "id");

    let core_id_column = core_id_column.unwrap_or_else(|| {
        log::warn!("Could not determine core ID column from meta.xml, defaulting to 'occurrenceID'");
        "occurrenceID".to_string()
    });

    let core_delimiter = parse_delimiter(core_node.attribute("fieldsTerminatedBy"));
    let core_quote = parse_quote(core_node.attribute("fieldsEnclosedBy"));

    // Parse extensions (only supported types)
    let extensions: Vec<ExtensionInfo> = doc
        .descendants()
        .filter(|n| n.has_tag_name("extension"))
        .filter_map(|ext_node| {
            let row_type = ext_node.attribute("rowType")?;

            // Try to map rowType to DwcaExtension
            let extension = chuck_core::DwcaExtension::from_row_type(row_type)?;

            // Extract location from <files><location>...</location></files>
            let location_text = ext_node
                .descendants()
                .filter(|n| n.has_tag_name("location"))
                .filter_map(|n| n.text())
                .next()?;

            let location = storage_dir.join(location_text);

            let ext_core_id_column = parse_core_id_column(ext_node, "coreid")
                .ok_or_else(|| ChuckError::NoExtensionCoreId(row_type.to_string()));

            let delimiter = parse_delimiter(ext_node.attribute("fieldsTerminatedBy"));

            // Extract field declarations: (index, term_name) for each <field>
            let fields: Vec<(usize, String)> = ext_node
                .descendants()
                .filter(|n| n.has_tag_name("field"))
                .filter_map(|field_node| {
                    let index = field_node.attribute("index")?
                        .parse::<usize>().ok()?;
                    let term = field_node.attribute("term")?;
                    let term_name = term.rsplit('/')
                        .next()
                        .or_else(|| term.rsplit('#').next())?;
                    Some((index, term_name.to_string()))
                })
                .collect();

            Some(ExtensionInfo {
                row_type: row_type.to_string(),
                location,
                extension,
                core_id_column: ext_core_id_column.unwrap(),
                fields,
                delimiter,
            })
        })
        .collect();

    Ok(MetaXmlInfo { core_files, core_id_column, core_delimiter, core_quote, extensions })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    struct UnzippedArchiveFixture {
        _temp: tempfile::TempDir,
        storage_dir: PathBuf,
    }

    impl UnzippedArchiveFixture {
        fn new(meta_xml: &str) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let storage_dir = temp.path().to_path_buf();
            let meta_path = storage_dir.join("meta.xml");
            let mut file = std::fs::File::create(&meta_path).unwrap();
            file.write_all(meta_xml.as_bytes()).unwrap();
            Self { _temp: temp, storage_dir }
        }

        fn with_structure(
            archive_name: &str,
            files: &[(&str, &[u8])],
            create_db: bool,
        ) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let storage_dir = temp.path().join(format!("{archive_name}-abc123"));
            std::fs::create_dir_all(&storage_dir).unwrap();

            for (filename, content) in files {
                let file_path = storage_dir.join(filename);
                let mut file = std::fs::File::create(&file_path).unwrap();
                file.write_all(content).unwrap();
            }

            if create_db {
                let csv_paths: Vec<PathBuf> = files
                    .iter()
                    .filter(|(name, _)| name.ends_with(".csv"))
                    .map(|(name, _)| storage_dir.join(name))
                    .collect();

                if !csv_paths.is_empty() {
                    let db_name = archive_name
                        .strip_suffix(".zip")
                        .unwrap_or(archive_name);
                    let db_path = storage_dir.join(format!("{db_name}.db"));
                    let db = Database::create_from_core_files(
                        &csv_paths, &[], &db_path, "occurrenceID",
                    ).unwrap();
                    drop(db);
                }
            }

            Self { _temp: temp, storage_dir }
        }

        fn dir(&self) -> &Path {
            &self.storage_dir
        }

        fn base_dir(&self) -> &Path {
            self._temp.path()
        }
    }

    struct ZippedArchiveFixture {
        _temp: tempfile::TempDir,
        archive_path: PathBuf,
        base_dir: PathBuf,
    }

    impl ZippedArchiveFixture {
        fn new(files: Option<&[(&str, &[u8])]>) -> Self {
            let files = files.unwrap_or(&[
                ("meta.xml", br#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core>
    <files>
      <location>occurrence.csv</location>
    </files>
  </core>
</archive>"#),
                ("occurrence.csv", b"id,name\n1,test\n"),
            ]);

            let temp = tempfile::tempdir().unwrap();
            let archive_path = temp.path().join("archive.zip");
            let base_dir = temp.path().join("base");

            let archive_file = std::fs::File::create(&archive_path).unwrap();
            let mut zip = zip::ZipWriter::new(archive_file);
            let options = zip::write::FileOptions::<()>::default();

            for (filename, content) in files {
                zip.start_file(*filename, options).unwrap();
                zip.write_all(content).unwrap();
            }
            zip.finish().unwrap();

            Self { _temp: temp, archive_path, base_dir }
        }

        fn archive_path(&self) -> &Path {
            &self.archive_path
        }

        fn base_dir(&self) -> &Path {
            &self.base_dir
        }
    }

    #[test]
    fn test_parse_meta_xml_recognizes_single_core() {
        let meta_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core>
    <files>
      <location>occurrence.csv</location>
    </files>
  </core>
</archive>"#;
        let fixture = UnzippedArchiveFixture::new(
            meta_xml
        );

        let result = parse_meta_xml(fixture.dir());
        assert!(result.is_ok());

        let meta = result.unwrap();
        assert_eq!(meta.core_files.len(), 1);
        assert_eq!(meta.core_files[0].file_name().unwrap(), "occurrence.csv");
        assert_eq!(meta.core_id_column, "occurrenceID");
        assert_eq!(meta.extensions.len(), 0);
    }

    #[test]
    fn test_parse_meta_xml_multiple_cores() {
        let meta_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core>
    <files>
      <location>occurrence1.csv</location>
      <location>occurrence2.csv</location>
    </files>
  </core>
</archive>"#;
        let fixture = UnzippedArchiveFixture::new(
            meta_xml
        );

        let result = parse_meta_xml(fixture.dir());
        assert!(result.is_ok());

        let meta = result.unwrap();
        assert_eq!(meta.core_files.len(), 2);
        assert_eq!(meta.core_files[0].file_name().unwrap(), "occurrence1.csv");
        assert_eq!(meta.core_files[1].file_name().unwrap(), "occurrence2.csv");
        assert_eq!(meta.extensions.len(), 0);
    }

    #[test]
    fn test_parse_meta_xml_no_core_files() {
        let meta_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
</archive>"#;
        let fixture = UnzippedArchiveFixture::new(
            meta_xml
        );

        let result = parse_meta_xml(fixture.dir());
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_meta_xml_with_extensions() {
        let meta_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core>
    <files>
      <location>occurrence.csv</location>
    </files>
    <id index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </core>
  <extension encoding="UTF-8" rowType="http://rs.gbif.org/terms/1.0/Multimedia">
    <files>
      <location>multimedia.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </extension>
  <extension encoding="UTF-8" rowType="http://rs.tdwg.org/ac/terms/Multimedia">
    <files>
      <location>audiovisual.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </extension>
  <extension encoding="UTF-8" rowType="http://rs.tdwg.org/dwc/terms/Identification">
    <files>
      <location>identification.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </extension>
</archive>"#;
        let fixture = UnzippedArchiveFixture::new(
            meta_xml
        );

        let result = parse_meta_xml(fixture.dir());
        assert!(result.is_ok());

        let meta = result.unwrap();
        assert_eq!(meta.core_files.len(), 1);
        assert_eq!(meta.extensions.len(), 3);

        // Check that extensions are mapped correctly
        assert_eq!(meta.extensions[0].extension, chuck_core::DwcaExtension::SimpleMultimedia);
        assert_eq!(meta.extensions[0].extension.table_name(), "multimedia");
        assert_eq!(meta.extensions[0].row_type, "http://rs.gbif.org/terms/1.0/Multimedia");
        assert_eq!(meta.extensions[0].core_id_column, "gbifID");
        assert_eq!(meta.extensions[0].location.file_name().unwrap(), "multimedia.csv");

        assert_eq!(meta.extensions[1].extension, chuck_core::DwcaExtension::Audiovisual);
        assert_eq!(meta.extensions[1].extension.table_name(), "audiovisual");
        assert_eq!(meta.extensions[1].row_type, "http://rs.tdwg.org/ac/terms/Multimedia");
        assert_eq!(meta.extensions[1].core_id_column, "gbifID");
        assert_eq!(meta.extensions[1].location.file_name().unwrap(), "audiovisual.csv");

        assert_eq!(meta.extensions[2].extension, chuck_core::DwcaExtension::Identifications);
        assert_eq!(meta.extensions[2].extension.table_name(), "identifications");
        assert_eq!(meta.extensions[2].row_type, "http://rs.tdwg.org/dwc/terms/Identification");
        assert_eq!(meta.extensions[2].core_id_column, "gbifID");
        assert_eq!(meta.extensions[2].location.file_name().unwrap(), "identification.csv");
    }

    #[test]
    fn test_parse_meta_xml_filters_unsupported_extensions() {
        let meta_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core>
    <files>
      <location>occurrence.csv</location>
    </files>
    <id index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </core>
  <extension encoding="UTF-8" rowType="http://rs.gbif.org/terms/1.0/Multimedia">
    <files>
      <location>multimedia.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </extension>
  <extension encoding="UTF-8" rowType="http://rs.tdwg.org/dwc/terms/Occurrence">
    <files>
      <location>verbatim.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </extension>
  <extension encoding="UTF-8" rowType="http://rs.tdwg.org/dwc/terms/Identification">
    <files>
      <location>identification.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </extension>
</archive>"#;
        let fixture = UnzippedArchiveFixture::new(
            meta_xml
        );

        let result = parse_meta_xml(fixture.dir());
        assert!(result.is_ok());

        let meta = result.unwrap();
        assert_eq!(meta.core_files.len(), 1);

        // Should only have 2 extensions (Multimedia and Identification)
        // Occurrence extension should be filtered out as unsupported
        assert_eq!(meta.extensions.len(), 2);

        assert_eq!(meta.extensions[0].extension, chuck_core::DwcaExtension::SimpleMultimedia);
        assert_eq!(meta.extensions[0].extension.table_name(), "multimedia");
        assert_eq!(meta.extensions[0].core_id_column, "gbifID");
        assert_eq!(meta.extensions[1].extension, chuck_core::DwcaExtension::Identifications);
        assert_eq!(meta.extensions[1].extension.table_name(), "identifications");
        assert_eq!(meta.extensions[1].core_id_column, "gbifID");

        // Verify Occurrence extension was not included
        assert!(!meta.extensions.iter().any(|ext| ext.row_type == "http://rs.tdwg.org/dwc/terms/Occurrence"));
    }

    #[test]
    fn test_parse_meta_xml_detects_gbif_id_column() {
        let meta_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core encoding="UTF-8" rowType="http://rs.tdwg.org/dwc/terms/Occurrence">
    <files>
      <location>occurrence.csv</location>
    </files>
    <id index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
    <field index="1" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
  </core>
  <extension encoding="UTF-8" rowType="http://rs.gbif.org/terms/1.0/Multimedia">
    <files>
      <location>multimedia.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </extension>
</archive>"#;
        let fixture = UnzippedArchiveFixture::new(
            meta_xml
        );

        let result = parse_meta_xml(fixture.dir());
        assert!(result.is_ok());

        let meta = result.unwrap();
        assert_eq!(meta.core_files.len(), 1);
        assert_eq!(meta.core_id_column, "gbifID");
        assert_eq!(meta.extensions.len(), 1);

        // Should detect gbifID as the core ID column
        assert_eq!(meta.extensions[0].core_id_column, "gbifID");
    }

    #[test]
    fn test_opening_new_archive_removes_other_archive_directories() {
        let fixture1 = ZippedArchiveFixture::new(None);
        let fixture2 = ZippedArchiveFixture::new(None);

        // Open first archive
        let archive1 = Archive::open(fixture1.archive_path(), fixture1.base_dir(), |_| {}).unwrap();
        let storage_dir1 = archive1.storage_dir.clone();
        assert!(storage_dir1.exists());

        // Drop first archive before opening second - on Windows, files are locked while open
        drop(archive1);

        // Open second archive using the same base directory
        let archive2 = Archive::open(fixture2.archive_path(), fixture1.base_dir(), |_| {}).unwrap();
        let storage_dir2 = archive2.storage_dir.clone();

        // After opening the second archive, the first archive's directory should be removed
        assert!(
            !storage_dir1.exists(),
            "First archive directory should be removed after opening second archive"
        );
        assert!(
            storage_dir2.exists(),
            "Second archive directory should exist"
        );
    }

    #[test]
    fn test_create_storage_dir() {
        let temp = tempfile::tempdir().unwrap();
        let test_archive = temp.path().join("test_archive.zip");
        let base_dir = temp.path().join("storage");

        // Create a test file
        let mut file = std::fs::File::create(&test_archive).unwrap();
        file.write_all(b"test content").unwrap();

        let result = create_storage_dir(&test_archive, &base_dir);
        assert!(result.is_ok());

        let storage_dir = result.unwrap();
        assert!(storage_dir.exists());
        assert!(storage_dir.starts_with(&base_dir));
    }

    #[test]
    fn test_current_with_existing_archive() {
        let fixture = UnzippedArchiveFixture::with_structure(
            "test_archive.zip",
            &[
                ("meta.xml", br#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core>
    <files>
      <location>occurrence.csv</location>
    </files>
  </core>
</archive>"#),
                ("occurrence.csv", b"id,name\n1,test\n"),
            ],
            true,
        );

        let current_archive = Archive::current(fixture.base_dir()).unwrap();
        assert_eq!(current_archive.name, "test_archive.zip");
        assert_eq!(current_archive.storage_dir, fixture.dir());
        assert_eq!(current_archive.core_count().unwrap(), 1);
    }

    #[test]
    fn test_current_with_no_archive() {
        let temp = tempfile::tempdir().unwrap();
        let base_dir = temp.path().join("no_archive");

        let result = Archive::current(&base_dir);
        assert!(result.is_err());

        // Also test with empty directory
        std::fs::create_dir_all(&base_dir).unwrap();
        let result = Archive::current(&base_dir);
        assert!(result.is_err());
    }

    #[test]
    fn test_current_extracts_name_with_dashes() {
        let fixture = UnzippedArchiveFixture::with_structure(
            "kueda-2017.zip",
            &[
                ("meta.xml", br#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core>
    <files>
      <location>occurrence.csv</location>
    </files>
  </core>
</archive>"#),
                ("occurrence.csv", b"id,name\n1,test\n"),
            ],
            true,
        );

        let current_archive = Archive::current(fixture.base_dir()).unwrap();
        assert_eq!(current_archive.name, "kueda-2017.zip");
    }

    #[test]
    fn test_current_returns_core_id_column() {
        let fixture = UnzippedArchiveFixture::with_structure(
            "kueda-2017.zip",
            &[
                ("meta.xml", br#"<?xml version="1.0" encoding="UTF-8"?>
<archive>
  <core>
    <files>
      <location>occurrence.csv</location>
    </files>
    <id index="0" />
    <field index="1" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
    <field index="0" term="http://rs.gbif.org/terms/1.0/gbifID"/>
  </core>
</archive>"#),
                ("occurrence.csv", b"gbifID,occurrenceID\n1,2\n"),
            ],
            true,
        );

        let current_archive = Archive::current(fixture.base_dir()).unwrap();
        assert_eq!(current_archive.core_id_column, "gbifID");
    }

    #[test]
    fn test_lazy_photo_extraction() {
        use std::io::Write;

        // Create a test archive with photos
        let temp = tempfile::tempdir().unwrap();
        let temp_dir = temp.path().to_path_buf();

        // Create a simple ZIP archive with photos
        let archive_path = temp_dir.join("test.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        let options: zip::write::FileOptions<()> = zip::write::FileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o644);

        // Add meta.xml
        let meta_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<archive xmlns="http://rs.tdwg.org/dwc/text/">
  <core rowType="http://rs.tdwg.org/dwc/terms/Occurrence" encoding="UTF-8" fieldsTerminatedBy="," linesTerminatedBy="\n" fieldsEnclosedBy='"' ignoreHeaderLines="1">
    <files>
      <location>occurrence.csv</location>
    </files>
    <id index="0" />
    <field index="0" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
  </core>
  <extension rowType="http://rs.gbif.org/terms/1.0/Multimedia" encoding="UTF-8" fieldsTerminatedBy="," linesTerminatedBy="\n" fieldsEnclosedBy='"' ignoreHeaderLines="1">
    <files>
      <location>multimedia.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
    <field index="1" term="http://purl.org/dc/terms/identifier"/>
  </extension>
</archive>"#;
        zip.start_file("meta.xml", options).unwrap();
        zip.write_all(meta_xml).unwrap();

        // Add occurrence.csv
        let occurrence_csv = b"occurrenceID\n1\n";
        zip.start_file("occurrence.csv", options).unwrap();
        zip.write_all(occurrence_csv).unwrap();

        // Add multimedia.csv with photo reference
        let multimedia_csv = b"occurrenceID,identifier\n1,media/2024/01/01/test.jpg\n";
        zip.start_file("multimedia.csv", options).unwrap();
        zip.write_all(multimedia_csv).unwrap();

        // Add a photo file
        let photo_data = b"fake jpeg data";
        zip.start_file("media/2024/01/01/test.jpg", options).unwrap();
        zip.write_all(photo_data).unwrap();

        zip.finish().unwrap();

        // Open the archive (photos should NOT be extracted)
        let base_dir = temp_dir.join("storage");
        let archive = Archive::open(&archive_path, &base_dir, |_| {}).unwrap();

        // Verify photos were not extracted during open
        let media_dir = archive.storage_dir.join("media");
        assert!(!media_dir.exists(), "Photos should not be extracted during archive open");

        // Verify archive.zip was created (hard link)
        let archive_zip = archive.storage_dir.join("archive.zip");
        assert!(archive_zip.exists(), "archive.zip hard link should exist");

        // Verify cache is empty initially
        let cache_dir = archive.storage_dir.join("photo_cache");
        let photo_cache = crate::photo_cache::PhotoCache::new(&cache_dir);
        let cache_size = photo_cache.get_cache_size().unwrap();
        assert_eq!(cache_size, 0, "Cache should be empty initially");

        // Request the photo (should extract on demand)
        let cached_path = archive.get_photo("media/2024/01/01/test.jpg").unwrap();
        assert!(std::path::Path::new(&cached_path).exists(), "Photo should be extracted to cache");

        // Verify it's in the cache directory
        assert!(cached_path.contains("photo_cache"), "Photo should be in photo_cache directory");

        // Verify cache size is updated
        let cache_size = photo_cache.get_cache_size().unwrap();
        assert!(cache_size > 0, "Cache size should be non-zero after extraction");

        // Request the same photo again (should come from cache)
        let cached_path2 = archive.get_photo("media/2024/01/01/test.jpg").unwrap();
        assert_eq!(cached_path, cached_path2, "Second request should return same cached path");

        // Verify the photo content
        let content = std::fs::read(&cached_path).unwrap();
        assert_eq!(content, photo_data, "Cached photo content should match original");

    }

    #[test]
    fn test_archive_info_includes_available_columns() {
        let meta_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<archive xmlns="http://rs.tdwg.org/dwc/text/">
  <core rowType="http://rs.tdwg.org/dwc/terms/Occurrence">
    <files><location>occurrence.csv</location></files>
    <id index="0"/>
  </core>
</archive>"#;

        let csv_content = b"id,scientificName,eventDate\n\
                            1,Test species,2023-01-01\n";

        let files = &[
            ("meta.xml", &meta_xml[..]),
            ("occurrence.csv", &csv_content[..]),
        ];

        let fixture = ZippedArchiveFixture::new(Some(files));
        let archive = Archive::open(fixture.archive_path(), fixture.base_dir(), |_| {}).unwrap();

        let info = archive.info().unwrap();

        assert!(info.available_columns.len() >= 3);
        assert!(info.available_columns.contains(&"id".to_string()));
        assert!(info.available_columns.contains(&"scientificName".to_string()));
        assert!(info.available_columns.contains(&"eventDate".to_string()));
    }

    #[test]
    fn test_query_tile_returns_occurrences_with_text_core_id() {
        let meta_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<archive xmlns="http://rs.tdwg.org/dwc/text/">
  <core rowType="http://rs.tdwg.org/dwc/terms/Occurrence">
    <files><location>occurrence.csv</location></files>
    <id index="0"/>
    <field index="0" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
    <field index="1" term="http://rs.tdwg.org/dwc/terms/decimalLatitude"/>
    <field index="2" term="http://rs.tdwg.org/dwc/terms/decimalLongitude"/>
    <field index="3" term="http://rs.tdwg.org/dwc/terms/scientificName"/>
  </core>
</archive>"#;

        // Create CSV with text occurrenceID values and coordinates
        let csv_content = b"occurrenceID,decimalLatitude,decimalLongitude,scientificName
obs123,37.7749,-122.4194,Quercus agrifolia
obs456,37.8044,-122.2712,Sequoia sempervirens
obs789,34.0522,-118.2437,Pinus coulteri
";

        let fixture = UnzippedArchiveFixture::with_structure(
            "test.zip",
            &[
                ("meta.xml", meta_xml),
                ("occurrence.csv", csv_content),
            ],
            true, // create database
        );

        let archive = Archive::current(fixture.base_dir()).unwrap();

        // Query a tile that should contain the San Francisco area points
        let results = archive.query_tile(
            -123.0, // west
            37.0,   // south
            -122.0, // east
            38.0,   // north
            10,     // high zoom - no sampling
            SearchParams::default(),
        ).unwrap();

        // Should return 2 points (obs123 and obs456) in the SF Bay Area
        assert_eq!(results.len(), 2);

        // Verify the results have the expected structure (core_id, lat, lng, name)
        let core_ids: Vec<_> = results.iter().map(|(id, _, _, _)| id.clone()).collect();
        assert!(core_ids.contains(&"obs123".to_string()));
        assert!(core_ids.contains(&"obs456".to_string()));

        // Verify coordinates are preserved
        let first_point = results.iter().find(|(id, _, _, _)| id == "obs123").unwrap();
        assert_eq!(first_point.1, 37.7749); // latitude
        assert_eq!(first_point.2, -122.4194); // longitude
        assert_eq!(first_point.3, Some("Quercus agrifolia".to_string())); // scientific name
    }

    #[test]
    fn test_get_photo_works_after_reopening_archive() {
        use std::io::Write;

        // Create a test archive with photos
        let temp = tempfile::tempdir().unwrap();
        let temp_dir = temp.path().to_path_buf();

        // Create a simple ZIP archive with photos
        let archive_path = temp_dir.join("test.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        let options: zip::write::FileOptions<()> = zip::write::FileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o644);

        // Add meta.xml
        let meta_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<archive xmlns="http://rs.tdwg.org/dwc/text/">
  <core rowType="http://rs.tdwg.org/dwc/terms/Occurrence" encoding="UTF-8" fieldsTerminatedBy="," linesTerminatedBy="\n" fieldsEnclosedBy='"' ignoreHeaderLines="1">
    <files>
      <location>occurrence.csv</location>
    </files>
    <id index="0" />
    <field index="0" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
  </core>
  <extension rowType="http://rs.gbif.org/terms/1.0/Multimedia" encoding="UTF-8" fieldsTerminatedBy="," linesTerminatedBy="\n" fieldsEnclosedBy='"' ignoreHeaderLines="1">
    <files>
      <location>multimedia.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
    <field index="1" term="http://purl.org/dc/terms/identifier"/>
  </extension>
</archive>"#;
        zip.start_file("meta.xml", options).unwrap();
        zip.write_all(meta_xml).unwrap();

        // Add occurrence.csv
        let occurrence_csv = b"occurrenceID\n1\n";
        zip.start_file("occurrence.csv", options).unwrap();
        zip.write_all(occurrence_csv).unwrap();

        // Add multimedia.csv with photo reference
        let multimedia_csv = b"occurrenceID,identifier\n1,media/photo.jpg\n";
        zip.start_file("multimedia.csv", options).unwrap();
        zip.write_all(multimedia_csv).unwrap();

        // Add a photo file
        let photo_data = b"fake jpeg data";
        zip.start_file("media/photo.jpg", options).unwrap();
        zip.write_all(photo_data).unwrap();

        zip.finish().unwrap();

        // Open the archive initially (this works because db is read-write)
        let base_dir = temp_dir.join("storage");
        let archive = Archive::open(&archive_path, &base_dir, |_| {}).unwrap();

        // Drop the archive to release the database connection
        drop(archive);

        // Re-open using Archive::current() (simulates app restart)
        let archive = Archive::current(&base_dir).unwrap();

        // This should work - but currently fails with read-only database error
        let cached_path = archive.get_photo("media/photo.jpg").unwrap();
        assert!(std::path::Path::new(&cached_path).exists(), "Photo should be extracted to cache");

        // Verify the photo content
        let content = std::fs::read(&cached_path).unwrap();
        assert_eq!(content, photo_data, "Cached photo content should match original");

    }

    #[test]
    fn test_remove_data_files_removes_core_files() {
        let temp = tempfile::tempdir().unwrap();
        let core1 = temp.path().join("occurrence.csv");
        let core2 = temp.path().join("occurrence2.csv");
        std::fs::write(&core1, b"id\n1\n").unwrap();
        std::fs::write(&core2, b"id\n2\n").unwrap();

        remove_data_files(&[core1.clone(), core2.clone()], &[]);

        assert!(!core1.exists(), "core file 1 should be removed");
        assert!(!core2.exists(), "core file 2 should be removed");
    }

    #[test]
    fn test_remove_data_files_removes_extension_files() {
        let temp = tempfile::tempdir().unwrap();
        let ext_path = temp.path().join("multimedia.csv");
        std::fs::write(&ext_path, b"id,url\n1,http://example.com\n").unwrap();

        let ext = ExtensionInfo {
            row_type: "http://rs.gbif.org/terms/1.0/Multimedia".to_string(),
            location: ext_path.clone(),
            extension: chuck_core::DwcaExtension::SimpleMultimedia,
            core_id_column: "gbifID".to_string(),
            fields: vec![],
            delimiter: ',',
        };

        remove_data_files(&[], &[ext]);

        assert!(!ext_path.exists(), "extension file should be removed");
    }

    #[test]
    fn test_remove_data_files_tolerates_missing_files() {
        let temp = tempfile::tempdir().unwrap();
        let nonexistent = temp.path().join("does_not_exist.csv");

        // Should not panic even if file doesn't exist
        remove_data_files(&[nonexistent], &[]);
    }

    #[test]
    fn test_archive_open_removes_data_files_after_import() {
        let meta_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<archive xmlns="http://rs.tdwg.org/dwc/text/">
  <core rowType="http://rs.tdwg.org/dwc/terms/Occurrence" encoding="UTF-8"
        fieldsTerminatedBy="," linesTerminatedBy="\n" fieldsEnclosedBy='"'
        ignoreHeaderLines="1">
    <files>
      <location>occurrence.csv</location>
    </files>
    <id index="0" />
    <field index="0" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
  </core>
  <extension rowType="http://rs.gbif.org/terms/1.0/Multimedia" encoding="UTF-8"
             fieldsTerminatedBy="," linesTerminatedBy="\n" fieldsEnclosedBy='"'
             ignoreHeaderLines="1">
    <files>
      <location>multimedia.csv</location>
    </files>
    <coreid index="0" />
    <field index="0" term="http://rs.tdwg.org/dwc/terms/occurrenceID"/>
    <field index="1" term="http://purl.org/dc/terms/identifier"/>
  </extension>
</archive>"#;
        let occurrence_csv = b"occurrenceID\n1\n";
        let multimedia_csv = b"occurrenceID,identifier\n1,http://example.com/photo.jpg\n";

        let fixture = ZippedArchiveFixture::new(Some(&[
            ("meta.xml", &meta_xml[..]),
            ("occurrence.csv", &occurrence_csv[..]),
            ("multimedia.csv", &multimedia_csv[..]),
        ]));

        let archive = Archive::open(fixture.archive_path(), fixture.base_dir(), |_| {}).unwrap();
        let storage = archive.storage_dir.clone();

        assert!(!storage.join("occurrence.csv").exists(), "core csv should be removed after import");
        assert!(!storage.join("multimedia.csv").exists(), "extension csv should be removed after import");
    }

    #[test]
    fn test_get_photo_normalizes_backslash_paths() {
        use std::io::Write;

        // Create a test archive with a photo stored using forward slashes (ZIP standard)
        let temp = tempfile::tempdir().unwrap();
        let temp_dir = temp.path().to_path_buf();

        let archive_path = temp_dir.join("test.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        let options: zip::write::FileOptions<()> = zip::write::FileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o644);

        // Add meta.xml
        let meta_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<archive xmlns="http://rs.tdwg.org/dwc/text/">
  <core rowType="http://rs.tdwg.org/dwc/terms/Occurrence">
    <files><location>occurrence.csv</location></files>
    <id index="0"/>
  </core>
</archive>"#;
        zip.start_file("meta.xml", options).unwrap();
        zip.write_all(meta_xml).unwrap();

        let occurrence_csv = b"id\n1\n";
        zip.start_file("occurrence.csv", options).unwrap();
        zip.write_all(occurrence_csv).unwrap();

        // Add a photo file using forward slashes (ZIP standard)
        let photo_data = b"fake jpeg data for backslash test";
        zip.start_file("media/2022/03/05/181762695.jpg", options).unwrap();
        zip.write_all(photo_data).unwrap();

        zip.finish().unwrap();

        let base_dir = temp_dir.join("storage");
        let archive = Archive::open(&archive_path, &base_dir, |_| {}).unwrap();

        // Request the photo using backslash path (Windows-style)
        // This simulates what happens when paths from data contain backslashes
        let cached_path = archive.get_photo(r"media\2022\03\05\181762695.jpg").unwrap();
        assert!(std::path::Path::new(&cached_path).exists(), "Photo should be extracted");

        let content = std::fs::read(&cached_path).unwrap();
        assert_eq!(content, photo_data, "Photo content should match");

    }
}

