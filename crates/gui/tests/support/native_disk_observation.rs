//! Inspect registered disk sources from the native test window.

use super::{source, Source};
use exchange::media::DiskSource;
use std::path::PathBuf;

/// Find the native path registered by this GUI.
pub fn native_disk_path(id: &DiskSource) -> Option<PathBuf> {
    match source(*id)? {
        Source::File(path) => Some(path),
        Source::Inline { .. } => None,
    }
}
