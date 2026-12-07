//! Persistent metadata for firmware registered in a desktop library.

use super::{managed_name, same_reference, DIRECTORY};
use crate::kickstarts::{identify, sha256, Entry, OfficialRelease, RELEASE, VERIFIED_PAL_BOOT};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const NAME: &str = "kickstarts.json";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Recognition {
    OfficialRelease(String),
    Custom,
}

#[derive(Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Support {
    PalA500Boot,
    Unverified,
}

impl Support {
    fn for_digest(digest: &str) -> Self {
        if digest == VERIFIED_PAL_BOOT {
            Self::PalA500Boot
        } else {
            Self::Unverified
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) reference: String,
    recognition: Recognition,
    support: Support,
    pub(super) sha256: String,
}

impl Record {
    pub(super) fn new(reference: String, bytes: &[u8]) -> Self {
        let sha256 = sha256(bytes);
        let recognition = identify(bytes).map_or(Recognition::Custom, |release| {
            Recognition::OfficialRelease(release.name.into())
        });
        Self {
            reference,
            recognition,
            support: Support::for_digest(&sha256),
            sha256,
        }
    }

    fn release(&self) -> Option<&'static OfficialRelease> {
        match &self.recognition {
            Recognition::OfficialRelease(name) if name == RELEASE.name => Some(&RELEASE),
            _ => None,
        }
    }

    fn filename(&self) -> &str {
        self.reference
            .strip_prefix(DIRECTORY)
            .and_then(|suffix| suffix.strip_prefix('/'))
            .unwrap_or_default()
    }

    fn validate(&self) -> Result<(), String> {
        if !managed_name(self.filename()) {
            return Err(format!("invalid managed path {}", self.reference));
        }
        if self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(format!("invalid SHA-256 for {}", self.reference));
        }
        if self.release().is_none()
            && (matches!(self.recognition, Recognition::OfficialRelease(_))
                || self.support == Support::PalA500Boot)
        {
            return Err(format!(
                "invalid release recognition for {}",
                self.reference
            ));
        }
        if self.support != Support::for_digest(&self.sha256) {
            return Err(format!("invalid support status for {}", self.reference));
        }
        Ok(())
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Data {
    entries: Vec<Record>,
}

pub(super) struct Inventory {
    path: PathBuf,
    data: Data,
}

impl Inventory {
    pub(super) fn read(root: &Path) -> Result<Self, String> {
        let path = root.join(NAME);
        let mut data = if let Some(bytes) = read_optional(&path)? {
            serde_json::from_slice::<Data>(&bytes)
                .map_err(|error| format!("Invalid {}: {error}", path.display()))?
        } else {
            Data::default()
        };
        for (index, record) in data.entries.iter().enumerate() {
            record
                .validate()
                .map_err(|error| format!("Invalid {}: {error}", path.display()))?;
            if data.entries[..index]
                .iter()
                .any(|other| same_reference(&record.reference, &other.reference))
            {
                return Err(format!(
                    "Invalid {}: duplicate path {}",
                    path.display(),
                    record.reference
                ));
            }
        }
        data.entries.sort_by(|a, b| a.reference.cmp(&b.reference));
        Ok(Self { path, data })
    }

    pub(super) fn find(&self, reference: &str) -> Option<&Record> {
        self.data
            .entries
            .iter()
            .find(|record| same_reference(&record.reference, reference))
    }

    pub(super) fn insert(&mut self, record: Record) {
        self.data.entries.push(record);
        self.data
            .entries
            .sort_by(|a, b| a.reference.cmp(&b.reference));
    }

    pub(super) fn remove(&mut self, reference: &str) {
        self.data
            .entries
            .retain(|record| !same_reference(&record.reference, reference));
    }

    pub(super) fn into_entries(self) -> Vec<Entry> {
        self.data
            .entries
            .into_iter()
            .map(|record| Entry {
                filename: record.filename().into(),
                release: record.release(),
                verified_pal_boot: record.support == Support::PalA500Boot,
                reference: record.reference,
            })
            .collect()
    }

    pub(super) fn stage(&self, root: &Path) -> Result<NamedTempFile, String> {
        let stage = || -> std::io::Result<NamedTempFile> {
            let mut pending = tempfile::Builder::new()
                .prefix(".kickstart-inventory-")
                .suffix(".pending")
                .tempfile_in(root)?;
            let bytes = serde_json::to_vec_pretty(&self.data)
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            pending.write_all(&bytes)?;
            pending.write_all(b"\n")?;
            pending.as_file().sync_all()?;
            Ok(pending)
        };
        stage().map_err(|error| format!("Could not prepare {}: {error}", self.path.display()))
    }

    pub(super) fn publish(&self, pending: NamedTempFile) -> Result<(), String> {
        pending
            .persist(&self.path)
            .map(drop)
            .map_err(|error| format!("Could not save {}: {}", self.path.display(), error.error))
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => match fs::symlink_metadata(path) {
            Err(absent) if absent.kind() == ErrorKind::NotFound => Ok(None),
            _ => Err(format!("Could not read {}: {error}", path.display())),
        },
        Err(error) => Err(format!("Could not read {}: {error}", path.display())),
    }
}
