use super::{load_manifest, GameManifest, LibraryGame};
use exchange::commands::SaveSnapshot;
use exchange::host_runtime::edit_save_document;
use exchange::save_metadata::{
    SaveAssociation, SaveDocumentReply, SaveDocumentRequest, SaveMetadata,
};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SaveKind {
    Ordinary,
    Autosave,
    Quick,
}

impl SaveKind {
    fn slot_path(self, directory: &Path) -> Option<PathBuf> {
        let filename = match self {
            Self::Ordinary => return None,
            Self::Autosave => "autosave.json",
            Self::Quick => "quicksave.json",
        };
        Some(directory.join("saves").join("slots").join(filename))
    }

    pub(crate) fn operation(self) -> &'static str {
        match self {
            Self::Ordinary => "Save progress",
            Self::Autosave => "Autosave",
            Self::Quick => "Quick save",
        }
    }
}

#[derive(Debug)]
pub enum ProgressWriteError {
    Invalid(String),
    Io(io::Error),
}

impl From<io::Error> for ProgressWriteError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug, Clone)]
pub struct PlayerSave {
    pub path: PathBuf,
    pub header: Option<SaveMetadata>,
    pub kind: SaveKind,
    pub problem: Option<String>,
    preview: Option<([u32; 2], u64)>,
}

impl PlayerSave {
    pub fn quicksave(&self) -> bool {
        self.kind == SaveKind::Quick
    }

    pub(crate) fn preview(&self) -> Option<([u32; 2], u64, &[u8])> {
        let (dimensions, revision) = self.preview?;
        Some((dimensions, revision, &self.header.as_ref()?.screenshot_png))
    }

    pub(crate) fn timestamp(&self) -> Option<u64> {
        self.header
            .as_ref()
            .map(|header| header.timestamp)
            // Capture uses zero when host time is unavailable. Display years through 9999.
            .filter(|&time| (1..=253_402_300_799).contains(&time))
    }
}

#[derive(Debug, Default)]
pub struct SaveCatalog {
    pub entries: Vec<PlayerSave>,
    pub(crate) warning: Option<String>,
}

fn inspect_save(bytes: &[u8], manifest: &GameManifest) -> Result<SaveMetadata, String> {
    let header = inspect_save_document(bytes.to_vec())?;
    validate_save_association(manifest, &header.association)?;
    Ok(header)
}

fn inspect_save_document(bytes: Vec<u8>) -> Result<SaveMetadata, String> {
    match edit_save_document(SaveDocumentRequest::Inspect(bytes))
        .map_err(|error| format!("Corrupt save: {error}"))?
    {
        SaveDocumentReply::Metadata(metadata) => Ok(metadata),
        SaveDocumentReply::Document(_) => Err("The worker did not return save metadata".into()),
    }
}

fn validate_save_association(
    manifest: &GameManifest,
    association: &SaveAssociation,
) -> Result<(), String> {
    manifest
        .validate_association(association)
        .map_err(|error| format!("Incompatible save: {error}"))
}

pub fn read_associated_save(
    path: &Path,
    manifest: &GameManifest,
) -> Result<(Vec<u8>, SaveMetadata), String> {
    let bytes = fs::read(path).map_err(|error| format!("Unreadable save: {error}"))?;
    let header = inspect_save(&bytes, manifest)?;
    Ok((bytes, header))
}

pub fn saves(game: &LibraryGame) -> Result<SaveCatalog, String> {
    saves_in(&game.directory, &game.manifest)
}

