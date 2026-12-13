//! Browser storage for packaged disks and its page-local mount reservations.

use super::{apply_recording, media_reply, prepare_disk_with_format, unauthorized};
use exchange::commands::{
    CompletedTrack, DiskWriteFinished, HostCommand, MediaReadKind, MountAccepted, ReadMedia,
    StorageFailure, StorageOutcome,
};
use exchange::host_runtime::{MediaEvent, MediaHost, MediaResponder};
use exchange::media::{DiskBinding, DiskBindingId, DiskSource, PreparedDisk};
use floppy_image::DiskImageFormat;
use js_sys::{Array, Reflect, Uint8Array};
use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};

#[wasm_bindgen(module = "/disk_storage.js")]
extern "C" {
    fn initialize_disk_storage(shared: JsValue);
    fn finish_disk_storage();
    fn read_host_adf(file: u32, writable: bool) -> js_sys::Promise;
    fn verify_progress_base(file: u32, expected: &str) -> js_sys::Promise;
    fn release_adf_write(file: u32);
    fn write_host_track(
        file: u32,
        revision: f64,
        apply: &js_sys::Function,
        valid: &js_sys::Function,
    ) -> js_sys::Promise;
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Package {
        file: u32,
        name: String,
    },
    Inline {
        bytes: Vec<u8>,
        name: Option<String>,
    },
}

impl Source {
    fn filename(&self) -> Option<&str> {
        match self {
            Self::Package { name, .. } => Some(name),
            Self::Inline { name, .. } => name.as_deref(),
        }
    }
}

#[derive(Default)]
struct State {
    sources: Vec<Source>,
    bindings: BTreeMap<DiskBindingId, Binding>,
    writes: BTreeMap<u32, VecDeque<WriteJob>>,
    last_binding: u64,
    stopped: bool,
}

struct Binding {
    metadata: DiskBinding,
    mount: Option<MountAccepted>,
    reservation: Option<Reservation>,
    format: DiskImageFormat,
    revision: f64,
}

struct Reservation(u32);

impl Drop for Reservation {
    fn drop(&mut self) {
        release_adf_write(self.0);
    }
}

struct WriteJob {
    track: CompletedTrack,
    responder: MediaResponder,
    format: DiskImageFormat,
    revision: f64,
    name: String,
}

thread_local! {
    static GUI_STORAGE: Cell<State> = Cell::new(State::default());
}

fn with_state<R>(edit: impl FnOnce(&mut State) -> R) -> R {
    GUI_STORAGE.with(|state| {
        let mut current = state.take();
        let result = edit(&mut current);
        state.set(current);
        result
    })
}

pub fn register_packaged_disk(file: u32, id: &str, name: &str, bytes: &[u8]) -> DiskSource {
    exchange::host_runtime::register_packaged_disk(id, name, bytes);
    register(Source::Package {
        file,
        name: name.into(),
    })
}

fn register(source: Source) -> DiskSource {
    with_state(|state| {
        let index = state
            .sources
            .iter()
            .position(|known| known == &source)
            .unwrap_or_else(|| {
                state.sources.push(source);
                state.sources.len() - 1
            });
        DiskSource(index as u64 + 1)
    })
}

pub(super) fn inline_disk(bytes: Vec<u8>, name: Option<String>) -> DiskSource {
    register(Source::Inline { bytes, name })
}

fn source(id: DiskSource) -> Option<Source> {
    let index = usize::try_from(id.0.checked_sub(1)?).ok()?;
    with_state(|state| state.sources.get(index).cloned())
}

#[derive(Clone, Debug)]
pub struct GuiDiskHost;

impl Default for GuiDiskHost {
    fn default() -> Self {
        initialize_disk_storage(exchange::host_runtime::package_disk_storage());
        with_state(|state| state.stopped = false);
        Self
    }
}

