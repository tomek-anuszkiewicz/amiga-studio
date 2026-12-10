#[cfg_attr(test, path = "../../../tests/support/disk_publication.rs")]
mod publication;

use super::{
    BindingUpdate, BoundAdf, ClosedTrack, DiskFile, FileIdentity, OpenedAdf, WriteLease,
    WriteStartup, MAX_ADF_BYTES,
};
use crate::commands::StorageFailure;
use floppy_image::DiskImageFormat;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[cfg(windows)]
mod windows_permissions;

static RESERVATIONS: Mutex<std::collections::BTreeMap<u64, Arc<File>>> =
    Mutex::new(std::collections::BTreeMap::new());
static NEXT_RESERVATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn read_native_kickstart(path: &Path) -> Result<crate::media::SourceImage, String> {
    use crate::machine_config::{validate_kickstart_size, KICKSTART_ROM_SIZE};

    let location = path.display();
    let read = || -> io::Result<_> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("expected a file"));
        }
        Ok((file, metadata.len()))
    };
    let (file, size) = read().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            format!("Could not read Kickstart {location}: file is missing")
        } else {
            format!("Could not read Kickstart {location}: {error}")
        }
    })?;
    let validate = |size| {
        if usize::try_from(size).is_ok_and(|value| validate_kickstart_size(value).is_ok()) {
            return Ok(());
        }
        Err(format!("Unsupported Kickstart {location}: expected {KICKSTART_ROM_SIZE} bytes (256 KiB), got {size} bytes."))
    };
    validate(size)?;
    let mut bytes = Vec::with_capacity(KICKSTART_ROM_SIZE);
    file.take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read Kickstart {location}: {error}"))?;
    validate(bytes.len() as u64)?;
    Ok(crate::media::SourceImage {
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        bytes,
    })
}

impl crate::shared::storage::RomRead {
    pub(super) fn read_on_host(self) -> Result<crate::media::SourceImage, String> {
        use sha2::{Digest, Sha256};
        let asset = self.name.as_ref().map_or_else(
            || "Kickstart ROM".into(),
            |name| format!("Kickstart ROM ({name})"),
        );
        let has_saved_digest =
            |candidate: &crate::media::RomFile| candidate.sha256.as_ref() == Some(&self.sha256);
        let candidates = self.candidates.iter();
        let matching = candidates
            .clone()
            .filter(|candidate| has_saved_digest(candidate));
        let unindexed = candidates
            .clone()
            .filter(|candidate| candidate.sha256.is_none());
        let remaining = candidates
            .filter(|candidate| candidate.sha256.is_some() && !has_saved_digest(candidate));
        let mut failure = None;
        for candidate in matching.chain(unindexed).chain(remaining) {
            let Some(path) = candidate.path() else {
                continue;
            };
            match read_native_kickstart(&path) {
                Ok(image)
                    if Sha256::digest(&image.bytes)
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>()
                        == self.sha256 =>
                {
                    return Ok(image)
                }
                Ok(_) => {
                    failure
                        .get_or_insert_with(|| format!("{asset} content does not match the save"));
                }
                Err(error) if has_saved_digest(candidate) => {
                    failure.get_or_insert(error);
                }
                Err(_) => {}
            }
        }
        Err(failure.unwrap_or_else(|| format!("{asset} source is unavailable")))
    }
}

impl WriteLease {
    fn register(file: File) -> Arc<Self> {
        let id = NEXT_RESERVATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        RESERVATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id, Arc::new(file));
        Arc::new(Self(id))
    }

    fn file(&self) -> Option<Arc<File>> {
        RESERVATIONS.lock().ok()?.get(&self.0).cloned()
    }
}

impl Drop for WriteLease {
    fn drop(&mut self) {
        if let Ok(mut reservations) = RESERVATIONS.lock() {
            reservations.remove(&self.0);
        }
    }
}

impl BoundAdf {
    pub(super) fn reopen_on_host(mut self) -> Result<OpenedAdf, String> {
        let reservation = self
            .reservation
            .as_ref()
            .and_then(|lease| lease.file())
            .ok_or("The ADF mount has no write reservation")?;
        let path = self
            .destination
            .native_path()
            .ok_or("The original file path is unavailable")?;
        let file = File::open(&path).map_err(|error| error.to_string())?;
        if FileIdentity::read(&file).map_err(|error| error.to_string())? != self.identity {
            return Err("The original file was replaced. Eject and reinsert the disk.".into());
        }
        writable_permissions(&path, &reservation).map_err(|error| error.to_string())?;
        self.writable = true;
        let bytes = adf_bytes(file).map_err(|error| error.to_string())?;
        Ok(OpenedAdf {
            binding: self,
            bytes,
            disk_id: None,
        })
    }

