//! Matches queued pictures to the state and requests accepted by the GUI.

use super::{AppHost, HostEffect};
use crate::video_frame::VideoFrame;
use exchange::commands::{HostCommand, HostReply, HostStatus};
use exchange::video::{FrameInfo, PictureChoice};

#[derive(Debug, Default)]
pub(super) struct Pictures {
    refresh_stopped: bool,
    queued_cck: Option<u64>,
    stopped: Option<PictureRequest>,
    pub(super) restore_reply: Option<HostReply>,
    pub(super) restored_frame: Option<VideoFrame>,
}

#[derive(Debug)]
struct PictureRequest {
    id: u64,
    cck: u64,
}

impl Pictures {
    pub(super) fn accept_status(&mut self, previous: HostStatus, next: HostStatus, first: bool) {
        let changed_view = {
            #[cfg(not(target_arch = "wasm32"))]
            {
                previous.view_epoch != next.view_epoch
            }
            #[cfg(target_arch = "wasm32")]
            {
                false
            }
        };
        if next.running || next.pause_pending || next.shutdown {
            self.invalidate_stop();
        } else if first
            || previous.running
            || previous.cck != next.cck
            || previous.generation != next.generation
            || changed_view
        {
            self.refresh_stop();
        }
    }

    pub(super) fn refresh_stop(&mut self) {
        self.invalidate_stop();
        self.refresh_stopped = true;
    }

    pub(super) fn invalidate_stop(&mut self) {
        self.refresh_stopped = false;
        self.queued_cck = None;
        self.stopped = None;
    }

    pub(super) fn is_idle(&self) -> bool {
        !self.refresh_stopped && self.queued_cck.is_none() && self.stopped.is_none()
    }

    pub(super) fn is_queued(&self, cck: u64) -> bool {
        self.queued_cck == Some(cck)
    }

    pub(super) fn request_submitted(&mut self, id: u64, cck: u64) {
        self.queued_cck = None;
        self.stopped = Some(PictureRequest { id, cck });
    }

    pub(super) fn reject_request(&mut self, id: u64) {
        if self
            .stopped
            .as_ref()
            .is_some_and(|request| request.id == id)
        {
            self.stopped = None;
        }
    }

    fn choose(
        &self,
        info: FrameInfo,
        status: HostStatus,
        accepted_initial_status: bool,
        generation_pending: bool,
        switch_pending: bool,
    ) -> PictureChoice {
        if !accepted_initial_status {
            return PictureChoice::Wait;
        }
        let timeline = picture_timeline(info, status);
        if timeline != PictureChoice::Accept {
            return timeline;
        }
        if generation_pending || switch_pending {
            // Releasing obsolete handles gives the worker room for the incoming view or timeline.
            return PictureChoice::Discard;
        }
        let eligible = if let Some(id) = info.request_id {
            !status.running
                && info.cck == status.cck
                && self
                    .stopped
                    .as_ref()
                    .is_some_and(|request| request.id == id && request.cck == info.cck)
        } else {
            status.running
        };
        if eligible {
            PictureChoice::Accept
        } else {
            PictureChoice::Discard
        }
    }
}

impl AppHost {
    pub(crate) fn request_stopped_picture(&mut self) {
        if self.accepted_initial_status
            && self.picture.refresh_stopped
            && !self.status.running
            && !self.status.pause_pending
            && !self.status.shutdown
            && self.error.is_none()
            && self.generation_barrier.is_none()
            && !self.switch_pending()
            && !self
                .queued
                .iter()
                .any(|(_, effect)| matches!(effect, HostEffect::Run))
            && !self
                .pending
                .values()
                .any(|command| matches!(command.effect, HostEffect::Run))
        {
            let cck = self.status.cck;
            self.picture.refresh_stopped = false;
            self.picture.queued_cck = Some(cck);
            self.queue_effect(HostCommand::CurrentPicture { cck }, HostEffect::Picture);
        }
    }

    pub(crate) fn latest_picture(&self) -> Option<&VideoFrame> {
        self.latest_video
            .as_ref()
            .filter(|frame| frame.matches(self.status))
    }

    pub(crate) fn read_picture(&mut self) -> Result<(), String> {
        if let Some(frame) = self.picture.restored_frame.take() {
            self.latest_video = Some(frame);
            return Ok(());
        }
        if self.picture.restore_reply.is_some() {
            return Ok(());
        }
        let switch_pending = self.switch_pending();
        let Some(frontend) = &mut self.frontend else {
            return Ok(());
        };
        let frame = frontend
            .pictures
            .try_select(|info| {
                self.picture.choose(
                    info,
                    self.status,
                    self.accepted_initial_status,
                    self.generation_barrier.is_some(),
                    switch_pending,
                )
            })
            .map_err(|error| error.to_string())?;
        let Some(frame) = frame else {
            return Ok(());
        };
        if frame.info.request_id.is_some() {
            self.picture.stopped = None;
        }
        // The selected picture supersedes the latest one. A pending upload or
        // native capture keeps its own reference to the previous pixels.
        self.latest_video = None;
        self.latest_video = Some(self.video_images.convert(frame.info, frame.pixels()));
        Ok(())
    }

    pub(super) fn take_restored_picture(
        &mut self,
        reply: &HostReply,
    ) -> Result<Option<VideoFrame>, String> {
        let Some(frontend) = &mut self.frontend else {
            return Ok(None);
        };
        let frame = frontend
            .pictures
            .try_select(|info| {
                let timeline = picture_timeline(info, reply.status);
                if timeline == PictureChoice::Accept
                    && (info.request_id != Some(reply.id) || info.cck != reply.status.cck)
                {
                    return PictureChoice::Wait;
                }
                timeline
            })
            .map_err(|error| error.to_string())?;
        let Some(frame) = frame else {
            return Ok(None);
        };
        // The exact raster is ready for the restore reply's new generation.
        self.latest_video = None;
        Ok(Some(self.video_images.convert(frame.info, frame.pixels())))
    }
}

fn picture_timeline(info: FrameInfo, status: HostStatus) -> PictureChoice {
    if info.generation != status.generation {
        return if info.generation < status.generation {
            PictureChoice::Discard
        } else {
            PictureChoice::Wait
        };
    }
    #[cfg(not(target_arch = "wasm32"))]
    if info.view_epoch != status.view_epoch {
        return if info.view_epoch < status.view_epoch {
            PictureChoice::Discard
        } else {
            PictureChoice::Wait
        };
    }
    PictureChoice::Accept
}