impl MediaHost for GuiDiskHost {
    fn service(&mut self, event: MediaEvent, responder: MediaResponder) {
        match event {
            MediaEvent::Read(request) => spawn_local(async move {
                let result = read_media(&request).await;
                responder.complete(HostCommand::MediaPrepared(media_reply(request, result)));
            }),
            MediaEvent::Recording(track) => submit(track, responder),
            MediaEvent::Accepted(mount) => with_state(|state| {
                if let Some(binding) = state.bindings.get_mut(&mount.binding) {
                    binding.mount = Some(mount);
                }
            }),
            MediaEvent::Retired(mount) => {
                let retired = with_state(|state| {
                    let active = state.bindings.get(&mount.binding)?.mount.as_ref()?;
                    if active.mount_id != mount.mount_id {
                        return None;
                    }
                    state.bindings.remove(&mount.binding)
                });
                drop(retired);
            }
            MediaEvent::Rejected(id) => {
                drop(with_state(|state| state.bindings.remove(&id)));
            }
        }
    }

    fn stopped(&mut self) {
        let bindings = with_state(|state| {
            state.stopped = true;
            std::mem::take(&mut state.bindings)
        });
        drop(bindings);
        finish_disk_storage();
    }
}

type ReadResult = Result<(Option<PreparedDisk>, Option<DiskBinding>, Option<String>), String>;

async fn read_media(request: &ReadMedia) -> ReadResult {
    let (selected_id, id, writable, allow_contention, expected_base) = match &request.kind {
        MediaReadKind::Open { source } => (None, *source, !request.read_only, false, None),
        MediaReadKind::Refresh { binding } if request.read_only => {
            let protected = protect_bound_disk(*binding)?;
            return Ok((None, Some(protected), None));
        }
        MediaReadKind::Refresh { binding } => (
            None,
            bound_source(*binding)?,
            !request.read_only,
            false,
            None,
        ),
        MediaReadKind::Capture { binding } => {
            match source(bound_source(*binding)?).ok_or("The saved disk source is unavailable")? {
                Source::Package { file, .. } => {
                    let (bytes, _, _) = read_package(file, false, true, None).await?;
                    floppy_image::validate_adf(&bytes)?;
                }
                Source::Inline { bytes, .. } => floppy_image::validate_adf(&bytes)?,
            }
            return Ok((None, None, None));
        }
        MediaReadKind::Restore {
            game_id,
            locator,
            saved_id,
            current_id,
            setup_id,
            candidates,
            expected_base,
            from_ram,
        } => {
            let basename = locator
                .as_deref()
                .map(|name| name.rsplit(['/', '\\']).next().unwrap_or(name));
            let matches: Vec<_> = candidates
                .iter()
                .filter(|(candidate, id)| {
                    if saved_id.as_ref().is_some_and(|saved| candidate != saved) {
                        return false;
                    }
                    if game_id.is_some() {
                        return saved_id.is_some();
                    }
                    let filename = source(*id)
                        .as_ref()
                        .and_then(Source::filename)
                        .map(str::to_owned);
                    filename.as_deref() == basename
                })
                .collect();
            let first = matches
                .first()
                .ok_or("The saved disk source is unavailable")?;
            let choice = if matches.iter().all(|entry| entry.1 == first.1) {
                *first
            } else {
                [current_id, setup_id]
                    .into_iter()
                    .flatten()
                    .find_map(|selected| matches.iter().find(|entry| &entry.0 == selected).copied())
                    .ok_or("The saved disk source is ambiguous")?
            };
            (
                Some(choice.0.clone()),
                choice.1,
                !request.read_only,
                !*from_ram,
                expected_base.as_deref(),
            )
        }
    };
    let source = source(id).ok_or("The selected disk source is unavailable")?;
    let (bytes, name, physical_id, reservation, revision) = match source {
        Source::Package { file, name } => {
            let (bytes, reservation, revision) =
                read_package(file, writable, allow_contention, expected_base).await?;
            (bytes, Some(name), u64::from(file), reservation, revision)
        }
        Source::Inline { bytes, name } => (bytes, name, id.0 | (1 << 63), None, 0.0),
    };
    #[cfg(feature = "browser-test-observation")]
    observe_read(request, &bytes);
    let (disk, format) = prepare_disk_with_format(&bytes, request.video, name.clone())?;
    with_state(|state| {
        if state.stopped {
            return Err("The disk service has stopped".into());
        }
        state.last_binding += 1;
        let binding = DiskBinding {
            id: DiskBindingId(state.last_binding),
            source: id,
            physical_id,
            writable: reservation.is_some(),
            name: name.unwrap_or_else(|| "Disk image".into()),
        };
        state.bindings.insert(
            binding.id,
            Binding {
                metadata: binding.clone(),
                mount: None,
                reservation,
                format,
                revision,
            },
        );
        Ok((Some(disk), Some(binding), selected_id))
    })
}

