use super::{DiskFile, FloppyRecording, OpenedAdf, Poll, MAX_ADF_BYTES};
use crate::host_commands::StorageFailure;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

#[cfg(test)]
#[path = "../../tests/support/test_host_media_native.rs"]
mod test_host_media_native;

#[derive(Debug)]
pub struct BoundAdf {
    pub file: DiskFile,
    pub writable: bool,
    path: std::path::PathBuf,
    identity: FileIdentity,
    write_handle: Option<File>,
}

impl BoundAdf {
    pub fn same_file(&self, other: &Self) -> bool {
        self.identity == other.identity
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }

    pub fn release_write(&mut self) {
        self.write_handle = None;
        self.writable = false;
    }

    fn open_destination(&mut self) -> io::Result<File> {
        File::open(&self.path).inspect_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                self.release_write();
            }
        })
    }

    pub fn authorization_copy(&self) -> Self {
        Self {
            file: self.file.clone(),
            writable: false,
            path: self.path.clone(),
            identity: self.identity,
            write_handle: None,
        }
    }

    pub(crate) fn relocate(&mut self, moved: Self) {
        self.file = moved.file;
        self.path = moved.path;
    }
}

#[derive(Debug, Default)]
pub struct DiskReads {}

impl DiskReads {
    pub fn open(&self, file: &DiskFile, writable: bool) -> Result<OpenedAdf, String> {
        self.open_retaining(file, writable, std::iter::empty())
    }

    pub fn open_retaining<'a>(
        &self,
        file: &DiskFile,
        writable: bool,
        mounted: impl Iterator<Item = &'a BoundAdf>,
    ) -> Result<OpenedAdf, String> {
        read(file, writable, mounted).map_err(|error| error.to_string())
    }
}

pub fn read_native_adf(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    adf_bytes(std::fs::File::open(path)?)
}

pub fn commit(
    binding: &mut BoundAdf,
    recording: &FloppyRecording,
) -> Poll<Result<Vec<u8>, StorageFailure>> {
    Poll::Ready(commit_file(
        binding,
        recording,
        #[cfg(test)]
        |_| {},
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    volume: u64,
    index: u64,
    created: Option<std::time::SystemTime>,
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
    let DiskFile::Native(chosen_path) = source;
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
    let write_handle = if writable {
        if metadata.permissions().readonly() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "The ADF file is read-only",
            ));
        }
        let held_handle = mounted
            .filter(|binding| binding.identity == identity)
            .find_map(|binding| binding.write_handle.as_ref());
        let handle = match held_handle {
            Some(held) => held.try_clone()?,
            None => open_exclusive(&path, false)?,
        };
        if FileIdentity::read(&handle)? != identity {
            return Err(io::Error::other(
                "The ADF path changed while acquiring write access",
            ));
        }
        Some(handle)
    } else {
        None
    };
    Ok(OpenedAdf {
        binding: BoundAdf {
            file: source.clone(),
            path,
            identity,
            writable: write_handle.is_some(),
            write_handle,
        },
        bytes: adf_bytes(file)?,
    })
}

fn open_exclusive(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(create);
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
    binding: &mut BoundAdf,
    recording: &FloppyRecording,
    #[cfg(test)] before_destination_recheck: impl FnOnce(&Path),
) -> Result<Vec<u8>, StorageFailure> {
    const OPERATION: &str = "Write disk recording";
    let check_destination = |error| StorageFailure::from_io(OPERATION, error);
    let missing_access =
        || StorageFailure::unpublished(OPERATION, "The ADF no longer has write access");
    if binding.write_handle.is_none() {
        return Err(missing_access());
    }
    let file = binding.open_destination().map_err(check_destination)?;
    let current = FileIdentity::read(&file).map_err(check_destination)?;
    if current != binding.identity {
        binding.release_write();
        return Err(StorageFailure::unpublished(
            OPERATION,
            "The mounted file was replaced at its original location",
        ));
    }
    let permissions = file.metadata().map_err(check_destination)?.permissions();
    if permissions.readonly() {
        binding.release_write();
        return Err(StorageFailure::unpublished(
            OPERATION,
            "The ADF file is read-only",
        ));
    }
    let mut bytes = adf_bytes(file).map_err(check_destination)?;
    recording
        .apply_to(&mut bytes)
        .map_err(|error| StorageFailure::unpublished(OPERATION, error))?;

    let directory = binding
        .path
        .parent()
        .ok_or_else(|| StorageFailure::unpublished(OPERATION, "The ADF has no parent directory"))?;
    let mut staged = tempfile::Builder::new()
        .suffix(".pending")
        .make_in(directory, |path| open_exclusive(path, true))
        .map_err(|error| StorageFailure::from_io("Stage disk recording", error))?;
    staged
        .write_all(&bytes)
        .and_then(|()| staged.as_file().set_permissions(permissions))
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|error| StorageFailure::from_io("Stage disk recording", error))?;
    let replacement = FileIdentity::read(staged.as_file()).map_err(check_destination)?;
    #[cfg(test)]
    before_destination_recheck(&binding.path);
    let still_current = binding
        .open_destination()
        .and_then(|file| FileIdentity::read(&file))
        .map_err(check_destination)?;
    if still_current != current {
        binding.release_write();
        return Err(StorageFailure::unpublished(
            OPERATION,
            "The mounted file was replaced before publishing the update",
        ));
    }

    // Both files remain exclusively writable throughout the atomic replacement.
    // Rust's Windows rename supports replacing an open file shared for deletion.
    let (published, mut pending) = staged.into_parts();
    fs::rename(&pending, &binding.path)
        .map_err(|error| StorageFailure::from_io("Publish disk recording", error))?;
    pending.disable_cleanup(true);
    // Windows can carry the old creation time over to the replacement.
    binding.identity = FileIdentity::read(&published).unwrap_or(replacement);
    binding.write_handle = Some(published);
    Ok(bytes)
}
