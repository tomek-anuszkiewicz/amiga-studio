//! Deliver changed tracks at field and stop boundaries and settle dependent commands.

use super::{MachineOwner, PlayerDisks};
use crate::commands::{
    CompletedTrack, DiskWriteFinished, FrontendEvent, HostCommand, MountAccepted, MountRetired,
};
use crate::media::DiskBindingId;
use config::{floppy_geometry::nominal_turn_cck, FLOPPY_DRIVE_COUNT};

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
            // These messages form the suffix that has yet to reach the host queue.
            let mut first_unsent = None;
            self.ready.retain(|track| {
                if track.mount_id() != mount.id {
                    return true;
                }
                let sequence = track.sequence();
                first_unsent =
                    Some(first_unsent.map_or(sequence, |first: u64| first.min(sequence)));
                false
            });
            if let Some(sequence) = first_unsent {
                if let Some(pending) = self.outstanding.get_mut(&mount.id) {
                    if pending.first >= sequence {
                        self.outstanding.remove(&mount.id);
                    } else {
                        pending.last = sequence - 1;
                    }
                }
            }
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
    pub(in crate::worker::machine) fn collect_disk_writes(&mut self) {
        let disks = &mut self.disks;
        let sources = &self.sources;
        let association = &self.association;
        #[cfg(any(
            all(not(target_arch = "wasm32"), feature = "native-app-tests"),
            all(target_arch = "wasm32", feature = "browser-test-observation")
        ))]
        let capture = &mut self.floppy_frame_observation;
        self.machine.floppy.collect_changed_tracks(|changed| {
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            crate::host_runtime::observe_disk_recording_gates(&changed);
            #[cfg(any(
                all(not(target_arch = "wasm32"), feature = "native-app-tests"),
                all(target_arch = "wasm32", feature = "browser-test-observation")
            ))]
            if let Some(capture) = capture {
                capture.stage(&changed);
            }
            let drive = changed.drive;
            let locator = sources.disks[drive]
                .as_ref()
                .and_then(|disk| disk.locator.as_deref());
            let mount =
                disks.mount_for_write(drive, association.mounted[drive].as_deref(), locator);
            mount.sequence += 1;
            let clock_hz = changed.clock_hz;
            let mut event = CompletedTrack {
                mount_id: mount.id,
                binding: mount.binding,
                sequence: mount.sequence,
                drive,
                disk_id: mount.disk_id.clone(),
                name: mount.name.clone(),
                surface: changed.surface,
                clock_hz,
                turn_cck: nominal_turn_cck(clock_hz),
                bit_count: 0,
                packed_bits: Vec::new(),
                exceptional_positions: Vec::new(),
            };
            event.bit_count = changed
                .track
                .copy_recording_cells(&mut event.packed_bits, &mut event.exceptional_positions)
                .unwrap_or_else(|| {
                    config::fatal_emulation_error(format_args!(
                        "Changed floppy surface {} on DF{drive} has no recording cell grid",
                        changed.surface
                    ))
                });
            let outstanding = disks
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
            disks.ready.push(event);
        });
    }

    #[cfg(any(
        all(not(target_arch = "wasm32"), feature = "native-app-tests"),
        all(target_arch = "wasm32", feature = "browser-test-observation")
    ))]
    pub(in crate::worker::machine) fn has_floppy_recording_work(&self) -> bool {
        !self.disks.ready.is_empty() || !self.disks.outstanding.is_empty()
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
        } else if !self.machine.running
            && drive.is_none()
            && !matches!(command, HostCommand::SaveSnapshot | HostCommand::QuickSave)
        {
            self.machine.floppy.finish_floppy_recordings();
        }
        if !self.machine.running {
            self.collect_disk_writes();
        }
        let eligible = |index| self.machine.floppy.has_eligible_track_changes(index);
        let awaiting_collection = match drive {
            Some(index) if index < FLOPPY_DRIVE_COUNT => eligible(index),
            Some(_) => false,
            None => (0..FLOPPY_DRIVE_COUNT).any(eligible),
        };
        if pending(self) || awaiting_collection {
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