#[cfg(feature = "browser-test-observation")]
fn observe_read(request: &ReadMedia, bytes: &[u8]) {
    let global = js_sys::global();
    let Ok(hook) = Reflect::get(&global, &JsValue::from_str("observeHostAdfPreparation")) else {
        return;
    };
    let Some(hook) = hook.dyn_ref::<js_sys::Function>() else {
        return;
    };
    let _ = hook.call5(
        &global,
        &JsValue::from_str(&request.request.to_string()),
        &JsValue::from_str(&request.generation.to_string()),
        &JsValue::from(request.drive as u32),
        &JsValue::from_str(&request.disk_id),
        &Uint8Array::from(bytes),
    );
}

fn protect_bound_disk(id: DiskBindingId) -> Result<DiskBinding, String> {
    with_state(|state| {
        let original = state
            .bindings
            .get(&id)
            .ok_or("The original mount is unavailable")?;
        state.last_binding += 1;
        let mut metadata = original.metadata.clone();
        metadata.id = DiskBindingId(state.last_binding);
        metadata.writable = false;
        let protected = Binding {
            metadata: metadata.clone(),
            mount: None,
            reservation: None,
            revision: original.revision,
            format: original.format.clone(),
        };
        state.bindings.insert(metadata.id, protected);
        Ok(metadata)
    })
}

fn bound_source(id: DiskBindingId) -> Result<DiskSource, String> {
    with_state(|state| {
        state
            .bindings
            .get(&id)
            .map(|binding| binding.metadata.source)
    })
    .ok_or_else(|| "The original disk source is no longer available".into())
}

async fn read_package(
    file: u32,
    writable: bool,
    allow_contention: bool,
    expected_base: Option<&str>,
) -> Result<(Vec<u8>, Option<Reservation>, f64), String> {
    if let Some(expected) = expected_base {
        JsFuture::from(verify_progress_base(file, expected))
            .await
            .map_err(|error| {
                error
                    .as_string()
                    .unwrap_or_else(|| "Could not verify the packaged disk".into())
            })?;
    }
    let value = JsFuture::from(read_host_adf(file, writable))
        .await
        .map_err(|error| storage_error(error).cause)?;
    let value = value
        .dyn_into::<Array>()
        .map_err(|error| storage_error(error).cause)?;
    let acquired = value.get(1).as_bool() == Some(true);
    if writable && !acquired && !allow_contention {
        return Err("Another mount has reserved this disk for writing".into());
    }
    let reservation = acquired.then(|| Reservation(file));
    Ok((
        Uint8Array::new(&value.get(0)).to_vec(),
        reservation,
        value.get(2).as_f64().unwrap_or(0.0),
    ))
}

fn submit(track: CompletedTrack, responder: MediaResponder) {
    let eligibility = with_state(|state| {
        let binding = state.bindings.get(&track.binding()?)?;
        let mount = binding.mount.as_ref()?;
        if mount.mount_id != track.mount_id()
            || mount.drive != track.drive()
            || mount.disk_id != track.disk_id()
        {
            return None;
        }
        Some((
            binding.reservation.as_ref()?.0,
            binding.format.clone(),
            binding.revision,
            binding.metadata.name.clone(),
        ))
    });
    let Some((file, format, revision, name)) = eligibility else {
        let report = write_report(&track, track.name().into());
        complete_write(report, responder, None, Err(unauthorized()));
        return;
    };
    let first = with_state(|state| {
        let first = !state.writes.contains_key(&file);
        state.writes.entry(file).or_default().push_back(WriteJob {
            track,
            responder,
            format,
            revision,
            name,
        });
        first
    });
    if first {
        spawn_local(drain_writes(file));
    }
}

