//! Publish completed guest recordings in drive order and settle command barriers.

use super::{MachineOwner, PlayerDisks};
use crate::host_commands::HostCommand;
use config::FLOPPY_DRIVE_COUNT;
use save_state::disk_image::FloppyRecording;
use std::collections::VecDeque;
use std::task::Poll;

pub(super) type PendingWrite = VecDeque<FloppyRecording>;

impl PlayerDisks {
    pub(in crate::host_owner) fn waiting_for_write(&self) -> bool {
        self.pending.iter().flatten().any(|write| !write.is_empty())
    }
}

impl MachineOwner {
    pub(in crate::host_owner) fn collect_disk_writes(&mut self) {
        let batch = self.machine.floppy.take_floppy_recordings();
        if batch.is_empty() {
            return;
        }
        let recordings = batch.map(|recording| {
            let drive = recording.drive();
            if self.disks.read_only[drive]
                || !self.disks.write_access(drive)
                || self.disks.write_conflict(drive)
            {
                return None;
            }
            let change = self.disks.mounted_formats[drive]
                .as_ref()?
                .interpret(recording);
            (!change.is_empty()).then_some(change)
        });
        for recording in recordings.into_iter().flatten() {
            self.disks.pending[recording.drive]
                .get_or_insert_with(VecDeque::new)
                .push_back(recording);
        }
    }

    pub(in crate::host_owner) fn service_disk_writes(&mut self) {
        for drive in 0..FLOPPY_DRIVE_COUNT {
            while let (Some(write), Some(binding)) = (
                &mut self.disks.pending[drive],
                &mut self.disks.mounted[drive],
            ) {
                let Some(recording) = write.front() else {
                    break;
                };
                let result = crate::host_media::commit(binding, recording);
                let Poll::Ready(result) = result else { break };
                write.pop_front();
                if write.is_empty() {
                    self.disks.pending[drive] = None;
                }
                match result {
                    Ok(bytes) => {
                        if let Some(source) = &mut self.sources.disks[drive] {
                            source.bytes = bytes;
                        }
                        let source = binding.authorization_copy();
                        self.disks
                            .authorize(self.association.mounted[drive].as_deref(), Some(&source));
                    }
                    Err(mut failure) => {
                        self.disks.write_failed[drive] = true;
                        failure.drive = Some(drive);
                        failure.medium = Some(binding.name());
                        self.report_storage_failure(failure);
                    }
                }
                self.refresh_disk_protection();
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }

    pub(super) fn finish_disk_writes(&mut self, drive: Option<usize>) {
        if let Some(drive) = drive {
            if drive < FLOPPY_DRIVE_COUNT {
                self.machine.floppy.finish_floppy_recording(drive);
            }
        } else {
            self.machine.floppy.finish_floppy_recordings();
        }
        self.collect_disk_writes();
        self.service_disk_writes();
    }

    pub(super) fn disk_barrier(command: &HostCommand) -> Option<Option<usize>> {
        match command {
            HostCommand::MountDisk { drive, .. } | HostCommand::SetDiskReadOnly { drive, .. } => {
                Some(Some(*drive))
            }
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::MountLibraryDisk { drive, .. } => Some(Some(*drive)),
            HostCommand::Reset
            | HostCommand::ResetWarm
            | HostCommand::ResetPlayer(_)
            | HostCommand::Launch { .. }
            | HostCommand::QuickLoad { .. }
            | HostCommand::Shutdown => Some(None),
            HostCommand::RestorePlayer { .. } | HostCommand::LoadPlayerQuick { .. } => Some(None),
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RelocateLibraryDisks { .. } => Some(None),
            _ => None,
        }
    }

    pub(in crate::host_owner) fn check_disk_barrier(
        &mut self,
        command: &HostCommand,
    ) -> Result<(), String> {
        if let Some(drive) = Self::disk_barrier(command) {
            self.finish_disk_writes(drive);
            return self.disk_barrier_result(drive);
        }
        if Self::captures_progress(command) {
            self.service_disk_writes();
            return self.disk_barrier_result(None);
        }
        Ok(())
    }

    pub(in crate::host_owner) fn captures_progress(command: &HostCommand) -> bool {
        matches!(command, HostCommand::SaveSnapshot | HostCommand::QuickSave)
    }

    pub(super) fn disk_barrier_result(&self, drive: Option<usize>) -> Result<(), String> {
        if let Some(drive) = drive {
            self.check_disk_drive(drive)?;
        }
        for index in 0..FLOPPY_DRIVE_COUNT {
            if drive.is_some_and(|drive| drive != index) {
                continue;
            }
            if self.disks.pending[index].is_some() {
                return Err(format!("An ADF update for DF{index} is still in progress"));
            }
        }
        Ok(())
    }
}
