use std::path::Path;

use tempfile::NamedTempFile;

/// Moves a finished temp file to `dest`, replacing any file that's there. Both
/// need to be on the same filesystem.
///
/// `NamedTempFile::persist` can't do this on Windows if `dest` is open, and
/// Chuck keeps the archive it's showing open. `std::fs::rename` can.
pub fn replace_file(temp: NamedTempFile, dest: &Path) -> std::io::Result<()> {
    let temp_path = temp.into_temp_path().keep().map_err(|e| e.error)?;
    std::fs::rename(&temp_path, dest).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp_path);
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    fn temp_file(dir: &Path, content: &str) -> NamedTempFile {
        let mut temp = NamedTempFile::new_in(dir).unwrap();
        temp.write_all(content.as_bytes()).unwrap();
        temp
    }

    #[test]
    fn test_replaces_an_archive_that_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("mine.zip");
        std::fs::write(&dest, "old").unwrap();
        // This is how Chuck keeps an archive while showing it
        let link = dir.path().join("archive.zip");
        std::fs::hard_link(&dest, &link).unwrap();
        let mut open = std::fs::File::open(&link).unwrap();

        replace_file(temp_file(dir.path(), "new"), &dest).unwrap();

        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new");
        let mut content = String::new();
        open.read_to_string(&mut content).unwrap();
        assert_eq!(content, "old");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn test_removes_the_temp_file_if_it_cannot_be_moved() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("missing").join("mine.zip");
        assert!(replace_file(temp_file(dir.path(), "new"), &dest).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