async fn drain_writes(file: u32) {
    let mut revision = None;
    loop {
        let job = with_state(|state| {
            let next = state.writes.get_mut(&file).and_then(VecDeque::pop_front);
            if next.is_none() {
                state.writes.remove(&file);
            }
            next
        });
        let Some(job) = job else { return };
        let job_revision = revision.unwrap_or(job.revision);
        let id = job.track.binding();
        let mount_id = job.track.mount_id();
        let valid = Closure::<dyn Fn() -> bool>::new(move || is_writable(id, mount_id));
        let report = write_report(&job.track, job.name);
        if !is_writable(id, mount_id) {
            complete_write(report, job.responder, None, Err(unauthorized()));
            continue;
        }
        let value = publish(file, job_revision, &valid, job.format, job.track).await;
        let lost = flag(&value, "accessLost");
        let unknown = flag(&value, "unknown");
        let result = value
            .dyn_into::<Array>()
            .map(|array| {
                revision = array.get(2).as_f64();
            })
            .map_err(storage_error);
        if unknown {
            revision = Some(-1.0);
        }
        let release = with_state(|state| {
            let binding = state.bindings.get_mut(&id?)?;
            if let Some(revision) = revision {
                binding.revision = revision;
            }
            if lost {
                binding.metadata.writable = false;
                return binding.reservation.take();
            }
            None
        });
        drop(release);
        complete_write(report, job.responder, Some(!lost), result);
    }
}

fn is_writable(id: Option<DiskBindingId>, mount: u64) -> bool {
    with_state(|state| {
        id.and_then(|id| state.bindings.get(&id))
            .is_some_and(|binding| {
                binding.reservation.is_some()
                    && binding
                        .mount
                        .as_ref()
                        .is_some_and(|active| active.mount_id == mount)
            })
    })
}

async fn publish(
    file: u32,
    revision: f64,
    valid: &Closure<dyn Fn() -> bool>,
    format: DiskImageFormat,
    track: CompletedTrack,
) -> JsValue {
    let apply = Closure::<dyn FnMut(Uint8Array) -> JsValue>::new(move |current: Uint8Array| {
        let mut bytes = current.to_vec();
        match apply_recording(&format, &mut bytes, &track) {
            Ok(true) => Uint8Array::from(bytes.as_slice()).into(),
            Ok(false) => JsValue::NULL,
            Err(error) => JsValue::from_str(&error),
        }
    });
    let promise = write_host_track(
        file,
        revision,
        apply.as_ref().unchecked_ref(),
        valid.as_ref().unchecked_ref(),
    );
    JsFuture::from(promise).await.unwrap_or_else(|error| error)
}

fn flag(value: &JsValue, field: &str) -> bool {
    Reflect::get(value, &field.into())
        .ok()
        .and_then(|value| value.as_bool())
        == Some(true)
}

fn storage_error(value: JsValue) -> StorageFailure {
    StorageFailure {
        operation: "Publish disk recording".into(),
        cause: Reflect::get(&value, &"cause".into())
            .ok()
            .and_then(|value| value.as_string())
            .or_else(|| value.as_string())
            .unwrap_or_else(|| "Invalid browser storage response".into()),
        outcome: if flag(&value, "unknown") {
            StorageOutcome::Unknown
        } else {
            StorageOutcome::NotPublished
        },
        space_exhausted: flag(&value, "quota"),
        drive: None,
        medium: None,
    }
}

struct WriteReport {
    id: Option<DiskBindingId>,
    mount: u64,
    drive: usize,
    sequence: u64,
    name: String,
}

fn write_report(track: &CompletedTrack, name: String) -> WriteReport {
    WriteReport {
        id: track.binding(),
        mount: track.mount_id(),
        drive: track.drive(),
        sequence: track.sequence(),
        name,
    }
}

fn complete_write(
    report: WriteReport,
    responder: MediaResponder,
    writable: Option<bool>,
    result: Result<(), StorageFailure>,
) {
    responder.complete(HostCommand::DiskWriteFinished(DiskWriteFinished {
        mount_id: report.mount,
        binding: report.id,
        drive: report.drive,
        sequence: report.sequence,
        writable,
        result: result.map_err(|mut failure| {
            failure.drive = Some(report.drive);
            failure.medium = Some(report.name);
            failure
        }),
    }));
}
