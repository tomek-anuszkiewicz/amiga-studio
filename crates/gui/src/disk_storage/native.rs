//! Native file reservations, source selection, and atomic disk publication.

use super::{media_reply, prepare_disk_with_format, unauthorized};
use crate::game_library::LibraryGameLocation;
use exchange::commands::{
    CompletedTrack, DiskWriteFinished, HostCommand, MediaReadKind, MountAccepted, ReadMedia,
    StorageFailure,
};
use exchange::host_runtime::{MediaEvent, MediaHost, MediaResponder};
use exchange::media::{DiskBinding, DiskBindingId, DiskSource, PreparedDisk};
use floppy_image::{DiskImageFormat, MAX_ADF_BYTES};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

mod publication;
#[cfg(windows)]
mod windows_permissions;

use publication::{commit_file, WriteBinding};

#[derive(Clone, PartialEq, Eq)]
enum Source {
    File(PathBuf),
    Inline {
        bytes: Arc<[u8]>,
        name: Option<String>,
    },
}

static SOURCES: Mutex<Vec<Source>> = Mutex::new(Vec::new());
static NEXT_BINDING: AtomicU64 = AtomicU64::new(1);

fn register(source: Source) -> DiskSource {
    let mut sources = SOURCES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let index = sources
        .iter()
        .position(|existing| existing == &source)
        .unwrap_or_else(|| {
            sources.push(source);
            sources.len() - 1
        });
    DiskSource(index as u64 + 1)
}

fn source(id: DiskSource) -> Option<Source> {
    let index = usize::try_from(id.0.checked_sub(1)?).ok()?;
    SOURCES.lock().ok()?.get(index).cloned()
}

/// Register a host path and supply only its identifier to the machine worker.
pub fn disk_file(path: PathBuf) -> DiskSource {
    let path = std::path::absolute(&path).unwrap_or(path);
    register(Source::File(path))
}

/// Find the native path registered by this GUI.
pub fn native_disk_path(id: &DiskSource) -> Option<PathBuf> {
    match source(*id)? {
        Source::File(path) => Some(path),
        Source::Inline { .. } => None,
    }
}

