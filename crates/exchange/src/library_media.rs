//! Native library manifest and source lookup shared by the catalog and mount adapter.

use super::machine_config::FLOPPY_DRIVE_COUNT;
use super::media::SourceImage;
use super::save_metadata::{SaveAssociation, SaveStateHeader};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameDisk {
    pub id: String,
    pub filename: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_writing: bool,
}

impl GameDisk {
    pub fn asset_path(&self, directory: &Path) -> Result<PathBuf, String> {
        validate_disk_filename(&self.filename)?;
        Ok(directory.join("disks").join(&self.filename))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameStartState {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameManifest {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub configuration: String,
    pub disks: Vec<GameDisk>,
    pub mounted: [Option<String>; FLOPPY_DRIVE_COUNT],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start_states: Vec<GameStartState>,
    pub artwork: Option<String>,
    pub description: Option<String>,
}

impl GameManifest {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() || self.title.trim().is_empty() {
            return Err("Game ID and title are required".into());
        }
        let mut ids = Vec::new();
        let mut filenames = std::collections::HashSet::new();
        for disk in &self.disks {
            if disk.id.is_empty() || ids.contains(&disk.id) {
                return Err("Disk IDs must be nonempty and unique".into());
            }
            ids.push(disk.id.clone());
            validate_disk_filename(&disk.filename)?;
            if !filenames.insert(&disk.filename) {
                return Err(format!("Disk filename collision: {}", disk.filename));
            }
        }
        for id in self.mounted.iter().flatten() {
            if !ids.contains(id) {
                return Err(format!("Unknown mounted disk ID: {id}"));
            }
        }
        self.validate_distinct_mounts(&self.mounted)?;
        for asset in [&self.artwork, &self.description].into_iter().flatten() {
            relative_asset(Path::new("."), asset)?;
        }
        Ok(())
    }

    pub fn validate_distinct_mounts(
        &self,
        mounted: &[Option<String>; FLOPPY_DRIVE_COUNT],
    ) -> Result<(), String> {
        for (drive, id) in mounted.iter().enumerate() {
            let Some(id) = id else { continue };
            if let Some(first) = mounted[..drive]
                .iter()
                .position(|other| other.as_ref() == Some(id))
            {
                let name = self
                    .disks
                    .iter()
                    .find(|disk| &disk.id == id)
                    .map_or(id.as_str(), |disk| disk.filename.as_str());
                return Err(format!(
                    "Disk {name} is assigned to both DF{first} and DF{drive}"
                ));
            }
        }
        Ok(())
    }

    pub fn validate_association(&self, association: &SaveAssociation) -> Result<(), String> {
        if association.game_id.as_deref() != Some(&self.id) {
            return Err("Save belongs to another game".into());
        }
        for id in association.mounted.iter().flatten() {
            if !self.disks.iter().any(|disk| &disk.id == id) {
                return Err(format!("Save refers to an unknown disk: {id}"));
            }
        }
        Ok(())
    }
}

pub fn relative_asset(directory: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if relative.is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!(
            "Asset must use a relative path inside the game directory: {relative}"
        ));
    }
    Ok(directory.join(path))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryGameLocation {
    pub directory: PathBuf,
    pub game_id: String,
}

impl LibraryGameLocation {
    pub fn resolve_current(&self) -> Result<ManifestEntry, String> {
        let directory = &self.directory;
        let manifest_path = directory.join("game.json");
        if manifest_path
            .try_exists()
            .map_err(|error| error.to_string())?
            || directory.is_dir()
        {
            let current = load_manifest(directory)
                .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
            return if current.id == self.game_id {
                Ok(ManifestEntry {
                    directory: directory.clone(),
                    manifest: current,
                })
            } else {
                Err("The game's entry changed on disk".into())
            };
        }
        let root = directory
            .parent()
            .ok_or("The game has no library directory")?;
        let (entries, errors) = discover_manifests(root)?;
        if has_duplicate_id(&errors, &self.game_id) {
            return Err("The game's current library entry is ambiguous".into());
        }
        let entry = entries
            .into_iter()
            .find(|entry| entry.manifest.id == self.game_id)
            .ok_or("The game's current library entry is unavailable")?;
        let manifest = load_manifest(&entry.directory)?;
        Ok(ManifestEntry {
            directory: entry.directory,
            manifest,
        })
    }
}

#[derive(Debug)]
pub struct ManifestEntry {
    pub directory: PathBuf,
    pub manifest: GameManifest,
}

pub fn discover_manifests(root: &Path) -> Result<(Vec<ManifestEntry>, Vec<String>), String> {
    let mut games: Vec<ManifestEntry> = Vec::new();
    let mut errors = Vec::new();
    let entries = std::fs::read_dir(root).map_err(|e| e.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_dir()
        {
            continue;
        }
        let directory = entry.path();
        let manifest_path = directory.join("game.json");
        match manifest_path.try_exists() {
            Ok(false) => continue,
            Ok(true) => {}
            Err(error) => {
                errors.push(format!("{}: {error}", manifest_path.display()));
                continue;
            }
        }
        let loaded = load_manifest(&directory).and_then(|manifest| {
            if games
                .iter()
                .any(|existing| existing.manifest.id == manifest.id)
            {
                return Err(duplicate_id_error(&manifest.id));
            }
            Ok(manifest)
        });
        match loaded {
            Ok(manifest) => games.push(ManifestEntry {
                directory,
                manifest,
            }),
            Err(error) => errors.push(format!("{}: {error}", manifest_path.display())),
        }
    }
    games.sort_by(|a, b| a.manifest.title.cmp(&b.manifest.title));
    Ok((games, errors))
}

pub fn require_unique_game_id(root: &Path, id: &str) -> Result<(), String> {
    let (_, errors) = discover_manifests(root)?;
    if has_duplicate_id(&errors, id) {
        return Err(duplicate_id_error(id));
    }
    Ok(())
}

pub fn load_manifest(directory: &Path) -> Result<GameManifest, String> {
    let bytes = std::fs::read(directory.join("game.json")).map_err(|e| e.to_string())?;
    let manifest: GameManifest = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    manifest.validate()?;
    Ok(manifest)
}

fn duplicate_id_error(id: &str) -> String {
    format!("Duplicate game ID: {id}")
}

pub fn has_duplicate_id(errors: &[String], id: &str) -> bool {
    let duplicate = duplicate_id_error(id);
    errors.iter().any(|error| error.ends_with(&duplicate))
}

pub fn is_adf(filename: &str) -> bool {
    filename
        .rsplit_once('.')
        .is_some_and(|(stem, suffix)| !stem.is_empty() && suffix.eq_ignore_ascii_case("adf"))
}

pub fn validate_disk_filename(filename: &str) -> Result<(), String> {
    // Use portable basenames across supported filesystems.
    let stem = filename
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    if !is_adf(filename)
        || filename.ends_with(['.', ' '])
        || filename
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        || filename.len() > 255
        || reserved
    {
        return Err(format!(
            "Invalid ADF filename: {filename:?}. Use a single portable ADF basename."
        ));
    }
    Ok(())
}

/// Check that a packaged start state can restore from the selected ROM and disks.
pub fn validate_packaged_save(
    bytes: &[u8],
    manifest: &GameManifest,
    rom: &SourceImage,
    disk_bytes: &[(&str, &[u8])],
) -> Result<(), String> {
    let saved = save_state::SaveState::from_bytes(bytes).map_err(|error| error.to_string())?;
    let association = SaveAssociation {
        game_id: saved.header.association.game_id.clone(),
        mounted: saved.header.association.mounted.clone(),
    };
    manifest.validate_association(&association)?;
    manifest.validate_distinct_mounts(&association.mounted)?;
    if !saved.rom_matches(&rom.bytes) {
        return Err("The start state's Kickstart differs from the game configuration".into());
    }
    let mut sources = save_state::MediaSources {
        rom: Some(save_state::SourceImage {
            name: rom.name.clone(),
            bytes: rom.bytes.clone(),
        }),
        ..Default::default()
    };
    for (drive, saved_drive) in saved.saved_drives().into_iter().enumerate() {
        let disk = association.mounted[drive].as_deref().and_then(|id| {
            let disk = manifest.disks.iter().find(|disk| disk.id == id)?;
            let (_, bytes) = disk_bytes.iter().find(|(key, _)| *key == id)?;
            Some(save_state::SourceImage {
                name: Some(disk.filename.clone()),
                bytes: bytes.to_vec(),
            })
        });
        if saved_drive.inserted != disk.is_some() {
            return Err(format!(
                "The saved disk for DF{drive} has no matching game association"
            ));
        }
        sources.disks[drive] = disk;
    }
    saved.restore(&sources).map_err(|error| error.to_string())?;
    Ok(())
}

pub fn read_validated_save_header(bytes: &[u8]) -> Result<SaveStateHeader, String> {
    let header = save_state::SaveState::from_bytes(bytes)
        .map_err(|error| error.to_string())?
        .header;
    Ok(SaveStateHeader {
        timestamp: header.timestamp,
        screenshot_png: header.screenshot_png,
        association: SaveAssociation {
            game_id: header.association.game_id,
            mounted: header.association.mounted,
        },
        read_only: header.read_only,
        description: header.description,
    })
}
