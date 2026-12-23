use serde::{Deserialize, Serialize};

/// The ways of packaging Darwin Core data that Chuck reads and writes
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveFormat {
    /// Darwin Core Archive, described by meta.xml
    #[default]
    DwcA,
    /// Darwin Core Data Package, described by datapackage.json
    DwcDp,
}
