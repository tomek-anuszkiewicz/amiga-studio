//! A native Kickstart file offered for a restore.

#[derive(Debug, Clone)]
pub struct RomFile {
    path: std::path::PathBuf,
    pub(crate) sha256: Option<String>,
}

impl RomFile {
    pub fn native(path: std::path::PathBuf, sha256: Option<String>) -> Self {
        Self { path, sha256 }
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }
}
