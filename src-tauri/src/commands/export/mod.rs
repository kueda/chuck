mod csv;
mod data_package;
mod dwca;
mod groups;
mod kml;
mod table;
mod zip_file;

use std::path::Path;

use crate::commands::archive::get_archives_dir;
use crate::dwca::{Archive, ArchiveFormat};
use crate::error::Result;
use crate::search_params::SearchParams;

/// Escapes a CSV field value per RFC 4180
fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[tauri::command]
pub fn export_csv(
    app: tauri::AppHandle,
    search_params: SearchParams,
    path: String,
) -> Result<()> {
    csv::export_csv(app, search_params, path)
}

#[tauri::command]
pub fn export_kml(
    app: tauri::AppHandle,
    search_params: SearchParams,
    path: String,
) -> Result<()> {
    kml::export_kml(app, search_params, path)
}

#[tauri::command]
pub fn export_groups_csv(
    app: tauri::AppHandle,
    search_params: SearchParams,
    field_name: String,
    path: String,
) -> Result<()> {
    groups::export_groups_csv(app, search_params, field_name, path)
}

/// Exports to the open archive's own format
#[tauri::command]
pub fn export_archive(
    app: tauri::AppHandle,
    search_params: SearchParams,
    path: String,
) -> Result<()> {
    let archives_dir = get_archives_dir(app)?;
    let archive = Archive::current(&archives_dir)?;
    match archive.format {
        ArchiveFormat::DwcA => dwca::export_dwca_inner(archives_dir, search_params, path),
        ArchiveFormat::DwcDp => {
            data_package::export_data_package(&archive, &search_params, Path::new(&path))
        }
    }
}