pub(super) fn inline_disk(bytes: Vec<u8>, name: Option<String>) -> DiskSource {
    register(Source::Inline {
        bytes: bytes.into(),
        name,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    volume: u64,
    index: u64,
    created: Option<std::time::SystemTime>,
}

struct NativeReservation {
    identity: FileIdentity,
    file: File,
}

struct Binding {
    metadata: DiskBinding,
    mount: Option<MountAccepted>,
    destination: Option<PathBuf>,
    format: DiskImageFormat,
    reserved: Option<Arc<Mutex<NativeReservation>>>,
    permit: Arc<AtomicBool>,
    writable: Arc<AtomicBool>,
}

type ReadResult = Result<(Option<PreparedDisk>, Option<DiskBinding>, Option<String>), String>;

#[derive(Clone, Default)]
pub struct GuiDiskHost {
    state: Arc<Mutex<Registry>>,
    reservations: Arc<Mutex<Reservations>>,
}

impl std::fmt::Debug for GuiDiskHost {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GuiDiskHost")
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Registry {
    bindings: BTreeMap<DiskBindingId, Binding>,
    games: BTreeMap<String, LibraryGameLocation>,
    stopped: bool,
    writes: BTreeMap<u64, VecDeque<WriteJob>>,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    publication_observer: Option<Arc<PublicationObserver>>,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
type PublicationObserver = dyn Fn(&CompletedTrack) -> Result<(), StorageFailure> + Send + Sync;

#[derive(Default)]
struct Reservations {
    files: BTreeMap<u64, Weak<Mutex<NativeReservation>>>,
    next_physical: u64,
}

struct WriteJob {
    track: CompletedTrack,
    responder: MediaResponder,
    target: Publication,
}

struct Publication {
    path: PathBuf,
    reservation: Weak<Mutex<NativeReservation>>,
    writable: Arc<AtomicBool>,
    permit: Arc<AtomicBool>,
    format: DiskImageFormat,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    observer: Option<Arc<PublicationObserver>>,
}

impl MediaHost for GuiDiskHost {
    fn service(&mut self, event: MediaEvent, responder: MediaResponder) {
        match event {
            MediaEvent::Read(request) => {
                let state = self.state.clone();
                let reservations = self.reservations.clone();
                blocking::unblock(move || {
                    responder.begin_read(&request);
                    let result = read_media(&state, &reservations, &request, |bytes| {
                        responder.observe_read(&request, bytes);
                    });
                    responder.complete(HostCommand::MediaPrepared(media_reply(request, result)));
                })
                .detach();
            }
            MediaEvent::Recording(track) => self.submit(track, responder),
            MediaEvent::Accepted(mount) => {
                if let Ok(mut state) = self.state.lock() {
                    if let Some(binding) = state.bindings.get_mut(&mount.binding) {
                        binding.mount = Some(mount);
                    }
                }
            }
            MediaEvent::Retired(mount) => {
                if let Ok(mut state) = self.state.lock() {
                    if state
                        .bindings
                        .get(&mount.binding)
                        .and_then(|binding| binding.mount.as_ref())
                        .is_some_and(|active| active.mount_id == mount.mount_id)
                    {
                        state.remove(mount.binding);
                    }
                }
            }
            MediaEvent::Rejected(binding) => {
                if let Ok(mut state) = self.state.lock() {
                    state.remove(binding);
                }
            }
        }
    }

    fn stopped(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.stopped = true;
            for (_, binding) in std::mem::take(&mut state.bindings) {
                binding.permit.store(false, Ordering::Release);
            }
        }
    }
}

impl Registry {
    fn remove(&mut self, id: DiskBindingId) {
        if let Some(binding) = self.bindings.remove(&id) {
            binding.permit.store(false, Ordering::Release);
        }
    }
}

impl Reservations {
    fn find_or_reserve(
        &mut self,
        path: &Path,
        identity: FileIdentity,
    ) -> io::Result<(u64, Arc<Mutex<NativeReservation>>)> {
        self.files
            .retain(|_, reservation| reservation.strong_count() > 0);
        for (&id, reservation) in &self.files {
            if let Some(reserved) = reservation.upgrade() {
                if reserved
                    .lock()
                    .is_ok_and(|record| record.identity == identity)
                {
                    return Ok((id, reserved));
                }
            }
        }
        let file = open_reserved(path, false)?;
        if FileIdentity::read(&file)? != identity {
            return Err(io::Error::other(
                "The ADF path changed while reserving the file",
            ));
        }
        let id = self.next_physical;
        self.next_physical += 1;
        let reservation = Arc::new(Mutex::new(NativeReservation { identity, file }));
        self.files.insert(id, Arc::downgrade(&reservation));
        Ok((id, reservation))
    }
}

fn read_media(
    registry: &Mutex<Registry>,
    reservations: &Mutex<Reservations>,
    request: &ReadMedia,
    observe_read: impl FnOnce(&[u8]),
) -> ReadResult {
    let (selected_id, source_id, writable, former) = match &request.kind {
        MediaReadKind::Open { source } => (None, *source, !request.read_only, None),
        MediaReadKind::Library { game_id } => {
            let location = registry
                .lock()
                .ok()
                .and_then(|state| state.games.get(game_id).cloned())
                .ok_or("The Library location is unavailable")?;
            let game = location.resolve_current()?;
            let disk = game
                .manifest
                .disks
                .iter()
                .find(|disk| disk.id == request.disk_id)
                .ok_or("This disk is missing from the game's manifest")?;
            let file = disk_file(disk.asset_path(&game.directory)?);
            (None, file, disk.allow_writing, None)
        }
        MediaReadKind::Refresh { binding } if request.read_only => {
            let protected = protect_bound_disk(registry, *binding)?;
            return Ok((None, Some(protected), None));
        }
        MediaReadKind::Refresh { binding } => {
            let source = bound_source(registry, *binding)?;
            (None, source, !request.read_only, Some(*binding))
        }
        MediaReadKind::Capture { binding } => {
            let id = bound_source(registry, *binding)?;
            match source(id).ok_or("The saved disk source is unavailable")? {
                Source::File(path) => validate_file(&path)?,
                Source::Inline { bytes, .. } => floppy_image::validate_adf(&bytes)?,
            }
            return Ok((None, None, None));
        }
        MediaReadKind::Relocate { binding, source } => {
            (None, *source, !request.read_only, Some(*binding))
        }
        MediaReadKind::ValidateRelocation { source: id } => {
            let Some(Source::File(path)) = source(*id) else {
                return Err("The moved ADF path is unavailable".into());
            };
            validate_file(&path)?;
            return Ok((None, None, None));
        }
        MediaReadKind::Restore {
            game_id,
            locator,
            saved_id,
            current_id,
            setup_id,
            candidates,
            from_ram,
            ..
        } => {
            let (id, source) = if game_id.is_some() {
                let id = saved_id
                    .as_deref()
                    .ok_or("Missing Library disk assignment")?;
                candidates
                    .iter()
                    .find(|(candidate, _)| candidate == id)
                    .cloned()
                    .ok_or("The Library disk is unavailable")?
            } else {
                resolve_manual(
                    locator.as_deref(),
                    saved_id.as_deref(),
                    current_id.as_deref(),
                    setup_id.as_deref(),
                    *from_ram,
                    candidates,
                )?
            };
            (Some(id), source, !request.read_only, None)
        }
    };
    let source = source(source_id).ok_or("The selected disk source is unavailable")?;
    let (bytes, name, locator, reserved, physical_id, destination) = match &source {
        Source::Inline { bytes, name } => (
            bytes.to_vec(),
            name.clone().unwrap_or_else(|| "Disk image".into()),
            name.clone(),
            None,
            source_id.0 | (1 << 63),
            None,
        ),
        Source::File(path) => {
            let destination = path.canonicalize().map_err(|error| error.to_string())?;
            let file = File::open(&destination).map_err(|error| error.to_string())?;
            if !file
                .metadata()
                .map_err(|error| error.to_string())?
                .is_file()
            {
                return Err("The ADF path does not identify a regular file".into());
            }
            let identity = FileIdentity::read(&file).map_err(|error| error.to_string())?;
            if let Some(former) = former {
                let held = registry
                    .lock()
                    .ok()
                    .and_then(|state| state.bindings.get(&former)?.reserved.clone())
                    .ok_or("The original mount is unavailable")?;
                if held
                    .lock()
                    .ok()
                    .is_none_or(|record| record.identity != identity)
                {
                    return Err(
                        "The disk has a different file identity. Eject and reinsert it.".into(),
                    );
                }
            }
            let (physical_id, reserved) = reservations
                .lock()
                .map_err(|_| "The disk service is unavailable")?
                .find_or_reserve(&destination, identity)
                .map_err(|error| error.to_string())?;
            if writable {
                let record = reserved
                    .lock()
                    .map_err(|_| "The disk service is unavailable")?;
                writable_permissions(&destination, &record.file)
                    .map_err(|error| error.to_string())?;
            }
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            let locator = path.to_str().map(str::to_owned);
            let bytes = adf_bytes(file).map_err(|error| error.to_string())?;
            (
                bytes,
                name,
                locator,
                Some(reserved),
                physical_id,
                Some(destination),
            )
        }
    };
    observe_read(&bytes);
    let (disk, format) = prepare_disk_with_format(&bytes, request.video, locator)?;
    let id = DiskBindingId(NEXT_BINDING.fetch_add(1, Ordering::Relaxed));
    let writable = writable && reserved.is_some();
    let metadata = DiskBinding {
        id,
        source: source_id,
        physical_id,
        writable,
        name,
    };
    let binding = Binding {
        metadata: metadata.clone(),
        mount: None,
        destination,
        format,
        reserved,
        permit: Arc::new(AtomicBool::new(true)),
        writable: Arc::new(AtomicBool::new(writable)),
    };
    let mut registry = registry
        .lock()
        .map_err(|_| "The disk service is unavailable")?;
    if registry.stopped {
        return Err("The disk service has stopped".into());
    }
    registry.bindings.insert(id, binding);
    Ok((Some(disk), Some(metadata), selected_id))
}

fn validate_file(path: &Path) -> Result<(), String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    if !file
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("The ADF path does not identify a regular file".into());
    }
    let bytes = adf_bytes(file).map_err(|error| error.to_string())?;
    floppy_image::validate_adf(&bytes)
}

fn protect_bound_disk(
    registry: &Mutex<Registry>,
    id: DiskBindingId,
) -> Result<DiskBinding, String> {
    let mut registry = registry
        .lock()
        .map_err(|_| "The disk service is unavailable")?;
    let original = registry
        .bindings
        .get(&id)
        .ok_or("The original mount is unavailable")?;
    let mut metadata = original.metadata.clone();
    metadata.id = DiskBindingId(NEXT_BINDING.fetch_add(1, Ordering::Relaxed));
    metadata.writable = false;
    let protected = Binding {
        metadata: metadata.clone(),
        mount: None,
        destination: original.destination.clone(),
        format: original.format.clone(),
        reserved: original.reserved.clone(),
        permit: Arc::new(AtomicBool::new(true)),
        writable: Arc::new(AtomicBool::new(false)),
    };
    registry.bindings.insert(metadata.id, protected);
    Ok(metadata)
}

fn bound_source(registry: &Mutex<Registry>, id: DiskBindingId) -> Result<DiskSource, String> {
    registry
        .lock()
        .ok()
        .and_then(|state| {
            state
                .bindings
                .get(&id)
                .map(|binding| binding.metadata.source)
        })
        .ok_or_else(|| "The original disk source is no longer available".into())
}

fn resolve_manual(
    locator: Option<&str>,
    saved_id: Option<&str>,
    current_id: Option<&str>,
    setup_id: Option<&str>,
    from_ram: bool,
    candidates: &[(String, DiskSource)],
) -> Result<(String, DiskSource), String> {
    let exact = locator.is_some_and(|name| name.contains(['/', '\\', ':']));
    let matches: Vec<_> = candidates
        .iter()
        .filter(|(candidate, id)| {
            if from_ram && !exact && saved_id.is_some_and(|saved| candidate != saved) {
                return false;
            }
            match (locator, source(*id)) {
                (Some(name), Some(Source::File(path))) if exact => path == Path::new(name),
                (Some(name), Some(Source::File(path))) => {
                    path.file_name().is_some_and(|file| file == name)
                }
                (
                    Some(name),
                    Some(Source::Inline {
                        name: Some(disk), ..
                    }),
                ) => name == disk,
                (None, Some(Source::Inline { name: None, .. })) => {
                    [current_id, setup_id, saved_id].contains(&Some(candidate.as_str()))
                }
                _ => false,
            }
        })
        .collect();
    let first = matches
        .first()
        .ok_or("The saved disk source is unavailable")?;
    if exact {
        return Ok(matches
            .iter()
            .find(|entry| saved_id == Some(entry.0.as_str()))
            .copied()
            .unwrap_or(first)
            .to_owned());
    }
    if matches.iter().all(|entry| entry.1 == first.1) {
        return Ok((*first).clone());
    }
    [current_id, setup_id]
        .into_iter()
        .flatten()
        .find_map(|selected| {
            matches
                .iter()
                .find(|entry| entry.0 == selected)
                .map(|entry| (*entry).clone())
        })
        .ok_or_else(|| "The saved disk source is ambiguous".into())
}

impl GuiDiskHost {
    pub(crate) fn register_library_game(&self, game: LibraryGameLocation) -> String {
        let id = game.game_id.clone();
        if let Ok(mut state) = self.state.lock() {
            state.games.insert(id.clone(), game);
        }
        id
    }

    fn submit(&mut self, track: CompletedTrack, responder: MediaResponder) {
        let Ok(mut state) = self.state.lock() else {
            complete_write(track, responder, None, Err(unauthorized()));
            return;
        };
        let Some((id, target)) = state.publication_for(&track) else {
            drop(state);
            complete_write(track, responder, None, Err(unauthorized()));
            return;
        };
        let first = !state.writes.contains_key(&id);
        state.writes.entry(id).or_default().push_back(WriteJob {
            track,
            responder,
            target,
        });
        drop(state);
        if first {
            let state = self.state.clone();
            blocking::unblock(move || loop {
                let Ok(mut state) = state.lock() else { break };
                let next = state.writes.get_mut(&id).and_then(VecDeque::pop_front);
                if next.is_none() {
                    state.writes.remove(&id);
                }
                drop(state);
                let Some(job) = next else { break };
                job.run();
            })
            .detach();
        }
    }
}

impl Registry {
    fn publication_for(&self, track: &CompletedTrack) -> Option<(u64, Publication)> {
        let binding = self.bindings.get(&track.binding()?)?;
        let mount = binding.mount.as_ref()?;
        if mount.mount_id != track.mount_id()
            || mount.drive != track.drive()
            || mount.disk_id != track.disk_id()
        {
            return None;
        }
        let reserved = binding.reserved.as_ref()?;
        Some((
            binding.metadata.physical_id,
            Publication {
                path: binding.destination.clone()?,
                reservation: Arc::downgrade(reserved),
                writable: binding.writable.clone(),
                permit: binding.permit.clone(),
                format: binding.format.clone(),
                #[cfg(all(test, not(target_arch = "wasm32")))]
                observer: self.publication_observer.clone(),
            },
        ))
    }
}

impl WriteJob {
    fn run(self) {
        let result = self.target.publish(&self.track);
        complete_write(
            self.track,
            self.responder,
            Some(self.target.writable.load(Ordering::Acquire)),
            result,
        );
    }
}

impl Publication {
    fn publish(&self, track: &CompletedTrack) -> Result<(), StorageFailure> {
        if !self.permit.load(Ordering::Acquire) {
            return Err(unauthorized());
        }
        let identity = self
            .reservation
            .upgrade()
            .and_then(|reserved| reserved.lock().ok().map(|reserved| reserved.identity))
            .ok_or_else(unauthorized)?;
        let mut target = WriteBinding {
            path: self.path.clone(),
            identity,
            writable: self.writable.load(Ordering::Acquire),
        };
        let mut replacement = None;
        let result = commit_file(
            &mut target,
            track,
            &self.format,
            &self.permit,
            &mut replacement,
            #[cfg(all(test, not(target_arch = "wasm32")))]
            self.observer.as_deref(),
        );
        self.writable.store(target.writable, Ordering::Release);
        if let Some((identity, file)) = replacement {
            if let Some(reserved) = self.reservation.upgrade() {
                if let Ok(mut reserved) = reserved.lock() {
                    *reserved = NativeReservation { identity, file };
                }
            }
        }
        result
    }
}

fn complete_write(
    track: CompletedTrack,
    responder: MediaResponder,
    writable: Option<bool>,
    result: Result<(), StorageFailure>,
) {
    responder.complete(HostCommand::DiskWriteFinished(DiskWriteFinished {
        mount_id: track.mount_id(),
        binding: track.binding(),
        drive: track.drive(),
        sequence: track.sequence(),
        writable,
        result: result.map_err(|mut failure| {
            failure.drive = Some(track.drive());
            failure.medium = Some(track.name().into());
            failure
        }),
    }));
}

pub fn read_native_adf(path: &Path) -> io::Result<Vec<u8>> {
    adf_bytes(File::open(path)?)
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

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_disk_storage_native.rs"]
mod test_disk_storage_native;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_player_drive_scenarios.rs"]
mod test_player_drive_scenarios;
