//! Deliver magnetic closures at field and stop boundaries and settle dependent commands.

use super::{MachineOwner, PlayerDisks};
use crate::host_commands::HostCommand;
use crate::shared::storage::{ClosedTrack, DiskWriteFinished, WriteMount};
use config::FLOPPY_DRIVE_COUNT;

#[derive(Debug)]
pub(super) struct OutstandingWrites {
    first: u64,
    last: u64,
    completed: std::collections::BTreeMap<u64, DiskWriteFinished>,
}

impl PlayerDisks {
    pub(super) fn invalidate_mount(&mut self, drive: usize) {
        if let Some(mount) = self.mounts[drive].take() {
            mount.invalidate();
        }
    }

    fn mount_for_write(
        &mut self,
        drive: usize,
        disk: Option<&str>,
        image_name: Option<&str>,
    ) -> &mut WriteMount {
        self.mounts[drive].get_or_insert_with(|| {
            self.next_mount += 1;
            let binding = self.mounted[drive].as_ref();
            let name = binding.map_or_else(
                || image_name.or(disk).unwrap_or("Unnamed disk").to_owned(),
                |file| file.name(),
            );
            let disk = disk.unwrap_or(&name).to_owned();
            WriteMount::new(
                self.next_mount,
                disk,
                name,
                drive,
                self.mounted_formats[drive].as_ref(),
                binding,
            )
        })
    }
}

impl MachineOwner {
    pub(super) fn stage_disk_writes(&mut self) {
        let batch = self.machine.floppy.take_floppy_recordings();
        if batch.is_empty() {
            return;
        }
        #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
        crate::host_runtime::observe_disk_recording_gates(&batch);
        for snapshot in batch.into_snapshots() {
            let drive = snapshot.drive();
            let name = self.sources.disks[drive]
                .as_ref()
                .and_then(|image| image.name.as_deref());
            let mount =
                self.disks
                    .mount_for_write(drive, self.association.mounted[drive].as_deref(), name);
            let event = mount.close_track(snapshot);
            let outstanding = self
                .disks
                .outstanding
                .entry(event.mount_id())
                .or_insert_with(|| OutstandingWrites {
                    first: event.sequence(),
                    last: event.sequence(),
                    completed: Default::default(),
                });
            outstanding.last = event.sequence();
            self.disks.staged.push(event);
        }
    }

    pub(in crate::worker::machine) fn collect_disk_writes(&mut self) {
        self.stage_disk_writes();
        self.disks.ready.append(&mut self.disks.staged);
    }

    pub(crate) fn take_closed_tracks(&mut self) -> Vec<ClosedTrack> {
        std::mem::take(&mut self.disks.ready)
    }

    pub(crate) fn complete_disk_write(&mut self, outcome: DiskWriteFinished) {
        let id = outcome.mount_id;
        // A newly delivered stale event can finish before an older in-flight
        // attempt. Keep the original result order, including for retired mounts.
        let Some(pending) = self.disks.outstanding.get_mut(&id) else {
            return;
        };
        pending.completed.insert(outcome.sequence, outcome);
        while let Some(pending) = self.disks.outstanding.get_mut(&id) {
            let Some(result) = pending.completed.remove(&pending.first) else {
                break;
            };
            if pending.first == pending.last {
                self.disks.outstanding.remove(&id);
            } else {
                pending.first += 1;
            }
            self.apply_disk_outcome(result);
        }
    }

