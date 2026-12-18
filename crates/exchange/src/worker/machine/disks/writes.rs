//! Deliver magnetic closures at field and stop boundaries and settle dependent commands.

use super::{MachineOwner, PlayerDisks};
use crate::commands::{
    CompletedTrack, DiskWriteFinished, FrontendEvent, HostCommand, MountAccepted, MountRetired,
};
use crate::media::DiskBindingId;
use config::{floppy_geometry::nominal_turn_cck, FLOPPY_DRIVE_COUNT};
use machine_loop::floppy::MagneticRecordings;

#[derive(Debug)]
pub(super) struct OutstandingWrites {
    drive: usize,
    binding: Option<DiskBindingId>,
    first: u64,
    last: u64,
    completed: std::collections::BTreeMap<u64, DiskWriteFinished>,
}

#[derive(Debug)]
pub(super) struct WriteMount {
    id: u64,
    disk_id: String,
    name: String,
    sequence: u64,
    binding: Option<DiskBindingId>,
}

impl PlayerDisks {
    pub(super) fn invalidate_mount(&mut self, drive: usize) {
        if let Some(mount) = self.mounts[drive].take() {
            if let Some(binding) = mount.binding {
                self.lifecycle
                    .push(FrontendEvent::MountRetired(MountRetired {
                        mount_id: mount.id,
                        binding,
                    }));
            }
        }
    }

    pub(super) fn mount_for_write(
        &mut self,
        drive: usize,
        disk: Option<&str>,
        locator: Option<&str>,
    ) -> &mut WriteMount {
        self.mounts[drive].get_or_insert_with(|| {
            self.next_mount += 1;
            let stored = self.mounted[drive].as_ref();
            let disk_id = disk
                .or(locator)
                .or_else(|| stored.map(|binding| binding.name.as_str()))
                .unwrap_or("Unnamed disk")
                .to_owned();
            let name = stored.map_or_else(|| disk_id.clone(), |binding| binding.name.clone());
            let binding = stored.map(|stored| stored.id);
            let mount_id = self.next_mount;
            if let Some(binding) = binding {
                self.lifecycle
                    .push(FrontendEvent::MountAccepted(MountAccepted {
                        mount_id,
                        binding,
                        drive,
                        disk_id: disk_id.clone(),
                    }));
            }
            WriteMount {
                id: mount_id,
                disk_id,
                name,
                sequence: 0,
                binding,
            }
        })
    }
}

impl MachineOwner {
    pub(super) fn stage_disk_writes(&mut self) {
        let batch = self.machine.floppy.take_floppy_recordings();
        self.stage_recordings(batch);
    }

    fn stage_recordings(&mut self, batch: MagneticRecordings) {
        if batch.is_empty() {
            return;
        }
        #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
        crate::host_runtime::observe_disk_recording_gates(&batch);
        for snapshot in batch.into_snapshots() {
            #[cfg(any(
                all(not(target_arch = "wasm32"), feature = "native-app-tests"),
                all(target_arch = "wasm32", feature = "browser-test-observation")
            ))]
            if let Some(capture) = &mut self.floppy_frame_observation {
                capture.stage(&snapshot);
            }
            let drive = snapshot.drive();
            let locator = self.sources.disks[drive]
                .as_ref()
                .and_then(|disk| disk.locator.as_deref());
            let mount = self.disks.mount_for_write(
                drive,
                self.association.mounted[drive].as_deref(),
                locator,
            );
            mount.sequence += 1;
            let clock_hz = snapshot.clock_hz();
            let track = snapshot.track();
            let Some((packed_bits, exceptional_positions)) = track.recording_cells() else {
                config::fatal_emulation_error(format_args!(
                    "Changed floppy surface {} on DF{drive} has no recording cell grid",
                    snapshot.surface()
                ));
            };
            let event = CompletedTrack {
                mount_id: mount.id,
                binding: mount.binding,
                sequence: mount.sequence,
                drive,
                disk_id: mount.disk_id.clone(),
                name: mount.name.clone(),
                surface: snapshot.surface(),
                clock_hz,
                turn_cck: nominal_turn_cck(clock_hz),
                bit_count: config::floppy_geometry::UniformTrackGrid::new(clock_hz).bit_count(),
                packed_bits,
                exceptional_positions,
            };
            let outstanding = self
                .disks
                .outstanding
                .entry(event.mount_id())
                .or_insert_with(|| OutstandingWrites {
                    drive,
                    binding: event.binding(),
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

    #[cfg(any(
        all(not(target_arch = "wasm32"), feature = "native-app-tests"),
        all(target_arch = "wasm32", feature = "browser-test-observation")
    ))]
    pub(in crate::worker::machine) fn has_floppy_recording_work(&self) -> bool {
        !self.disks.staged.is_empty()
            || !self.disks.ready.is_empty()
            || !self.disks.outstanding.is_empty()
    }

    #[cfg(any(
        all(not(target_arch = "wasm32"), feature = "native-app-tests"),
        all(target_arch = "wasm32", feature = "browser-test-observation")
    ))]
    pub(in crate::worker::machine) fn observe_ready_floppy_frame_tracks(&mut self) {
        if let Some(capture) = &mut self.floppy_frame_observation {
            capture.released(&self.disks.ready);
        }
    }

    pub(crate) fn take_closed_tracks(&mut self) -> Vec<CompletedTrack> {
        std::mem::take(&mut self.disks.ready)
    }

    pub(crate) fn complete_disk_write(&mut self, outcome: DiskWriteFinished) {
        let id = outcome.mount_id;
        // A newly delivered stale event can finish before an older in-flight attempt.
        let Some(pending) = self.disks.outstanding.get_mut(&id) else {
            return;
        };
        if outcome.binding != pending.binding
            || outcome.drive != pending.drive
            || !(pending.first..=pending.last).contains(&outcome.sequence)
        {
            return;
        }
        pending.completed.entry(outcome.sequence).or_insert(outcome);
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
            .is_some_and(|mount| mount.id == outcome.mount_id && mount.binding == outcome.binding);
        if current {
            if let (Some(binding), Some(writable)) =
                (&mut self.disks.mounted[drive], outcome.writable)
            {
                binding.writable = writable;
                self.refresh_disk_protection();
            }
        }
        if let Err(failure) = outcome.result {
            if current {
                self.disks.write_failed[drive] = true;
            }
            self.report_storage_failure(failure);
            if !self.machine.running {
                self.collect_disk_writes();
            }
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
    ) -> Result<crate::commands::HostValue, String> {
        let mount = self
            .disks
            .mounts
            .get(drive)
            .ok_or("Invalid floppy drive index")?
            .as_ref();
        Ok(crate::commands::HostValue::DiskSettlement {
            mount_id: mount.map(|mount| mount.id),
            recordings: mount.map_or(0, |mount| mount.sequence),
            pending: self.disk_write_pending(drive) || self.machine.floppy.recording_pending(drive),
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
