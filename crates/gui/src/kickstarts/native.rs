//! File-backed Kickstart entries in a native Game Library.

mod inventory;

use super::{sha256, validate_size, Entry};
use crate::library_catalog::{rom_path, CatalogWrite};
use crate::player_config::ConfigurationCatalog;
use debugger::SourceImage;
use inventory::{Inventory, Record};
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const DIRECTORY: &str = "kickstarts";
const LEGACY_REFERENCE: &str = "_shared/kickstart-1.3.rom";
const ADOPTED_NAME: &str = "kickstart-1.3.rom";

pub fn read_image(path: &Path) -> Result<SourceImage, String> {
    let result = || -> io::Result<_> {
        let file = fs::File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("expected a file"));
        }
        Ok((file, metadata.len()))
    };
    let location = path.display().to_string();
    let (file, size) = result().map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            format!("Could not read Kickstart {location}: file is missing")
        } else {
            format!("Could not read Kickstart {location}: {error}")
        }
    })?;
    validate_size(&location, size)?;
    let mut bytes = Vec::with_capacity(physical_memory::KICKSTART_ROM_SIZE);
    file.take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read Kickstart {location}: {error}"))?;
    validate_size(&location, bytes.len() as u64)?;
    Ok(SourceImage {
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        bytes,
    })
}

fn managed_paths(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let directory = root.join(DIRECTORY);
    let items = match fs::read_dir(&directory) {
        Ok(items) => items,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("Could not read {}: {error}", directory.display())),
    };
    let mut paths = Vec::new();
    for item in items {
        let item =
            item.map_err(|error| format!("Could not read {}: {error}", directory.display()))?;
        let filename = item.file_name();
        if let Some(name) = filename.to_str().filter(|name| managed_name(name)) {
            let kind = item
                .file_type()
                .map_err(|error| format!("Could not inspect {}: {error}", item.path().display()))?;
            if kind.is_file() {
                paths.push((format!("{DIRECTORY}/{name}"), item.path()));
            }
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn managed_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':', '\0'])
        && !(name.starts_with(".kickstart-") && name.ends_with(".pending"))
}

pub(crate) fn entries(root: &Path) -> Result<Vec<Entry>, String> {
    Inventory::read(root).map(Inventory::into_entries)
}

pub(crate) fn load(
    root: &Path,
    reference: &str,
    allow_unregistered: bool,
) -> Result<SourceImage, String> {
    let inventory = Inventory::read(root)?;
    if let Some(record) = inventory.find(reference) {
        let path = rom_path(root, &record.reference)?;
        let image = read_image(&path)?;
        let actual = sha256(&image.bytes);
        if actual != record.sha256 {
            return Err(format!(
                "Kickstart {} has a checksum mismatch. Expected SHA-256 {}, got {actual}.",
                record.reference, record.sha256
            ));
        }
        Ok(image)
    } else if allow_unregistered {
        read_image(&rom_path(root, reference)?)
    } else {
        Err(format!(
            "Kickstart {reference} is not registered in this library."
        ))
    }
}

pub fn extend_restore_roms(root: &Path, roms: &mut Vec<SourceImage>) {
    if let Ok(paths) = managed_paths(root) {
        roms.extend(
            paths
                .into_iter()
                .filter_map(|(_, path)| read_image(&path).ok()),
        );
    }
}

pub(super) fn import(root: &Path, source: &Path) -> Result<Vec<Entry>, String> {
    let image = read_image(source)?;
    let filename = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| managed_name(name))
        .ok_or("The Kickstart filename cannot be used in the library")?;
    let reference = format!("{DIRECTORY}/{filename}");
    let destination = root.join(&reference);
    let collision =
        || format!("The library already uses {filename}. Rename the source file and retry.");
    let _lock = inventory::lock(root)?;
    let mut inventory = Inventory::read(root)?;
    if inventory.find(&reference).is_some() {
        return Err(collision());
    }
    match fs::symlink_metadata(&destination) {
        Ok(_) => return Err(collision()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "Could not inspect {}: {error}",
                destination.display()
            ));
        }
    }
    inventory.insert(Record::new(reference, &image.bytes));
    let pending = inventory.stage(root)?;
    prepare_directory(root)?;
    publish_copy(&destination, &image.bytes).map_err(|error| {
        if error.kind() == ErrorKind::AlreadyExists {
            collision()
        } else {
            format!(
                "Could not copy Kickstart to {}: {error}",
                destination.display()
            )
        }
    })?;
    if let Err(error) = inventory.publish(pending) {
        return Err(match fs::remove_file(&destination) {
            Ok(()) => error,
            Err(rollback) => format!(
                "{error}. Could not remove the unregistered copy {}: {rollback}",
                destination.display()
            ),
        });
    }
    Ok(inventory.into_entries())
}

