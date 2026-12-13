//! Machine preparation and persistence.

mod document;
pub mod machine;

pub use document::{
    read_metadata, replace_description, ManualProgress, SaveAssociation, SaveState, SaveStateError,
    SaveStateHeader, SavedDrive,
};
pub use machine::{DiskSource, MediaSources, RestoreSources, SourceImage};