    pub(super) fn relocate_on_host(mut self, moved: DiskFile) -> Result<OpenedAdf, String> {
        let path = moved
            .native_path()
            .ok_or("The moved ADF path is unavailable")?
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let file = File::open(&path).map_err(|error| error.to_string())?;
        if FileIdentity::read(&file).map_err(|error| error.to_string())? != self.identity {
            return Err("The moved ADF has a different identity".into());
        }
        self.label = disk_label(&path);
        self.file = moved;
        self.destination = DiskFile::native(path);
        let bytes = adf_bytes(file).map_err(|error| error.to_string())?;
        Ok(OpenedAdf {
            binding: self,
            bytes,
            disk_id: None,
        })
    }
}

fn disk_label(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub(super) fn open_on_host<'a>(
    file: &DiskFile,
    writable: bool,
    mounted: impl Iterator<Item = &'a BoundAdf>,
) -> Result<OpenedAdf, String> {
    read(file, writable, mounted).map_err(|error| error.to_string())
}

pub fn read_native_adf(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    adf_bytes(std::fs::File::open(path)?)
}

#[derive(Debug)]
struct WriteBinding {
    writable: bool,
    path: std::path::PathBuf,
    identity: FileIdentity,
}

impl WriteBinding {
    fn open_destination(&mut self) -> io::Result<File> {
        File::open(&self.path).inspect_err(|error| self.observe_access_loss(error))
    }

    fn observe_access_loss(&mut self, error: &io::Error) {
        if matches!(
            error.kind(),
            io::ErrorKind::NotFound
                | io::ErrorKind::PermissionDenied
                | io::ErrorKind::ReadOnlyFilesystem
        ) {
            self.writable = false;
        }
    }
}

impl BoundAdf {
    fn write_target(self) -> Result<WriteBinding, String> {
        Ok(WriteBinding {
            path: self
                .destination
                .native_path()
                .ok_or("The original file path is unavailable")?,
            identity: self.identity,
            writable: self.writable,
        })
    }
}

pub(super) fn start(startup: WriteStartup) {
    blocking::unblock(move || {
        let mut target = startup
            .binding
            .and_then(|(binding, format)| binding.write_target().map(|binding| (binding, format)));
        while let Ok(job) = startup.jobs.recv_blocking() {
            let mut replacement = None;
            let result = job.track.authorize().and_then(|()| {
                let (binding, format) = target.as_mut().map_err(|error| {
                    StorageFailure::unpublished("Write disk recording", error.clone())
                })?;
                commit_file(binding, &job.track, format, &mut replacement)
            });
            let update = target.as_ref().ok().map(|(binding, _)| BindingUpdate {
                writable: binding.writable,
                replacement: replacement
                    .map(|(identity, file)| (identity, WriteLease::register(file))),
            });
            job.finish(update, result);
        }
    })
    .detach();
}

/// Compares open handles to determine whether a file has been replaced.
pub fn same_native_file(first: &File, second: &File) -> io::Result<bool> {
    Ok(FileIdentity::read(first)? == FileIdentity::read(second)?)
}

impl FileIdentity {
    fn read(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        #[cfg(windows)]
        let (volume, index) = {
            let info = winapi_util::file::information(winapi_util::HandleRef::from_file(file))?;
            (info.volume_serial_number(), info.file_index())
        };
        #[cfg(unix)]
        let (volume, index) = {
            use std::os::unix::fs::MetadataExt;
            (metadata.dev(), metadata.ino())
        };
        Ok(Self {
            volume,
            index,
            created: metadata.created().ok(),
        })
    }
}

fn read<'a>(
    source: &DiskFile,
    writable: bool,
    mounted: impl Iterator<Item = &'a BoundAdf>,
) -> io::Result<OpenedAdf> {
    let chosen_path = source
        .native_path()
        .ok_or_else(|| io::Error::other("The ADF path is unavailable"))?;
    let path = chosen_path.canonicalize()?;
    let file = File::open(&path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The ADF path does not identify a regular file",
        ));
    }
    let identity = FileIdentity::read(&file)?;
    let held = mounted
        .filter(|binding| binding.identity == identity)
        .find_map(|binding| binding.reservation.as_ref());
    let reservation = match held {
        Some(held) => held.clone(),
        None => WriteLease::register(open_reserved(&path, false)?),
    };
    let handle = reservation
        .file()
        .ok_or_else(|| io::Error::other("The disk reservation is unavailable"))?;
    if FileIdentity::read(&handle)? != identity {
        return Err(io::Error::other(
            "The ADF path changed while reserving the file",
        ));
    }
    if writable {
        writable_permissions(&path, &handle)?;
    }
    Ok(OpenedAdf {
        disk_id: None,
        binding: BoundAdf {
            file: source.clone(),
            label: disk_label(&path),
            destination: DiskFile::native(path),
            identity,
            writable,
            reservation: Some(reservation),
        },
        bytes: adf_bytes(file)?,
    })
}

