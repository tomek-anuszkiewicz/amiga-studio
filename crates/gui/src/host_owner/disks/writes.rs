//! Publish completed guest recordings in drive order and settle command barriers.

use super::{MachineOwner, PlayerDisks};
use crate::host_commands::HostCommand;
use config::FLOPPY_DRIVE_COUNT;
use save_state::disk_image::FloppyRecording;
use std::collections::VecDeque;
use std::task::Poll;

#[derive(Debug)]
pub(super) struct PendingWrite {
    recordings: VecDeque<FloppyRecording>,
    error: Option<String>,
}

impl PlayerDisks {
    pub(in crate::host_owner) fn error(&self, drive: usize) -> Option<&str> {
        self.pending[drive].as_ref()?.error.as_deref()
    }

    pub(in crate::host_owner) fn waiting_for_write(&self) -> bool {
        self.pending
            .iter()
            .flatten()
            .any(|write| write.error.is_none())
    }
}

impl MachineOwner {
    pub(crate) fn disk_write_error(&self, drive: usize) -> Option<&str> {
        self.disks.error(drive)
    }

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
            let write = self.disks.pending[recording.drive].get_or_insert_with(|| PendingWrite {
                recordings: VecDeque::new(),
                error: None,
            });
            write.recordings.push_back(recording);
        }
    }

    pub(in crate::host_owner) fn service_disk_writes(&mut self) {
        for drive in 0..FLOPPY_DRIVE_COUNT {
            while let (Some(write), Some(binding)) = (
                &mut self.disks.pending[drive],
                &mut self.disks.mounted[drive],
            ) {
                if write.error.is_some() {
                    break;
                }
                let Some(recording) = write.recordings.front() else {
                    break;
                };
                match crate::host_media::commit(binding, recording) {
                    Poll::Pending => break,
                    Poll::Ready(Ok(bytes)) => {
                        write.recordings.pop_front();
                        let finished = write.recordings.is_empty();
                        if let Some(source) = &mut self.sources.disks[drive] {
                            source.bytes = bytes;
                        }
                        let binding = binding.clone();
                        self.disks
                            .authorize(self.association.mounted[drive].as_deref(), Some(&binding));
                        if finished {
                            self.disks.pending[drive] = None;
                        }
                        self.refresh_disk_protection();
                        self.revision = self.revision.wrapping_add(1);
                    }
                    Poll::Ready(Err(error)) => {
                        let name = self.sources.disks[drive]
                            .as_ref()
                            .and_then(|source| source.name.as_deref())
                            .map_or_else(|| binding.name(), str::to_owned);
                        write.error = Some(format!("Could not update DF{drive} ({name}): {error}"));
                        self.refresh_disk_protection();
                        self.revision = self.revision.wrapping_add(1);
                    }
                }
            }
        }
    }

    fn finish_disk_writes(&mut self, drive: Option<usize>) {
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

    fn disk_barrier(command: &HostCommand) -> Option<Option<usize>> {
        match command {
            HostCommand::MountDisk { drive, .. } | HostCommand::SetDiskReadOnly { drive, .. } => {
                Some(Some(*drive))
            }
            HostCommand::Reset
            | HostCommand::ResetWarm
            | HostCommand::ResetPlayer(_)
            | HostCommand::Launch { .. }
            | HostCommand::RestorePlayer { .. }
            | HostCommand::LoadPlayerQuick { .. }
            | HostCommand::QuickLoad { .. }
            | HostCommand::Shutdown => Some(None),
            _ => None,
        }
    }

    pub(in crate::host_owner) fn check_disk_barrier(
        &mut self,
        command: &HostCommand,
    ) -> Result<(), String> {
        let Some(drive) = Self::disk_barrier(command) else {
            return Ok(());
        };
        self.finish_disk_writes(drive);
        self.disk_barrier_result(drive)
    }

    fn disk_barrier_result(&self, drive: Option<usize>) -> Result<(), String> {
        if let Some(drive) = drive {
            self.check_disk_drive(drive)?;
        }
        for index in 0..FLOPPY_DRIVE_COUNT {
            if drive.is_some_and(|drive| drive != index) {
                continue;
            }
            if let Some(write) = &self.disks.pending[index] {
                return Err(write.error.as_ref().map_or_else(
                    || format!("An ADF update for DF{index} is still in progress"),
                    |error| format!("{error}. Retry or discard the pending update."),
                ));
            }
        }
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn prepare_disk_command(&mut self, command: &HostCommand) -> bool {
        if let Some(drive) = Self::disk_barrier(command) {
            self.finish_disk_writes(drive);
            if self.disks.waiting_for_write() {
                return false;
            }
            if self.disk_barrier_result(drive).is_err() {
                return true;
            }
        }
        self.prepare_disk_reads(command)
    }

    pub(in crate::host_owner) fn retry_disk_write(&mut self, drive: usize) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        let pending = self.disks.pending[drive]
            .as_mut()
            .ok_or_else(|| format!("DF{drive} has no pending ADF update"))?;
        pending.error = None;
        self.service_disk_writes();
        if let Some(error) = self.disks.error(drive) {
            return Err(error.to_string());
        }
        Ok(())
    }

    pub(in crate::host_owner) fn discard_disk_write(&mut self, drive: usize) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        if self.disks.error(drive).is_none() {
            return Err(format!("DF{drive} has no failed ADF update"));
        }
        self.disks.pending[drive] = None;
        self.refresh_disk_protection();
        Ok(())
    }
}