pub fn saves_in(directory: &Path, manifest: &GameManifest) -> Result<SaveCatalog, String> {
    let mut catalog = SaveCatalog::default();
    let entries = match fs::read_dir(directory.join("saves")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(catalog),
        Err(error) => return Err(error.to_string()),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                catalog.warning.get_or_insert_with(|| error.to_string());
                continue;
            }
        };
        let path = entry.path();
        if !is_save_path(&path) {
            continue;
        }
        match entry.file_type() {
            Ok(file_type) if file_type.is_dir() => continue,
            Err(error) => {
                catalog.warning.get_or_insert_with(|| error.to_string());
            }
            _ => {}
        }
        catalog
            .entries
            .push(catalog_entry(path, manifest, SaveKind::Ordinary));
    }
    for kind in [SaveKind::Quick, SaveKind::Autosave] {
        let Some(path) = kind.slot_path(directory) else {
            continue;
        };
        match path.try_exists() {
            Ok(true) => catalog.entries.push(catalog_entry(path, manifest, kind)),
            Ok(false) => {}
            Err(error) => {
                catalog.warning.get_or_insert_with(|| error.to_string());
            }
        }
    }
    catalog.entries.sort_by(|a, b| {
        b.kind
            .cmp(&a.kind)
            .then_with(|| b.timestamp().cmp(&a.timestamp()))
            .then_with(|| b.path.cmp(&a.path))
    });
    Ok(catalog)
}

fn catalog_entry(path: PathBuf, manifest: &GameManifest, kind: SaveKind) -> PlayerSave {
    let inspected = fs::read(&path)
        .map_err(|error| format!("Unreadable save: {error}"))
        .and_then(inspect_save_document)
        .and_then(|header| {
            validate_save_association(manifest, &header.association)?;
            Ok(header)
        });
    let (header, problem) = match inspected {
        Ok(header) => (Some(header), None),
        Err(problem) => (None, Some(problem)),
    };
    let preview = header.as_ref().and_then(|header| {
        let png = &header.screenshot_png;
        let reader = image::ImageReader::with_format(io::Cursor::new(png), image::ImageFormat::Png);
        let (width, height) = reader.into_dimensions().ok()?;
        Some(([width, height], egui::util::hash(png)))
    });
    PlayerSave {
        kind,
        path,
        header,
        problem,
        preview,
    }
}

fn is_save_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
}

pub fn same_save(a: &Path, b: &Path) -> bool {
    // Win32 ordinarily opens case variants of a basename in the same directory.
    a == b
        || (cfg!(windows)
            && a.canonicalize()
                .ok()
                .is_some_and(|path| b.canonicalize().is_ok_and(|other| path == other)))
}

pub fn current_quicksave(game_directory: &Path) -> Result<Option<PathBuf>, String> {
    let Some(path) = SaveKind::Quick.slot_path(game_directory) else {
        return Ok(None);
    };
    match path.metadata() {
        Ok(metadata) if metadata.is_file() => Ok(Some(path)),
        Ok(_) => Err("The quicksave slot does not identify a file".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Could not open the quicksave slot: {error}")),
    }
}

fn lock_catalog(directory: &Path) -> io::Result<fs::File> {
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(".progress.lock"))?;
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::WouldBlock,
            "Another operation is writing this game's progress",
        ),
        fs::TryLockError::Error(error) => error,
    })?;
    Ok(lock)
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        Err(error) => Err(error),
    }
}

fn stage(directory: &Path, bytes: &[u8]) -> io::Result<tempfile::NamedTempFile> {
    let mut pending = tempfile::Builder::new()
        .suffix(".pending")
        .tempfile_in(directory.canonicalize()?)?;
    pending.write_all(bytes)?;
    pending.as_file().sync_all()?;
    Ok(pending)
}

fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("The file has no parent directory"))?;
    let pending = stage(directory, bytes)?;
    publish_replacement(path, pending)
}

fn publish_replacement(path: &Path, pending: tempfile::NamedTempFile) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("The file has no name"))?;
    let target = pending.path().with_file_name(name);
    pending.persist(target).map_err(|error| error.error)?;
    Ok(())
}

/// Publish the bytes and metadata returned by the machine worker after capture.
pub fn persist_snapshot(
    game: &LibraryGame,
    snapshot: &SaveSnapshot,
    kind: SaveKind,
) -> Result<PathBuf, ProgressWriteError> {
    validate_save_association(&game.manifest, &snapshot.association)
        .map_err(ProgressWriteError::Invalid)?;
    publish_progress(
        &game.directory,
        snapshot.json.as_bytes(),
        kind,
        snapshot.timestamp,
    )
}

