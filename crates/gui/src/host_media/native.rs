use super::{DiskFile, FloppyRecording, OpenedAdf, Poll, MAX_ADF_BYTES};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};

#[cfg(feature = "desktop-app-tests")]
#[path = "../../tests/support/delayed_adf_acknowledgement.rs"]
mod delayed_adf_acknowledgement;

#[cfg(feature = "desktop-app-tests")]
pub use delayed_adf_acknowledgement::{
    delay_native_adf_acknowledgement, DelayedAdfAcknowledgement,
};

#[derive(Debug, Clone)]
pub struct BoundAdf {
    pub file: DiskFile,
    pub writable: bool,
    path: std::path::PathBuf,
    identity: FileIdentity,
    #[cfg(feature = "desktop-app-tests")]
    delayed_result: Option<Result<Vec<u8>, String>>,
}

impl BoundAdf {
    pub fn same_file(&self, other: &Self) -> bool {
        self.identity == other.identity
    }

    pub fn name(&self) -> String {
        self.path.display().to_string()
    }
}

#[derive(Debug, Default)]
pub struct DiskReads {}

impl DiskReads {
    pub fn open(&self, file: &DiskFile) -> Result<OpenedAdf, String> {
        read(file).map_err(|error| error.to_string())
    }
}

pub fn read_native_adf(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    adf_bytes(std::fs::File::open(path)?)
}

pub fn commit(
    binding: &mut BoundAdf,
    recording: &FloppyRecording,
) -> Poll<Result<Vec<u8>, String>> {
    #[cfg(feature = "desktop-app-tests")]
    return delayed_adf_acknowledgement::commit(binding, recording);
    #[cfg(not(feature = "desktop-app-tests"))]
    return Poll::Ready(commit_file(binding, recording));
}

/// Keep the identity fields instead of a handle so Windows can move a game
/// directory while an ADF from that directory remains mounted.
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

fn read(source: &DiskFile) -> io::Result<OpenedAdf> {
    let DiskFile::Native(chosen_path) = source;
    let path = chosen_path.canonicalize()?;
    let (file, writable) = open(&path)?;
    let identity = FileIdentity::read(&file)?;
    Ok(OpenedAdf {
        binding: BoundAdf {
            file: source.clone(),
            path,
            identity,
            writable,
            #[cfg(feature = "desktop-app-tests")]
            delayed_result: None,
        },
        bytes: adf_bytes(file)?,
    })
}

fn open(path: &std::path::Path) -> io::Result<(File, bool)> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The ADF path does not identify a regular file",
        ));
    }
    let writable =
        !metadata.permissions().readonly() && OpenOptions::new().write(true).open(path).is_ok();
    Ok((file, writable))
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

fn commit_file(binding: &mut BoundAdf, recording: &FloppyRecording) -> Result<Vec<u8>, String> {
    let path = &binding.path;
    let (file, writable) = open(path).map_err(|error| error.to_string())?;
    let current = FileIdentity::read(&file).map_err(|error| error.to_string())?;
    if current != binding.identity {
        return Err("The mounted file was replaced at its original location".into());
    }
    if !writable {
        return Err("The file does not allow writing".into());
    }
    let permissions = file
        .metadata()
        .map_err(|error| error.to_string())?
        .permissions();
    let mut bytes = adf_bytes(file).map_err(|error| error.to_string())?;
    recording.apply_to(&mut bytes)?;
    let directory = path.parent().ok_or("The ADF has no parent directory")?;
    let mut staged =
        tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    staged
        .write_all(&bytes)
        .map_err(|error| error.to_string())?;
    fs::set_permissions(staged.path(), permissions).map_err(|error| error.to_string())?;
    staged
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    let replacement = FileIdentity::read(staged.as_file()).map_err(|error| error.to_string())?;
    let still_current = File::open(path)
        .and_then(|file| FileIdentity::read(&file))
        .map_err(|error| error.to_string())?;
    if still_current != current {
        return Err("The mounted file was replaced before publishing the update".into());
    }
    // Windows can carry the old creation time over to an atomic replacement.
    let published = staged
        .persist(path)
        .map_err(|error| error.error.to_string())?;
    binding.identity = FileIdentity::read(&published).unwrap_or(replacement);
    Ok(bytes)
}
