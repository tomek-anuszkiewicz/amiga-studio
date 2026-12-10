//! Worker entry points for the opt-in browser verification build.

use super::{with_web_owner, CommandSender};
use crate::host_commands::{HostCommand, HostReply, HostRequest, HOST_QUEUE_CAPACITY};
use std::cell::RefCell;
use wasm_bindgen::prelude::{wasm_bindgen, JsValue};

const FIRST_OVERLAP_TEST_REQUEST: u64 = 1 << 40;

thread_local! {
    static PAGE_COMMANDS: RefCell<Option<CommandSender>> = const { RefCell::new(None) };
    static OVERLAP_TEST_REPLIES: RefCell<Vec<(u64, bool)>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn register_page_commands(commands: &CommandSender) {
    PAGE_COMMANDS.set(Some(CommandSender {
        shared: commands.shared.clone(),
    }));
}

pub(crate) fn record_overlap_test_reply(reply: &HostReply) {
    let end = FIRST_OVERLAP_TEST_REQUEST + HOST_QUEUE_CAPACITY as u64;
    if (FIRST_OVERLAP_TEST_REQUEST..end).contains(&reply.id) {
        let offset = reply.id - FIRST_OVERLAP_TEST_REQUEST;
        OVERLAP_TEST_REPLIES.with_borrow_mut(|replies| replies.push((offset, reply.value.is_ok())));
    }
}

#[wasm_bindgen]
pub fn host_page_fill_overlap_test_queue(generation: u64) -> usize {
    PAGE_COMMANDS.with_borrow_mut(|commands| {
        let Some(commands) = commands else {
            return 0;
        };
        (0..HOST_QUEUE_CAPACITY)
            .take_while(|&offset| {
                commands
                    .try_send(HostRequest {
                        id: FIRST_OVERLAP_TEST_REQUEST + offset as u64,
                        generation,
                        command: HostCommand::SupplyUtc(offset as i64),
                    })
                    .is_ok()
            })
            .count()
    })
}

#[wasm_bindgen]
pub fn host_worker_observe_overlap() -> Result<String, JsValue> {
    with_web_owner(|owner| {
        let (status, overlapping) = owner.worker.overlap_state();
        OVERLAP_TEST_REPLIES.with_borrow(|replies| {
            serde_json::json!({
                "overlapping": overlapping,
                "running": status.running,
                "manually_paused": status.manually_paused,
                "cck": status.cck,
                "generation": status.generation,
                "replies": replies,
            })
            .to_string()
        })
    })
    .map_err(JsValue::from_str)
}

#[wasm_bindgen]
pub fn host_worker_observe(quick_restore: bool) -> Result<String, JsValue> {
    with_web_owner(|owner| owner.worker.observe_browser_owner(quick_restore))
        .map_err(JsValue::from_str)?
        .map_err(|error| JsValue::from_str(&error))
}

#[wasm_bindgen]
pub fn host_worker_observe_video() -> Result<String, JsValue> {
    with_web_owner(|owner| owner.worker.observe_video(&owner.ports))
        .map_err(JsValue::from_str)?
        .map_err(|error| JsValue::from_str(&error))
}

#[wasm_bindgen]
pub fn host_worker_observe_df0_track_zero() -> Result<Vec<u8>, JsValue> {
    with_web_owner(|owner| owner.worker.observe_df0_track_zero())
        .map_err(JsValue::from_str)?
        .map_err(|error| JsValue::from_str(&error))
}

#[wasm_bindgen]
pub fn host_worker_observe_guest_disk_read() -> Result<String, JsValue> {
    with_web_owner(|owner| owner.worker.observe_guest_disk_read())
        .map_err(JsValue::from_str)?
        .map_err(|error| JsValue::from_str(&error))
}

#[wasm_bindgen]
pub fn host_worker_arm_emulation_failure() -> Result<(), JsValue> {
    with_web_owner(|owner| owner.worker.arm_emulation_failure()).map_err(JsValue::from_str)
}

thread_local! {
    static ADF_OBSERVATIONS: RefCell<std::collections::VecDeque<JsValue>> = const { RefCell::new(std::collections::VecDeque::new()) };
}

fn record_adf_observation(
    phase: &str,
    request: u64,
    generation: u64,
    data: impl IntoIterator<Item = (&'static str, JsValue)>,
) {
    let observation = js_sys::Object::new();
    let attributes = [
        ("phase", JsValue::from_str(phase)),
        ("request", JsValue::from_str(&request.to_string())),
        ("generation", JsValue::from_str(&generation.to_string())),
    ];
    for (field, value) in attributes.into_iter().chain(data) {
        let _ = js_sys::Reflect::set(&observation, &JsValue::from_str(field), &value);
    }
    ADF_OBSERVATIONS.with_borrow_mut(|observations| {
        if observations.len() == 32 {
            observations.pop_front();
        }
        observations.push_back(observation.into());
    });
}

pub(crate) fn observe_adf_replacement(request: &HostRequest, drive: usize, disk: Option<&str>) {
    record_adf_observation(
        "replacement-ready",
        request.id,
        request.generation,
        [
            ("drive", JsValue::from(drive as u32)),
            ("disk", disk.map_or(JsValue::NULL, JsValue::from_str)),
        ],
    );
}

pub(crate) fn observe_adf_ingress(
    request: &HostRequest,
    prepared: &Result<crate::shared::storage::PreparedAdfs, String>,
) -> Option<(u64, u64)> {
    if let Ok(prepared) = prepared {
        for (drive, image) in prepared.drives.iter().enumerate() {
            let Some(image) = image else { continue };
            record_adf_observation(
                "image",
                request.id,
                request.generation,
                [
                    ("drive", JsValue::from(drive as u32)),
                    (
                        "disk",
                        image
                            .disk_id
                            .as_deref()
                            .map_or(JsValue::NULL, JsValue::from_str),
                    ),
                    (
                        "bytes",
                        js_sys::Uint8Array::from(image.bytes.as_slice()).into(),
                    ),
                ],
            );
        }
    }
    (matches!(
        request.command,
        HostCommand::MountDisk { .. }
            | HostCommand::Launch { .. }
            | HostCommand::RestorePlayer { .. }
            | HostCommand::LoadPlayerQuick { .. }
            | HostCommand::QuickLoad { .. }
            | HostCommand::ResetPlayer(_)
    ) && !matches!(
        request.command,
        HostCommand::MountDisk {
            disk_id: None,
            bytes: None,
            file: None,
            ..
        }
    ))
    .then_some((request.id, request.generation))
}

pub(crate) fn observe_adf_reply(trace: Option<(u64, u64)>, reply: &HostReply) {
    if let Some((request, generation)) = trace {
        record_adf_observation(
            "reply",
            request,
            generation,
            [
                ("accepted", JsValue::from(reply.value.is_ok())),
                (
                    "error",
                    reply
                        .value
                        .as_ref()
                        .err()
                        .map_or(JsValue::NULL, |error| JsValue::from_str(error)),
                ),
            ],
        );
    }
}

#[wasm_bindgen]
pub fn host_worker_take_adf_observations() -> js_sys::Array {
    ADF_OBSERVATIONS.with_borrow_mut(|observations| observations.drain(..).collect())
}

#[derive(serde::Serialize)]
struct DiskRecordingGate {
    drive: usize,
    surface: usize,
    first_tick: u32,
    ticks: u32,
}

thread_local! {
    static DISK_RECORDING_GATES: RefCell<Option<Vec<DiskRecordingGate>>> = const { RefCell::new(None) };
}

pub(crate) fn observe_disk_recording_gates(recordings: &machine_loop::floppy::MagneticRecordings) {
    DISK_RECORDING_GATES.with_borrow_mut(|capture| {
        let Some(gates) = capture.as_mut() else {
            return;
        };
        let remaining = 16usize.saturating_sub(gates.len());
        if remaining > 0 {
            let observed = recordings.clone().map(|gate| DiskRecordingGate {
                drive: gate.drive(),
                surface: gate.surface(),
                first_tick: gate.first_tick(),
                ticks: gate.count(),
            });
            gates.extend(observed.into_iter().take(remaining));
        }
    });
}

#[wasm_bindgen]
pub fn host_worker_start_recording_gate_observation() {
    DISK_RECORDING_GATES.set(Some(Vec::new()));
}

#[wasm_bindgen]
pub fn host_worker_take_recording_gate_observations() -> Result<String, JsValue> {
    let gates = DISK_RECORDING_GATES.with_borrow_mut(Option::take);
    serde_json::to_string(&gates).map_err(|error| JsValue::from_str(&error.to_string()))
}
