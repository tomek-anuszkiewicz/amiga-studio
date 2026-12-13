//! Send commands and receive events and pictures on the frontend.

use super::disk_dispatch::is_media_event;
use crate::commands::{FrontendEvent, HostCommand, HostEvent, HostRequest, HOST_QUEUE_CAPACITY};
use crate::shared::queues::{
    CommandSender, CommandWork, EventReceiver, HostBusy, HostRuntimeError, Mailboxes,
    PictureReceiver, HOST_RETRY_DELAY,
};
use crate::video::{FrameInfo, PictureChoice, RawFrame, VideoExchangeError};
use std::sync::atomic::Ordering;

impl CommandSender {
    fn try_command_mailboxes(&self) -> Option<std::sync::MutexGuard<'_, Mailboxes>> {
        if self.shared.failure.is_failed() || self.shared.stopped.load(Ordering::Acquire) {
            return None;
        }
        let mailboxes = self.shared.mailboxes.try_lock().ok()?;
        if mailboxes.queued_commands == HOST_QUEUE_CAPACITY
            || self.shared.stop.load(Ordering::Acquire)
        {
            return None;
        }
        Some(mailboxes)
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn try_game_overlap(&self, active: bool) -> bool {
        let Some(mut mailboxes) = self.try_command_mailboxes() else {
            return false;
        };
        mailboxes.queue_game_overlap(active);
        drop(mailboxes);
        self.shared.wake_worker();
        true
    }

    pub fn try_send(&mut self, request: HostRequest) -> Result<(), HostBusy> {
        let completion = match request.command {
            HostCommand::MediaPrepared(_) | HostCommand::DiskWriteFinished(_) => true,
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RestoreRomPrepared(_) => true,
            _ => false,
        };
        if completion {
            if self.shared.failure.is_failed()
                || self.shared.stopped.load(Ordering::Acquire)
                || self.shared.stop.load(Ordering::Acquire)
            {
                return Err(HostBusy(request.command));
            }
            let Ok(mut mailboxes) = self.shared.mailboxes.try_lock() else {
                return Err(HostBusy(request.command));
            };
            mailboxes
                .push_media_completion(request.command)
                .map_err(HostBusy)?;
            drop(mailboxes);
            self.shared.wake_worker();
            return Ok(());
        }
        let Some(mut mailboxes) = self.try_command_mailboxes() else {
            return Err(HostBusy(request.command));
        };
        let pausing = matches!(
            request.command,
            HostCommand::Pause | HostCommand::PauseForNavigation
        );
        if pausing {
            mailboxes.mapping.release();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let changing_view =
            matches!(&request.command,HostCommand::SwitchView(view) if *view!=mailboxes.input_view);
        #[cfg(target_arch = "wasm32")]
        let changing_view = false;
        #[cfg(not(target_arch = "wasm32"))]
        if changing_view {
            mailboxes.mapping.release_for_view_change();
        }
        if pausing || changing_view {
            mailboxes.input.clear();
            mailboxes.input_barrier = Some(request.id);
        }
        mailboxes.queued_commands += 1;
        mailboxes.commands.push_back(CommandWork::Request(request));
        drop(mailboxes);
        self.shared.wake_worker();
        Ok(())
    }
}

impl EventReceiver {
    pub fn try_recv(&mut self) -> Result<Option<FrontendEvent>, HostRuntimeError> {
        if self.shared.failure.is_failed() {
            return Err(self.shared.failure.error());
        }
        let mut boxes = match self.shared.mailboxes.try_lock() {
            Ok(boxes) => boxes,
            Err(_) => {
                self.wake.request_repaint_after(HOST_RETRY_DELAY);
                return Ok(None);
            }
        };
        if boxes.events.front().is_some_and(is_media_event) {
            // The platform adapter drains these in closure order even when draws stop.
            return Ok(None);
        }
        let event = boxes.events.pop_front().map(|event| match event {
            HostEvent::Frontend(event) => event,
            HostEvent::RunningSample(status) => {
                boxes.periodic_pending = false;
                FrontendEvent::StatusChanged(status)
            }
        });
        if matches!(event, Some(FrontendEvent::Reply(_))) {
            boxes.outstanding_replies -= 1;
        }
        drop(boxes);
        if event.is_some() {
            self.shared.wake_worker();
        }
        Ok(event)
    }
}

/// The borrow of the receiver admits one dequeued picture at a time.
#[derive(Debug)]
pub struct FrameReady<'a> {
    pub info: FrameInfo,
    frame: Option<RawFrame>,
    receiver: &'a PictureReceiver,
}
impl FrameReady<'_> {
    pub fn pixels(&self) -> &[u32] {
        self.frame.as_ref().map_or(&[], RawFrame::pixels)
    }
}
impl Drop for FrameReady<'_> {
    fn drop(&mut self) {
        drop(self.frame.take());
        self.receiver.shared.buffer_released();
    }
}

impl PictureReceiver {
    pub fn try_recv(&mut self) -> Result<Option<FrameReady<'_>>, VideoExchangeError> {
        self.take(|_| PictureChoice::Accept, false)
    }
    pub fn try_select(
        &mut self,
        choose: impl FnMut(FrameInfo) -> PictureChoice,
    ) -> Result<Option<FrameReady<'_>>, VideoExchangeError> {
        self.take(choose, true)
    }
    fn take(
        &mut self,
        choose: impl FnMut(FrameInfo) -> PictureChoice,
        newest: bool,
    ) -> Result<Option<FrameReady<'_>>, VideoExchangeError> {
        if self.shared.failure.is_failed() {
            return Ok(None);
        }
        let (frame, released) = self.shared.video.take(choose, newest, || {
            self.wake.request_repaint_after(HOST_RETRY_DELAY)
        })?;
        if released {
            self.shared.buffer_released();
        }
        Ok(frame.map(|frame| FrameReady {
            info: frame.info,
            frame: Some(frame),
            receiver: self,
        }))
    }
}