fn open_reserved(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(create).create_new(create);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_DELETE: u32 = 4;
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    file.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::WouldBlock,
            "The ADF file already has a writer",
        ),
        std::fs::TryLockError::Error(error) => error,
    })?;
    Ok(file)
}

fn writable_permissions(path: &Path, file: &File) -> io::Result<fs::Permissions> {
    let permissions = file.metadata()?.permissions();
    if permissions.readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "The ADF file is read-only",
        ));
    }
    check_write_permission(path, file)?;
    Ok(permissions)
}

#[cfg(windows)]
fn check_write_permission(_path: &Path, file: &File) -> io::Result<()> {
    windows_permissions::check_write_permission(file)
}

#[cfg(unix)]
fn check_write_permission(path: &Path, file: &File) -> io::Result<()> {
    // A non-truncating write open checks effective filesystem permissions. The
    // mount still owns the advisory lock through its separate reserved handle.
    let writing = OpenOptions::new().write(true).open(path)?;
    if FileIdentity::read(&writing)? != FileIdentity::read(file)? {
        return Err(io::Error::other(
            "The ADF path changed while checking write permission",
        ));
    }
    Ok(())
}

fn adf_bytes(file: File) -> io::Result<Vec<u8>> {
    let length = file.metadata()?.len();
    if length > MAX_ADF_BYTES as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ADF exceeds the input limit",
        ));
    }
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(MAX_ADF_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_ADF_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ADF exceeds the input limit",
        ));
    }
    Ok(bytes)
}

fn commit_file(
    binding: &mut WriteBinding,
    track: &ClosedTrack,
    format: &DiskImageFormat,
    replacement_handle: &mut Option<(FileIdentity, File)>,
) -> Result<Vec<u8>, StorageFailure> {
    const OPERATION: &str = "Write disk recording";
    let check_destination = |error| StorageFailure::from_io(OPERATION, error);
    let missing_access =
        || StorageFailure::unpublished(OPERATION, "The ADF no longer has write access");
    if !binding.writable {
        return Err(missing_access());
    }
    let file = binding.open_destination().map_err(check_destination)?;
    let current = FileIdentity::read(&file).map_err(check_destination)?;
    if current != binding.identity {
        binding.writable = false;
        return Err(StorageFailure::unpublished(
            OPERATION,
            "The mounted file was replaced at its original location",
        ));
    }
    let permissions = writable_permissions(&binding.path, &file)
        .inspect_err(|error| binding.observe_access_loss(error))
        .map_err(check_destination)?;
    let mut bytes = adf_bytes(file).map_err(check_destination)?;
    let changed = format
        .apply_track_snapshot(
            &mut bytes,
            track.surface(),
            track.clock_hz(),
            track.impulse_positions(),
        )
        .map_err(|error| StorageFailure::unpublished(OPERATION, error))?;
    if !changed {
        track.authorize()?;
        return Ok(bytes);
    }

    let directory = binding
        .path
        .parent()
        .ok_or_else(|| StorageFailure::unpublished(OPERATION, "The ADF has no parent directory"))?;
    let mut staged = tempfile::Builder::new()
        .suffix(".pending")
        .make_in(directory, |path| open_reserved(path, true))
        .map_err(|error| StorageFailure::from_io("Stage disk recording", error))?;
    staged
        .write_all(&bytes)
        .and_then(|()| staged.as_file().set_permissions(permissions))
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|error| StorageFailure::from_io("Stage disk recording", error))?;
    let replacement = FileIdentity::read(staged.as_file()).map_err(check_destination)?;
    let file = binding.open_destination().map_err(check_destination)?;
    let still_current = FileIdentity::read(&file).map_err(check_destination)?;
    if still_current != current {
        binding.writable = false;
        return Err(StorageFailure::unpublished(
            OPERATION,
            "The mounted file was replaced before publishing the update",
        ));
    }
    writable_permissions(&binding.path, &file)
        .inspect_err(|error| binding.observe_access_loss(error))
        .map_err(check_destination)?;

    publication::authorize(track)?;

    // Both file identities remain reserved throughout atomic replacement.
    let (published, mut pending) = staged.into_parts();
    fs::rename(&pending, &binding.path)
        .map_err(|error| StorageFailure::from_io("Publish disk recording", error))?;
    pending.disable_cleanup(true);
    // Windows can carry the old creation time over to the replacement.
    binding.identity = FileIdentity::read(&published).unwrap_or(replacement);
    *replacement_handle = Some((binding.identity, published));
    Ok(bytes)
}
