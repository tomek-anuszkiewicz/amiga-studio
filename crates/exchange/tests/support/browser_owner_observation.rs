//! Read the owner in the opt-in Chromium verification build.

use super::machine::MachineOwner;
use crate::host_commands::HostStatus;
use crate::host_video::FrameInfo;
use machine_loop::floppy::TRACK_BITS;

#[derive(Default, serde::Serialize)]
pub(super) struct VideoObservation {
    current_picture_requests: u64,
    current_picture_cck: Option<u64>,
    status_events: u64,
    last_status_running: Option<bool>,
    pause_replies: u64,
    pause_reply_pending: Option<bool>,
}

impl VideoObservation {
    pub(super) fn current_picture(&mut self, cck: u64) {
        self.current_picture_requests += 1;
        self.current_picture_cck = Some(cck);
    }
    pub(super) fn status(&mut self, status: HostStatus) {
        self.status_events += 1;
        self.last_status_running = Some(status.running);
    }
    pub(super) fn pause_reply(&mut self, status: HostStatus) {
        self.pause_replies += 1;
        self.pause_reply_pending = Some(status.pause_pending);
    }
    pub(super) fn capture(
        &self,
        owner: &MachineOwner,
        queued: bool,
        (depth, picture): (usize, Option<FrameInfo>),
    ) -> Result<String, String> {
        #[derive(serde::Serialize)]
        struct Sample<'a> {
            #[serde(flatten)]
            counters: &'a VideoObservation,
            cck: u64,
            generation: u64,
            df0_disk: Option<&'a str>,
            field: u64,
            running: bool,
            pause_pending: bool,
            field_finished: bool,
            d0: u32,
            d2: u32,
            d3: u32,
            picture_count: u64,
            picture_depth: usize,
            picture_field: Option<u64>,
            picture_cck: Option<u64>,
            queued_current_picture: bool,
            drive_activity: u64,
        }
        let status = owner.status();
        let (d0, d2, d3, field_finished) = owner.video_marker();
        serde_json::to_string(&Sample {
            counters: self,
            cck: status.cck,
            generation: status.generation,
            df0_disk: owner.df0_disk_id(),
            field: status.field_number,
            running: status.running,
            pause_pending: status.pause_pending,
            field_finished,
            d0,
            d2,
            d3,
            picture_count: status.publication,
            picture_depth: depth,
            picture_field: picture.map(|info| info.field_number),
            picture_cck: picture.map(|info| info.cck),
            queued_current_picture: queued,
            drive_activity: status.drives[0].activity_sequence,
        })
        .map_err(|error| error.to_string())
    }
}

pub(super) fn guest_disk_read(owner: &MachineOwner) -> Result<String, String> {
    #[derive(serde::Serialize)]
    struct Sample {
        cck: u64,
        running: bool,
        d0: u32,
        d3: u32,
        buffer: Vec<u8>,
    }
    let status = owner.status();
    let (d0, _, d3, _) = owner.video_marker();
    serde_json::to_string(&Sample {
        cck: status.cck,
        running: status.running,
        d0,
        d3,
        buffer: owner.guest_disk_read_buffer(),
    })
    .map_err(|error| error.to_string())
}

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

pub(super) fn df0_track_zero(owner: &MachineOwner) -> Result<Vec<u8>, String> {
    let track = owner
        .df0_track_zero()
        .ok_or("DF0 has no surface zero to observe")?;
    (0..TRACK_BITS as usize)
        .map(|cell| {
            track
                .nominal_cell_samples(cell)
                .ok_or("DF0 surface zero has no nominal cell samples".into())
        })
        .collect()
}
