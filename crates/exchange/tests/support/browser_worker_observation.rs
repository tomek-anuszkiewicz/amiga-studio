//! Observe the scheduler and machine owner in browser verification builds.

use super::WorkerLoop;
use crate::commands::{HostCommand, HostRequest, HostStatus};
use crate::shared::queues::{CommandWork, WorkerPorts};
use crate::worker::browser_owner_observation;

impl WorkerLoop {
    pub(crate) fn start_floppy_frame_observation(&mut self) {
        self.owner.start_floppy_frame_observation();
    }

    pub(crate) fn observe_floppy_frame(&self) -> Result<String, String> {
        self.owner.observe_floppy_frame()
    }

    pub(crate) fn observe_browser_owner(&self, quick_restore: bool) -> Result<String, String> {
        if quick_restore {
            return self
                .last_quick_restore
                .clone()
                .unwrap_or_else(|| Err("No progress restore has completed".into()));
        }
        browser_owner_observation::capture(&self.owner)
    }

    pub(crate) fn observe_video(&self, ports: &WorkerPorts) -> Result<String, String> {
        let boxes = ports
            .commands
            .0
            .mailboxes
            .lock()
            .map_err(|_| "Command storage is poisoned".to_string())?;
        let queued = boxes.commands.iter().any(|work| {
            matches!(
                work,
                CommandWork::Request(HostRequest {
                    command: HostCommand::CurrentPicture { .. },
                    ..
                })
            )
        });
        let picture = ports.pictures.0.video.observe_publication()?;
        self.diagnostic.capture(&self.owner, queued, picture)
    }

    pub(crate) fn observe_df0_track_zero(&self) -> Result<Vec<u32>, String> {
        browser_owner_observation::df0_track_zero(&self.owner)
    }

    pub(crate) fn observe_guest_disk_read(&self) -> Result<String, String> {
        browser_owner_observation::guest_disk_read(&self.owner)
    }

    pub(crate) fn overlap_state(&self) -> (HostStatus, bool) {
        (self.owner.status(), self.owner.game_overlapping())
    }
}
