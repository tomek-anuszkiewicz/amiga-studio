//! GUI bookkeeping for acknowledged Studio switches and stopped inspections.

use super::{AppHost, HostEffect};
use crate::host_commands::{
    HistoryCommand, HostCommand, HostReply, HostValue, StudioCommand, StudioValue, ViewMode,
};
use crate::host_runtime::HostRuntime;

#[derive(Debug, Default)]
pub(super) struct InspectionRequests {
    pub(super) requested: bool,
    capacity: Option<usize>,
}

impl AppHost {
    pub(crate) fn set_studio_capacity(&mut self, capacity: usize) {
        self.inspection.capacity = Some(capacity);
    }

    pub(crate) fn switch_view(&mut self, view: ViewMode) {
        self.capture_requested = false;
        self.keyboard_pending.clear();
        self.commands.clear();
        self.native_input.release_generation = Some(self.status.generation);
        self.queue(HostCommand::SwitchView(view));
    }

    pub(crate) fn switch_pending(&self) -> bool {
        self.status.switch_pending
            || self.runtime.as_ref().is_some_and(HostRuntime::view_pending)
            || self
                .queued
                .iter()
                .any(|(command, _)| matches!(command, HostCommand::SwitchView(_)))
    }

    pub(crate) fn studio_active(&self, view: ViewMode) -> bool {
        view == ViewMode::Developer && self.status.view == view && !self.switch_pending()
    }

    pub(crate) fn continuous_requested(&self) -> bool {
        self.status.continuous_run
            || self
                .queued
                .iter()
                .any(|(_, effect)| matches!(effect, HostEffect::Run))
            || self
                .pending
                .values()
                .any(|effect| matches!(effect, HostEffect::Run))
    }

    pub(super) fn accept_inspection(&mut self, view: ViewMode, reply: HostReply) {
        self.inspection.requested = false;
        if self.studio_active(view)
            && reply.status.generation == self.status.generation
            && reply.status.view_epoch == self.status.view_epoch
        {
            if let Ok(HostValue::Studio(StudioValue::Inspection(data))) = reply.value {
                self.data = Some(data);
                self.inspector_revision = Some(reply.status.revision);
            }
        }
    }

    pub(super) fn apply_studio_capacity(&mut self, view: ViewMode) {
        if self.studio_active(view) {
            if let Some(capacity) = self.inspection.capacity.take() {
                self.queued.push_front((
                    HostCommand::Studio(StudioCommand::History(HistoryCommand::Capacity(capacity))),
                    HostEffect::Command,
                ));
            }
        }
    }

    pub(super) fn poll_studio_inspection(&mut self, view: ViewMode) {
        if self.studio_active(view)
            && !self.status.running
            && !self.status.shutdown
            && !self.inspection.requested
            && self.inspector_revision != Some(self.status.revision)
            && self.queued.is_empty()
            && self.error.is_none()
        {
            self.queue_effect(
                HostCommand::Studio(StudioCommand::Inspect),
                HostEffect::Inspection,
            );
            self.inspection.requested = true;
            self.flush();
        }
    }
}