    fn apply_disk_outcome(&mut self, outcome: DiskWriteFinished) {
        let drive = outcome.drive;
        let current = self.disks.mounts[drive]
            .as_ref()
            .is_some_and(|mount| mount.id == outcome.mount_id);
        if current {
            if let (Some(binding), Some(update)) =
                (self.disks.mounted[drive].as_mut(), outcome.binding)
            {
                binding.apply_update(update);
                let authorization = binding.authorization_copy();
                self.disks.authorize(
                    self.association.mounted[drive].as_deref(),
                    Some(&authorization),
                );
            }
            self.refresh_disk_protection();
        }
        match outcome.result {
            Ok(bytes) if current => {
                if let Some(source) = self.sources.disks[drive].as_mut() {
                    source.bytes = bytes;
                }
            }
            Err(failure) => {
                if current {
                    self.disks.write_failed[drive] = true;
                }
                self.report_storage_failure(failure);
                if !self.machine.running {
                    self.collect_disk_writes();
                }
            }
            Ok(_) => {}
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Eject and replacement invalidate the outgoing mount. Protection changes
    /// and commands that consume current sources settle first.
    fn disk_barrier(command: &HostCommand) -> Option<Option<usize>> {
        match command {
            HostCommand::SetDiskReadOnly { drive, .. } => Some(Some(*drive)),
            HostCommand::Reset
            | HostCommand::ResetWarm
            | HostCommand::ResetPlayer(_)
            | HostCommand::Launch { .. }
            | HostCommand::QuickLoad { .. }
            | HostCommand::Shutdown
            | HostCommand::RestorePlayer { .. }
            | HostCommand::LoadPlayerQuick { .. }
            | HostCommand::SaveSnapshot
            | HostCommand::QuickSave => Some(None),
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RelocateLibraryDisks { .. } => Some(None),
            _ => None,
        }
    }

    pub(in crate::worker::machine) fn disk_write_pending(&self, drive: usize) -> bool {
        self.disks.mounts[drive]
            .as_ref()
            .is_some_and(|mount| self.disks.outstanding.contains_key(&mount.id))
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    pub(in crate::worker::machine) fn observe_disk_settlement(
        &self,
        drive: usize,
        media_word_offsets: [Option<usize>; 2],
    ) -> Result<crate::host_commands::HostValue, String> {
        let mount = self
            .disks
            .mounts
            .get(drive)
            .ok_or("Invalid floppy drive index")?
            .as_ref();
        // The source is updated by the successful publication acknowledgment.
        let media_words = media_word_offsets.map(|offset| {
            let bytes = &self.sources.disks[drive].as_ref()?.bytes;
            let word = bytes.get(offset?..)?.first_chunk()?;
            Some(u32::from_be_bytes(*word))
        });
        Ok(crate::host_commands::HostValue::DiskSettlement {
            mount_id: mount.map(|mount| mount.id),
            recordings: mount.map_or(0, WriteMount::recordings),
            pending: self.disk_write_pending(drive) || self.machine.floppy.recording_pending(drive),
            media_words,
        })
    }

    pub(crate) fn prepare_disk_command(&mut self, command: &HostCommand) -> bool {
        self.check_disk_barrier(command).is_ok()
    }

    pub(in crate::worker::machine) fn check_disk_barrier(
        &mut self,
        command: &HostCommand,
    ) -> Result<(), String> {
        let Some(drive) = Self::disk_barrier(command) else {
            return Ok(());
        };
        let pending = |owner: &Self| match drive {
            Some(drive) if drive < FLOPPY_DRIVE_COUNT => owner.disk_write_pending(drive),
            Some(_) => false,
            None if matches!(command, HostCommand::Shutdown) => !owner.disks.outstanding.is_empty(),
            None => owner
                .disks
                .mounts
                .iter()
                .flatten()
                .any(|mount| owner.disks.outstanding.contains_key(&mount.id)),
        };
        let waiting = || "A dependent disk update is still in progress".to_owned();
        if pending(self) {
            return Err(waiting());
        }
        if Self::protects_disk_for_settlement(command) {
            if let Some(drive) = drive {
                self.protect_disk_for_settlement(drive);
            } else {
                for drive in 0..FLOPPY_DRIVE_COUNT {
                    self.protect_disk_for_settlement(drive);
                }
            }
        } else if drive.is_none()
            && !matches!(command, HostCommand::SaveSnapshot | HostCommand::QuickSave)
        {
            self.machine.floppy.finish_floppy_recordings();
        }
        self.stage_disk_writes();
        if !self.machine.running {
            self.disks.ready.append(&mut self.disks.staged);
        }
        if pending(self) {
            Err(waiting())
        } else {
            Ok(())
        }
    }

    fn protects_disk_for_settlement(command: &HostCommand) -> bool {
        matches!(
            command,
            HostCommand::SetDiskReadOnly {
                read_only: true,
                ..
            } | HostCommand::Reset
                | HostCommand::ResetWarm
                | HostCommand::ResetPlayer(None)
                | HostCommand::Shutdown
        )
    }

    fn protect_disk_for_settlement(&mut self, drive: usize) {
        if drive >= FLOPPY_DRIVE_COUNT {
            return;
        }
        let physical = self.machine.floppy.drive(drive);
        if physical.disk_inserted {
            if !physical.write_protected {
                // End effective writing at this CCK. Keep the durable mount writable
                // until the original track has reached its original storage target.
                self.disks.settling_write_protection[drive] = true;
                self.machine.floppy.drive_mut(drive).write_protected = true;
            }
            self.machine.floppy.finish_floppy_recording(drive);
        }
    }

    pub(in crate::worker::machine) fn release_disk_settlement(&mut self, command: &HostCommand) {
        if !Self::protects_disk_for_settlement(command) {
            return;
        }
        let inhibited = std::mem::take(&mut self.disks.settling_write_protection);
        for (drive, inhibited) in inhibited.into_iter().enumerate() {
            if inhibited && self.machine.floppy.drive(drive).disk_inserted {
                self.machine.floppy.drive_mut(drive).write_protected = self.disks.managed[drive]
                    && (self.disks.read_only[drive] || !self.disks.write_access(drive));
            }
        }
    }
}
