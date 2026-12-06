//! Browser disk and Kickstart selection.

use super::{EmulatorApp, FileAction, FileResult, FileSelection};
use crate::disk_import::{
    check_disk_source_size, decode_disk_source, is_adf, DiskSelection, MAX_DISK_CHOICES,
};
use crate::host_commands::DiskFile;
use js_sys::{Array, Promise, Uint8Array};
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
    time::Duration,
};
use wasm_bindgen::{prelude::wasm_bindgen, JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{File, FileSystemFileHandle};

#[wasm_bindgen(module = "/src/file_actions/browser_files.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    fn pick_file(
        kind: &str,
        title: &str,
        extensions: &Array,
        multiple: bool,
    ) -> Result<Promise, JsValue>;
}

#[wasm_bindgen(module = "/host_bridge.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    fn register_disk_file(handle: &FileSystemFileHandle) -> Result<Promise, JsValue>;
}

pub(super) struct HostFileSelection {
    name: String,
    data: Vec<u8>,
}

const FILE_POLL_INTERVAL: Duration = Duration::from_millis(50);

struct BrowserFileTask {
    action: FileAction,
    future: Pin<Box<dyn Future<Output = FileResult>>>,
}

#[derive(Debug, Default)]
pub struct FilePicker {
    pending: Option<BrowserFileTask>,
}

impl std::fmt::Debug for BrowserFileTask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("BrowserFileTask")
            .field(&self.action)
            .finish()
    }
}

impl FileAction {
    fn key(self) -> &'static str {
        match self {
            Self::AddKickstart => "add-kickstart",
            Self::SetupDisk(_) => "setup-disk",
        }
    }
}

impl BrowserFileTask {
    fn new(action: FileAction) -> Result<Self, JsValue> {
        let extensions = action
            .extensions()
            .iter()
            .map(|extension| JsValue::from_str(&format!(".{extension}")))
            .collect();
        let multiple = matches!(action, FileAction::SetupDisk(_));
        let selection = pick_file(action.key(), action.title(), &extensions, multiple)?;
        let future = Box::pin(read_selected_files(action, selection));
        Ok(Self { action, future })
    }
}

async fn read_selected_files(action: FileAction, selection: Promise) -> FileResult {
    let selected = JsFuture::from(selection).await.map_err(file_read_error)?;
    if selected.is_null() {
        return Ok(None);
    }
    let selected = Array::from(&selected);
    if let FileAction::SetupDisk(drive) = action {
        return Ok(Some(FileSelection::Disks {
            drive,
            selection: decode_selected_disks(selected).await,
        }));
    }
    let file: File = selected.get(0).dyn_into().map_err(file_read_error)?;
    let buffer = JsFuture::from(file.array_buffer())
        .await
        .map_err(file_read_error)?;
    let name = file.name();
    let data = Uint8Array::new(&buffer).to_vec();
    Ok(Some(FileSelection::Host(HostFileSelection { name, data })))
}

fn file_read_error(error: JsValue) -> String {
    format!("Could not read selected file: {error:?}")
}

async fn decode_selected_disks(sources: Array) -> DiskSelection {
    let mut selection = DiskSelection::default();
    for source in sources.iter() {
        if selection.images.len() >= MAX_DISK_CHOICES {
            selection.issues.push(format!(
                "Disk selection exceeds the {MAX_DISK_CHOICES}-image limit"
            ));
            break;
        }
        let (file, handle) = match browser_disk_file(source).await {
            Ok(selected) => selected,
            Err(error) => {
                selection
                    .issues
                    .push(format!("Could not read selected disk: {error:?}"));
                continue;
            }
        };
        let name = file.name();
        if let Err(error) = check_disk_source_size(&name, file.size() as u64) {
            selection.issues.push(format!("{name}: {error}"));
            continue;
        }
        match JsFuture::from(file.array_buffer()).await {
            Ok(buffer) => {
                let mut decoded =
                    decode_disk_source(&name, &name, Uint8Array::new(&buffer).to_vec());
                if is_adf(&name) {
                    if let (Some(image), Some(handle)) = (decoded.images.first_mut(), handle) {
                        match browser_disk_binding(&handle).await {
                            Ok(file) => image.file = Some(file),
                            Err(error) => decoded.issues.push(format!(
                                "{name}: Could not keep access to the file: {error:?}"
                            )),
                        }
                    }
                }
                selection.issues.extend(decoded.issues);
                let remaining = MAX_DISK_CHOICES - selection.images.len();
                if decoded.images.len() > remaining {
                    selection.issues.push(format!(
                        "{name}: Disk selection exceeds the {MAX_DISK_CHOICES}-image limit"
                    ));
                }
                selection
                    .images
                    .extend(decoded.images.into_iter().take(remaining));
            }
            Err(error) => selection
                .issues
                .push(format!("{name}: Could not read selected file: {error:?}")),
        }
    }
    selection
}

async fn browser_disk_file(
    source: JsValue,
) -> Result<(File, Option<FileSystemFileHandle>), JsValue> {
    if source.is_instance_of::<File>() {
        return Ok((source.dyn_into()?, None));
    }
    let handle: FileSystemFileHandle = source.dyn_into()?;
    let file = JsFuture::from(handle.get_file()).await?.dyn_into()?;
    Ok((file, Some(handle)))
}

async fn browser_disk_binding(handle: &FileSystemFileHandle) -> Result<DiskFile, JsValue> {
    let id = JsFuture::from(register_disk_file(handle)?).await?;
    id.as_f64()
        .map(|id| DiskFile::Browser(id as u32))
        .ok_or_else(|| JsValue::from_str("The browser returned an invalid disk file reference."))
}

impl EmulatorApp {
    pub(super) fn accept_host_file_selection(&mut self, selection: HostFileSelection) {
        match self.supply_browser_kickstart(selection.name, selection.data) {
            Ok(()) => {
                self.file_error = None;
                if let Some(editor) = &mut self.player.editor {
                    editor.error = None;
                }
            }
            Err(error) => {
                self.configuration_error(error.clone());
                self.file_error = Some(error);
            }
        }
    }
}

impl FilePicker {
    pub(crate) fn is_open(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn open(app: &mut EmulatorApp, action: FileAction) -> FileResult {
        // The browser requires the picker call to run during the initiating click.
        let task = BrowserFileTask::new(action)
            .map_err(|error| format!("Could not open file picker: {error:?}"))?;
        app.file_picker.pending = Some(task);
        Ok(None)
    }

    // Host I/O completion is pulled here; it never calls into the machine asynchronously.
    pub(super) fn poll(app: &mut EmulatorApp, ctx: &egui::Context) -> FileResult {
        let Some(task) = &mut app.file_picker.pending else {
            return Ok(None);
        };
        match task
            .future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(result) => {
                app.file_picker.pending = None;
                ctx.request_repaint();
                result
            }
            Poll::Pending => {
                ctx.request_repaint_after(FILE_POLL_INTERVAL);
                Ok(None)
            }
        }
    }
}
