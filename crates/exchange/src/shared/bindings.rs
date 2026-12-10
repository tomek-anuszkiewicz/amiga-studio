//! Opaque disk bindings and write permission carried with image bytes.

use crate::media::DiskFile;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct WriteLease(pub(crate) u64);

#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
pub struct Reservation(pub(crate) std::sync::Arc<()>);

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::{DiskFile, WriteLease};
    use std::sync::Arc;

    #[derive(Debug, Clone)]
    pub struct BoundAdf {
        pub file: DiskFile,
        pub writable: bool,
        pub(crate) destination: DiskFile,
        pub(crate) label: String,
        pub(crate) identity: FileIdentity,
        pub(crate) reservation: Option<Arc<WriteLease>>,
    }

    impl BoundAdf {
        pub fn same_file(&self, other: &Self) -> bool {
            self.identity == other.identity
        }

        pub fn name(&self) -> String {
            self.label.clone()
        }

        pub(crate) fn disable_write(&mut self) {
            self.writable = false;
        }

        pub fn authorization_copy(&self) -> Self {
            Self {
                writable: false,
                reservation: None,
                ..self.clone()
            }
        }
    }

    #[derive(Debug)]
    pub struct BindingUpdate {
        pub(crate) writable: bool,
        pub(crate) replacement: Option<(FileIdentity, Arc<WriteLease>)>,
    }

    impl BoundAdf {
        pub(crate) fn write_binding(&self) -> Self {
            Self {
                writable: self.writable && self.reservation.is_some(),
                ..self.authorization_copy()
            }
        }

        pub(crate) fn apply_update(&mut self, update: BindingUpdate) {
            self.writable = update.writable;
            if let Some((identity, file)) = update.replacement {
                self.identity = identity;
                self.reservation = Some(file);
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FileIdentity {
        pub(crate) volume: u64,
        pub(crate) index: u64,
        pub(crate) created: Option<std::time::SystemTime>,
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub use native::{BindingUpdate, BoundAdf, FileIdentity};

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{DiskFile, Reservation};

    #[derive(Debug)]
    pub struct BoundAdf {
        pub file: DiskFile,
        pub writable: bool,
        pub(crate) reservation: Option<Reservation>,
        pub(crate) write_lease: std::sync::Weak<()>,
        pub(crate) name: String,
    }

    impl BoundAdf {
        pub fn same_file(&self, other: &Self) -> bool {
            self.file == other.file
        }
        pub fn name(&self) -> String {
            self.name.clone()
        }
        pub fn release_write(&mut self) {
            self.reservation = None;
            self.writable = false;
        }
        pub fn authorization_copy(&self) -> Self {
            Self {
                file: self.file.clone(),
                writable: false,
                reservation: None,
                write_lease: std::sync::Weak::new(),
                name: self.name.clone(),
            }
        }
    }

    #[derive(Debug, Clone)]
    pub struct BindingUpdate {
        pub(crate) writable: bool,
    }

    impl BoundAdf {
        pub(crate) fn write_binding(&self) -> Self {
            Self {
                writable: self.writable,
                write_lease: self.write_lease.clone(),
                ..self.authorization_copy()
            }
        }

        pub(crate) fn apply_update(&mut self, update: BindingUpdate) {
            if !update.writable {
                self.release_write();
            }
        }
    }
}
#[cfg(target_arch = "wasm32")]
pub use browser::{BindingUpdate, BoundAdf};
