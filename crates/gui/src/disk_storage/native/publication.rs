//! Stage and atomically replace a native disk image under its held reservation.

#[cfg(all(test, not(target_arch = "wasm32")))]
use super::PublicationObserver;
use super::{adf_bytes, open_reserved, writable_permissions, FileIdentity};
use crate::disk_storage::{apply_recording, unauthorized};
use exchange::commands::{CompletedTrack, StorageFailure};
use floppy_image::DiskImageFormat;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug)]
pub(super) struct WriteBinding {
    pub(super) writable: bool,
    pub(super) path: PathBuf,
    pub(super) identity: FileIdentity,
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

pub(super) fn commit_file(
    binding: &mut WriteBinding,
    track: &CompletedTrack,
    format: &DiskImageFormat,
    valid: &AtomicBool,
    replacement_handle: &mut Option<(FileIdentity, File)>,
    #[cfg(all(test, not(target_arch = "wasm32")))] observer: Option<&PublicationObserver>,
) -> Result<(), StorageFailure> {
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
    let changed = apply_recording(format, &mut bytes, track)
        .map_err(|error| StorageFailure::unpublished(OPERATION, error))?;
    if !valid.load(Ordering::Acquire) {
        return Err(unauthorized());
    }
    if !changed {
        return Ok(());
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

    #[cfg(all(test, not(target_arch = "wasm32")))]
    if let Some(observer) = observer {
        observer(track)?;
    }
    if !valid.load(Ordering::Acquire) {
        return Err(unauthorized());
    }

    // Both file identities remain reserved throughout atomic replacement.
    let (published, mut pending) = staged.into_parts();
    fs::rename(&pending, &binding.path)
        .map_err(|error| StorageFailure::from_io("Publish disk recording", error))?;
    pending.disable_cleanup(true);
    // Windows can carry the old creation time over to the replacement.
    binding.identity = FileIdentity::read(&published).unwrap_or(replacement);
    *replacement_handle = Some((binding.identity, published));
    Ok(())
}
