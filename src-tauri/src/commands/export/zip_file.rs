//! Writes the ZIP files that archives get exported to

use std::fs::File;
use std::path::Path;

use chuck_core::replace_file::replace_file;
use tempfile::NamedTempFile;
use zip::write::{FileOptions, ZipWriter};
use zip::CompressionMethod;

use crate::dwca::find_in_zip;
use crate::error::{ChuckError, Result};

/// Starts a ZIP that `save_zip` will move to `dest`. It can't be written there
/// directly because if the user picks the archive that's open, Chuck would be
/// overwriting what it's reading.
pub(super) fn create_zip(dest: &Path) -> Result<ZipWriter<NamedTempFile>> {
    let dir = dest.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = tempfile::Builder::new();
    // Temp files are only readable by their owner by default
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let file = builder
        .tempfile_in(dir)
        .map_err(|source| ChuckError::FileOpen { path: dest.to_path_buf(), source })?;
    Ok(ZipWriter::new(file))
}

pub(super) fn save_zip(zip: ZipWriter<NamedTempFile>, dest: &Path) -> Result<()> {
    let file = zip.finish().map_err(ChuckError::ArchiveExtraction)?;
    replace_file(file, dest)
        .map_err(|source| ChuckError::FileWrite { path: dest.to_path_buf(), source })
}

/// Copies media embedded in the open archive. Missing files are ignored.
pub(super) fn copy_embedded_files(
    storage_dir: &Path,
    paths: &[String],
    zip: &mut ZipWriter<NamedTempFile>,
) {
    if paths.is_empty() {
        return;
    }
    let Ok(file) = File::open(storage_dir.join("archive.zip")) else { return };
    let Ok(mut source) = zip::ZipArchive::new(file) else { return };
    for original in paths {
        let path = original.replace('\\', "/");
        let path = path.trim_start_matches("./");
        let lower = path.to_lowercase();
        let method = if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let options = FileOptions::<()>::default().compression_method(method);
        if let Ok(index) = find_in_zip(&source, original)
            && let Ok(mut file) = source.by_index(index)
            && zip.start_file(path, options).is_ok()
                && let Err(e) = std::io::copy(&mut file, zip) {
                    log::warn!("Failed to export {path}: {e}");
                }
    }
}
