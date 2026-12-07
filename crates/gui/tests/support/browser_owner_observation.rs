//! Read the owner in the opt-in Chromium verification build.

use crate::host_owner::MachineOwner;

#[derive(serde::Serialize)]
struct OwnerCapture {
    snapshot: save_state::SaveState,
    cck: u64,
    generation: u64,
    running: bool,
    pause_pending: bool,
    speed: f64,
    has_quicksave: bool,
}

pub(super) fn capture(owner: &MachineOwner) -> Result<String, String> {
    let status = owner.status();
    serde_json::to_string(&OwnerCapture {
        snapshot: owner.capture_save()?,
        cck: status.cck,
        generation: status.generation,
        running: status.running,
        pause_pending: status.pause_pending,
        speed: status.speed,
        has_quicksave: status.has_quicksave,
    })
    .map_err(|error| error.to_string())
}