fn publish_progress(
    game_directory: &Path,
    bytes: &[u8],
    kind: SaveKind,
    timestamp: u64,
) -> Result<PathBuf, ProgressWriteError> {
    let directory = game_directory.join("saves");
    ensure_directory(&directory)?;
    if let Some(path) = kind.slot_path(game_directory) {
        let _lock = lock_catalog(&directory)?;
        let slot_directory = path
            .parent()
            .ok_or_else(|| io::Error::other("The save slot has no directory"))?;
        ensure_directory(slot_directory)?;
        replace_file(&path, bytes)?;
        return Ok(path);
    }

    let mut pending = stage(&directory, bytes)?;
    for serial in 0..u32::MAX {
        let filename = format!("{timestamp}-{serial}.json");
        let target = pending.path().with_file_name(&filename);
        match pending.persist_noclobber(target) {
            Ok(_) => return Ok(directory.join(filename)),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                pending = error.file
            }
            Err(error) => return Err(error.error.into()),
        }
    }
    Err(io::Error::other("No available save filename").into())
}

pub fn ordinary_save_path(directory: &Path, path: &Path) -> bool {
    path.parent() == Some(directory.join("saves").as_path()) && is_save_path(path)
}

fn check_game(directory: &Path, game_id: &str) -> Result<(), String> {
    let manifest = load_manifest(directory)?;
    if manifest.id != game_id {
        return Err("The game entry changed on disk".into());
    }
    Ok(())
}

fn check_description_target(game: &LibraryGame, path: &Path) -> Result<GameManifest, String> {
    let manifest = load_manifest(&game.directory)?;
    if manifest.id != game.manifest.id {
        return Err("The game entry changed on disk".into());
    }
    if !ordinary_save_path(&game.directory, path)
        && ![SaveKind::Quick, SaveKind::Autosave]
            .into_iter()
            .any(|kind| {
                kind.slot_path(&game.directory)
                    .is_some_and(|slot| same_save(&slot, path))
            })
    {
        return Err("The selected file is not progress for this game".into());
    }
    Ok(manifest)
}

pub fn edit_save_description(game: &LibraryGame, path: &Path, text: String) -> Result<(), String> {
    let manifest = check_description_target(game, path)?;
    let unreadable = |error| format!("Unreadable save: {error}");
    let mut original = fs::File::open(path).map_err(unreadable)?;
    let mut bytes = Vec::new();
    original.read_to_end(&mut bytes).map_err(unreadable)?;
    let metadata = inspect_save(&bytes, &manifest)?;
    let SaveDocumentReply::Document(updated) =
        edit_save_document(SaveDocumentRequest::ReplaceDescription {
            document: bytes.clone(),
            description: text,
        })?
    else {
        return Err("The worker did not return the updated save".into());
    };
    let directory = path.parent().ok_or("The save has no parent directory")?;
    let pending = stage(directory, &updated).map_err(|error| error.to_string())?;
    let _lock = lock_catalog(&game.directory.join("saves")).map_err(|error| error.to_string())?;
    let manifest = check_description_target(game, path)?;
    validate_save_association(&manifest, &metadata.association)?;
    let unchanged = || -> io::Result<bool> {
        let mut current = fs::File::open(path)?;
        if !crate::disk_storage::same_native_file(&original, &current)? {
            return Ok(false);
        }
        let mut current_bytes = Vec::new();
        current.read_to_end(&mut current_bytes)?;
        Ok(current_bytes == bytes)
    };
    if !unchanged().unwrap_or(false) {
        return Err("The save changed on disk. Reopen the editor and try again.".into());
    }
    drop(original);
    publish_replacement(path, pending).map_err(|error| error.to_string())
}

pub fn delete_save(directory: &Path, game_id: &str, path: &Path) -> Result<(), String> {
    check_game(directory, game_id)?;
    if !ordinary_save_path(directory, path) {
        return Err("Choose an ordinary save from this game to delete".into());
    }
    let _lock = lock_catalog(&directory.join("saves")).map_err(|error| error.to_string())?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}