pub(super) fn delete(root: &Path, reference: &str) -> Result<Vec<Entry>, String> {
    let _lock = inventory::lock(root)?;
    let mut inventory = Inventory::read(root)?;
    let record = inventory
        .find(reference)
        .ok_or_else(|| format!("Kickstart {reference} is not registered in this library."))?;
    let path = managed_path(root, &record.reference)?;
    inventory.remove(reference);
    let pending = inventory.stage(root)?;

    let delete_error = |error| format!("Could not delete {}: {error}", path.display());
    let metadata = fs::symlink_metadata(&path).map_err(delete_error)?;
    if metadata.is_dir() {
        return Err(format!(
            "Could not delete {}: expected a file",
            path.display()
        ));
    }
    #[cfg(windows)]
    if metadata.permissions().readonly() {
        return Err(format!(
            "Could not delete {}: the file is read-only",
            path.display()
        ));
    }

    // Keep the original file on the same volume until the new inventory is saved.
    let directory = root.join(DIRECTORY);
    let backup = tempfile::Builder::new()
        .prefix(".kickstart-deletion-")
        .tempdir_in(directory)
        .map_err(delete_error)?;
    let original = backup.path().join("original");
    fs::rename(&path, &original).map_err(delete_error)?;
    if let Err(error) = inventory.publish(pending) {
        if let Err(rollback) = fs::rename(&original, &path) {
            let backup = backup.keep();
            return Err(format!(
                "{error}. Could not restore {}: {rollback}. The original is in {}.",
                path.display(),
                backup.display()
            ));
        }
        return Err(error);
    }
    Ok(inventory.into_entries())
}

pub fn adopt_shared(
    root: &Path,
    catalog: &mut ConfigurationCatalog,
    original: Option<&[u8]>,
) -> Result<Option<Vec<u8>>, String> {
    let source = root.join(LEGACY_REFERENCE);
    if !catalog
        .configurations
        .iter()
        .any(|profile| references(root, &profile.launch.rom, &source))
    {
        return Ok(None);
    }
    let image = read_image(&source)?;
    let _lock = inventory::lock(root)?;
    let reference = format!("{DIRECTORY}/{ADOPTED_NAME}");
    let inventory = Inventory::read(root)?;
    if inventory
        .find(&reference)
        .is_some_and(|record| record.sha256 != sha256(&image.bytes))
    {
        return Err(format!(
            "Could not adopt {LEGACY_REFERENCE}: the inventory reserves {reference} for a different image"
        ));
    }
    let destination = prepare_directory(root)?.join(ADOPTED_NAME);
    if let Err(error) = publish_copy(&destination, &image.bytes) {
        if error.kind() != ErrorKind::AlreadyExists || !same_image(&destination, &image.bytes) {
            return Err(format!(
                "Could not adopt {LEGACY_REFERENCE} at {}: {error}",
                destination.display()
            ));
        }
    }
    if !same_image(&destination, &image.bytes) {
        return Err(format!(
            "Managed copy differs from {LEGACY_REFERENCE}: {}",
            destination.display()
        ));
    }
    let mut updated = catalog.clone();
    for profile in &mut updated.configurations {
        if references(root, &profile.launch.rom, &source) {
            profile.launch.rom.clone_from(&reference);
        }
    }
    let published = CatalogWrite::prepare(root, original, &updated)
        .and_then(CatalogWrite::publish)
        .map_err(|error| {
            format!("Could not update configurations using {LEGACY_REFERENCE}: {error}")
        })?;
    *catalog = updated;
    Ok(Some(published))
}

fn prepare_directory(root: &Path) -> Result<PathBuf, String> {
    let directory = root.join(DIRECTORY);
    match fs::create_dir(&directory) {
        Ok(()) => Ok(directory),
        Err(error) if error.kind() == ErrorKind::AlreadyExists && directory.is_dir() => {
            Ok(directory)
        }
        Err(error) => Err(format!("Could not create {}: {error}", directory.display())),
    }
}

fn same_image(path: &Path, bytes: &[u8]) -> bool {
    read_image(path).is_ok_and(|image| image.bytes == bytes)
}

fn publish_copy(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Publishing a complete temporary file keeps interrupted imports out of the list.
    let Some(directory) = path.parent() else {
        return Err(io::Error::other("Kickstart directory is missing"));
    };
    if path.try_exists()? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    let mut pending = tempfile::Builder::new()
        .prefix(".kickstart-")
        .suffix(".pending")
        .tempfile_in(directory)?;
    pending.write_all(bytes)?;
    pending.as_file().sync_all()?;
    pending
        .persist_noclobber(path)
        .map_err(|error| error.error)?;
    Ok(())
}

pub fn managed_path(root: &Path, reference: &str) -> Result<PathBuf, String> {
    let path = rom_path(root, reference)?;
    if path.parent() == Some(root.join(DIRECTORY).as_path()) {
        Ok(path)
    } else {
        Err("Only managed Kickstarts can be deleted".into())
    }
}

pub(super) fn references(root: &Path, reference: &str, path: &Path) -> bool {
    rom_path(root, reference).is_ok_and(|candidate| same_path(&candidate, path))
}

pub(super) fn same_reference(left: &str, right: &str) -> bool {
    same_path(Path::new(left), Path::new(right))
}

fn same_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    cfg!(windows)
        && left.components().count() == right.components().count()
        && left
            .components()
            .zip(right.components())
            .all(|(left, right)| left.as_os_str().eq_ignore_ascii_case(right.as_os_str()))
}
