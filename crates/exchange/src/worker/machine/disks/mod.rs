//! Manage mounted player media and its detached storage authorization.

use super::MachineOwner;
use crate::commands::{FrontendEvent, GameStartup, MediaPrepared};
use crate::machine_config::VideoStandard;
use crate::media::{DiskBinding, DiskBindingId, DiskSource, MachineSetup, PreparedDisk};
use crate::save_metadata::SaveAssociation;
use crate::shared::storage::PreparedMedia;
use config::FLOPPY_DRIVE_COUNT;
use machine_loop::A500Machine;
use save_state::machine;

#[cfg(not(target_arch = "wasm32"))]
mod library;
mod read_plan;
mod restore;
pub(super) use restore::RestoreDisks;
#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
#[path = "../../../../tests/support/test_player_drives.rs"]
mod test_player_drives;
#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
pub use test_player_drives::run_player_disk_scenario;
mod writes;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/support/recording_boundary_fixture.rs"]
mod recording_boundary_fixture;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/support/worker_drive_media.rs"]
mod worker_drive_media;

use crate::commands::CompletedTrack;
use std::collections::BTreeMap;
use writes::{OutstandingWrites, WriteMount};

type DriveArray<T> = [T; FLOPPY_DRIVE_COUNT];
type OpenDisk = (Option<PreparedDisk>, Option<DiskBinding>);

#[derive(Debug)]
pub(super) struct PlayerDisks {
    pub(super) read_only: DriveArray<bool>,
    pub(super) managed: DriveArray<bool>,
    pub(super) write_failed: DriveArray<bool>,
    settling_write_protection: DriveArray<bool>,
    mounted: DriveArray<Option<DiskBinding>>,
    authorized: Vec<(String, DiskSource)>,
    mounts: DriveArray<Option<WriteMount>>,
    next_mount: u64,
    outstanding: BTreeMap<u64, OutstandingWrites>,
    staged: Vec<CompletedTrack>,
    ready: Vec<CompletedTrack>,
    lifecycle: Vec<FrontendEvent>,
}

impl PlayerDisks {
    pub(super) fn new(machine: &A500Machine) -> Self {
        Self {
            read_only: machine
                .floppy
                .drives()
                .map(|drive| !drive.disk_inserted || drive.write_protected),
            managed: [false; FLOPPY_DRIVE_COUNT],
            write_failed: [false; FLOPPY_DRIVE_COUNT],
            settling_write_protection: [false; FLOPPY_DRIVE_COUNT],
            mounted: Default::default(),
            authorized: Vec::new(),
            mounts: Default::default(),
            next_mount: 0,
            outstanding: BTreeMap::new(),
            staged: Vec::new(),
            ready: Vec::new(),
            lifecycle: Vec::new(),
        }
    }

    fn authorize(&mut self, id: Option<&str>, source: Option<DiskSource>) {
        if let (Some(id), Some(source)) = (id, source) {
            if let Some((_, existing)) = self.authorized.iter_mut().find(|(key, _)| key == id) {
                *existing = source;
            } else {
                self.authorized.push((id.to_owned(), source));
            }
        }
    }

    fn authorized_file(&self, id: Option<&str>) -> Option<DiskSource> {
        self.authorized
            .iter()
            .find(|(key, _)| Some(key.as_str()) == id)
            .map(|(_, source)| *source)
    }

    pub(super) fn write_source(&self, drive: usize) -> bool {
        self.mounted[drive].is_some()
    }

    pub(super) fn write_access(&self, drive: usize) -> bool {
        self.mounted[drive]
            .as_ref()
            .is_some_and(|binding| binding.writable)
    }

    fn resolve(
        source: Option<DiskSource>,
        prepared: Option<PreparedDisk>,
        opened: Option<MediaPrepared>,
    ) -> Result<OpenDisk, String> {
        if let Some(source) = source {
            let opened = opened.ok_or("The host did not prepare this disk")?;
            if opened
                .binding
                .as_ref()
                .is_none_or(|binding| binding.source != source)
            {
                return Err("The disk source reply does not match the request".into());
            }
            return resolve_opened(opened);
        }
        Ok((prepared, None))
    }
}

fn resolve_opened(opened: MediaPrepared) -> Result<OpenDisk, String> {
    let disk = opened.disk.ok_or("The host did not prepare any tracks")?;
    Ok((Some(disk), opened.binding))
}

impl MachineOwner {
    fn refresh_disk_protection(&mut self) {
        for index in 0..FLOPPY_DRIVE_COUNT {
            let physical = self.machine.floppy.drive(index);
            if physical.disk_inserted && self.disks.managed[index] {
                let protected = self.disks.settling_write_protection[index]
                    || self.disks.read_only[index]
                    || !self.disks.write_access(index);
                // A mutable drive edit closes an open recording.
                if physical.write_protected != protected {
                    self.machine.floppy.drive_mut(index).write_protected = protected;
                }
            }
        }
    }

    fn check_disk_drive(&self, drive: usize) -> Result<(), String> {
        if drive < FLOPPY_DRIVE_COUNT {
            Ok(())
        } else {
            Err("Invalid drive number".into())
        }
    }

    pub(super) fn video_standard(&self) -> VideoStandard {
        VideoStandard::from_core(self.machine.config.video_standard())
    }

    pub(in crate::worker) fn set_startup_bindings(
        &mut self,
        bindings: DriveArray<Option<DiskBinding>>,
    ) -> Result<(), String> {
        for (drive, binding) in bindings.iter().enumerate() {
            if binding.is_some() && !self.machine.floppy.drive(drive).disk_inserted {
                return Err(format!("Storage binding has no mounted disk in DF{drive}"));
            }
            check_unique_mount(
                drive,
                binding.as_ref(),
                bindings.each_ref().map(Option::as_ref),
            )?;
            if binding.is_some() {
                self.disks.managed[drive] = true;
            }
        }
        self.install_disk_bindings(bindings);
        Ok(())
    }

    pub(super) fn start_disk_bindings(&mut self, bindings: DriveArray<Option<DiskBinding>>) {
        self.disks.authorized.clear();
        self.install_disk_bindings(bindings);
    }

    pub(super) fn install_disk_bindings(&mut self, bindings: DriveArray<Option<DiskBinding>>) {
        for (drive, binding) in bindings.into_iter().enumerate() {
            self.disks.invalidate_mount(drive);
            self.set_disk_binding(drive, binding);
        }
        self.disks.write_failed.fill(false);
        self.refresh_disk_protection();
    }

    fn set_disk_binding(&mut self, drive: usize, binding: Option<DiskBinding>) {
        let disk_id = self.association.mounted[drive].as_deref();
        self.disks
            .authorize(disk_id, binding.as_ref().map(|binding| binding.source));
        self.disks.mounted[drive] = binding;
        if self.disks.mounted[drive].is_some() {
            let locator = self.sources.disks[drive]
                .as_ref()
                .and_then(|disk| disk.locator.as_deref());
            self.disks.mount_for_write(drive, disk_id, locator);
        }
    }

    pub(in crate::worker) fn warn_about_disk_clock(&mut self, drive: usize, mismatch: bool) {
        if mismatch {
            let (prepared, receiving) = match self.video_standard() {
                VideoStandard::Pal => ("NTSC", "PAL"),
                VideoStandard::Ntsc => ("PAL", "NTSC"),
            };
            self.disks.lifecycle.push(FrontendEvent::MediaClockWarning {
                drive,
                message: format!(
                    "This disk has tracks prepared for {prepared}. The machine uses {receiving}. Disk access may behave differently."
                ),
            });
        }
    }

    pub(in crate::worker) fn warn_about_disk_clocks(&mut self, mismatches: DriveArray<bool>) {
        for (drive, mismatch) in mismatches.into_iter().enumerate() {
            self.warn_about_disk_clock(drive, mismatch);
        }
    }

    pub(crate) fn take_disk_lifecycle(&mut self) -> Vec<FrontendEvent> {
        let events = std::mem::take(&mut self.disks.lifecycle);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(log) = &self.floppy_log {
            for event in &events {
                if let FrontendEvent::MediaClockWarning { drive, message } = event {
                    let _ = log.try_send(crate::commands::FloppyLogEntry::ClockWarning {
                        drive: *drive,
                        message: message.clone(),
                    });
                }
            }
        }
        events
    }

    pub(crate) fn has_disk_binding(&self, id: DiskBindingId) -> bool {
        self.disks
            .mounted
            .iter()
            .flatten()
            .any(|binding| binding.id == id)
    }

    pub(super) fn resolve_launch_media(
        &self,
        setup: &mut MachineSetup,
        association: &SaveAssociation,
        disk_names: &mut DriveArray<Option<String>>,
        disk_files: DriveArray<Option<DiskSource>>,
        opened: &mut PreparedMedia,
    ) -> Result<DriveArray<Option<DiskBinding>>, String> {
        let mut bindings = DriveArray::<Option<DiskBinding>>::default();
        for (drive, file) in disk_files.into_iter().enumerate() {
            let name = &mut disk_names[drive];
            let (mut disk, binding) =
                PlayerDisks::resolve(file, setup.disks[drive].take(), opened.drives[drive].take())
                    .map_err(|error| {
                        let name = name.as_deref().unwrap_or("ADF");
                        format!("Startup disk {name} for DF{drive} is unavailable: {error}")
                    })?;
            check_unique_mount(
                drive,
                binding.as_ref(),
                bindings.each_ref().map(Option::as_ref),
            )?;
            if let Some(disk) = &mut disk {
                disk.name = if association.game_id.is_some() {
                    association.mounted[drive].clone()
                } else {
                    disk.name.take().or_else(|| name.clone())
                };
                *name = disk.name.clone();
            }
            setup.disks[drive] = disk;
            bindings[drive] = binding;
        }
        Ok(bindings)
    }

    fn same_mounted_disk(
        &self,
        drive: usize,
        id: Option<&str>,
        source: Option<DiskSource>,
    ) -> bool {
        id.is_some()
            && self.association.mounted[drive].as_deref() == id
            && self.machine.floppy.drive(drive).disk_inserted
            && source.is_none_or(|source| {
                self.disks.mounted[drive]
                    .as_ref()
                    .is_some_and(|known| known.source == source)
            })
    }

    pub(super) fn mount_player_disk(
        &mut self,
        drive: usize,
        prepared: Option<PreparedDisk>,
        disk_id: Option<String>,
        name: Option<String>,
        source: Option<DiskSource>,
        read_only: bool,
        opened: Option<MediaPrepared>,
    ) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        if self.same_mounted_disk(drive, disk_id.as_deref(), source) {
            return Ok(());
        }
        if disk_id.is_none()
            && prepared.is_none()
            && source.is_none()
            && !self.machine.floppy.drive(drive).disk_inserted
        {
            return Ok(());
        }
        let label = name.clone().or_else(|| disk_id.clone());
        self.eject_for_replacement(drive)
            .map_err(|error| mount_rejection(drive, label.as_deref(), error))?;
        let source = source.or_else(|| self.disks.authorized_file(disk_id.as_deref()));
        if disk_id.is_none() && prepared.is_none() && source.is_none() {
            return Ok(());
        }
        PlayerDisks::resolve(source, prepared, opened)
            .and_then(|(disk, binding)| {
                self.mount_disk_source(drive, disk_id, name, read_only, disk, binding)
            })
            .map_err(|error| mount_rejection(drive, label.as_deref(), error))
    }

    fn mount_disk_source(
        &mut self,
        drive: usize,
        disk_id: Option<String>,
        name: Option<String>,
        read_only: bool,
        prepared: Option<PreparedDisk>,
        binding: Option<DiskBinding>,
    ) -> Result<(), String> {
        if disk_id.is_some() && prepared.is_none() {
            return Err("The disk source is unavailable. Return to setup.".into());
        }
        check_unique_mount(
            drive,
            binding.as_ref(),
            self.disks.mounted.each_ref().map(Option::as_ref),
        )?;
        let mismatch = prepared
            .as_ref()
            .is_some_and(|disk| disk.uses_different_clock(self.video_standard()));
        let disk = prepared
            .map(|mut disk| {
                disk.name = if self.association.game_id.is_some() {
                    disk_id.clone()
                } else {
                    disk.name.or(name)
                };
                disk.into_core()
            })
            .transpose()?;
        machine::mount_prepared(&mut self.machine, &mut self.sources, drive, disk)?;
        self.disks.managed[drive] = true;
        self.disks.read_only[drive] = read_only;
        self.association.mounted[drive] = disk_id;
        self.set_disk_binding(drive, binding);
        self.refresh_disk_protection();
        self.warn_about_disk_clock(drive, mismatch);
        Ok(())
    }

    fn eject_for_replacement(&mut self, drive: usize) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        if self.machine.floppy.drive(drive).disk_inserted {
            self.machine.floppy.finish_floppy_recording(drive);
            if self.machine.running {
                self.stage_disk_writes();
            } else {
                self.collect_disk_writes();
            }
            self.disks.invalidate_mount(drive);
            machine::mount_prepared(&mut self.machine, &mut self.sources, drive, None)?;
        } else if !self.machine.floppy.drive(drive).connected {
            return Err(format!("DF{drive} is disconnected in this session"));
        }
        self.disks.mounted[drive] = None;
        self.disks.write_failed[drive] = false;
        self.disks.managed[drive] = true;
        self.disks.read_only[drive] = true;
        self.association.mounted[drive] = None;
        Ok(())
    }

    pub(super) fn set_disk_read_only(
        &mut self,
        drive: usize,
        read_only: bool,
        opened: Option<MediaPrepared>,
    ) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        let physical = self.machine.floppy.drive(drive);
        if !physical.connected || !physical.disk_inserted {
            return Err(format!("DF{drive} has no mounted disk"));
        }
        let was_write_protected = physical.write_protected;
        if !read_only && !was_write_protected && !self.disks.read_only[drive] {
            return Ok(());
        }
        if let Some(current) = &self.disks.mounted[drive] {
            let revised = opened
                .and_then(|opened| opened.binding)
                .ok_or_else(|| format!("The host did not refresh access for DF{drive}"))?;
            if !current.same_file(&revised) {
                return Err(format!(
                    "The original file for DF{drive} was replaced. Eject and reinsert the disk."
                ));
            }
            #[cfg(target_arch = "wasm32")]
            if !read_only && !revised.writable {
                return Err(format!("The ADF in DF{drive} does not allow writing"));
            }
            self.disks.invalidate_mount(drive);
            self.set_disk_binding(drive, Some(revised));
        } else if !read_only {
            return Err(format!("DF{drive} has no writable ADF file"));
        }
        self.disks.read_only[drive] = read_only;
        self.refresh_disk_protection();
        let mut physical = self.machine.floppy.drive_mut(drive);
        if was_write_protected && !physical.write_protected {
            physical.signal_disk_change();
        }
        Ok(())
    }

    pub(super) fn release_disk_bindings(&mut self) {
        for drive in 0..FLOPPY_DRIVE_COUNT {
            self.disks.invalidate_mount(drive);
        }
        self.disks.mounted.fill_with(|| None);
        self.refresh_disk_protection();
    }

    pub(super) fn restore_startup_disks(
        &mut self,
        startup: GameStartup,
        opened: &mut PreparedMedia,
    ) -> Result<(), String> {
        if self.association.game_id.as_ref() != Some(&startup.game_id) {
            return Err("Startup disks belong to a different game".into());
        }
        let mut unchanged = [false; FLOPPY_DRIVE_COUNT];
        let mut clock_mismatches = [false; FLOPPY_DRIVE_COUNT];
        let mut prepared: DriveArray<(Option<machine::PreparedDisk>, Option<DiskBinding>)> =
            Default::default();
        let mut ids = DriveArray::<Option<String>>::default();
        for (drive, (disk, file)) in startup
            .disks
            .into_iter()
            .zip(startup.disk_files)
            .enumerate()
        {
            let id = disk.as_ref().map(|disk| disk.id.as_str());
            let physical = self.machine.floppy.drive(drive);
            unchanged[drive] = self.same_mounted_disk(drive, id, file)
                || (disk.is_none() && !physical.disk_inserted);
            ids[drive] = id.map(str::to_owned);
            let Some(disk) = disk.filter(|_| !unchanged[drive]) else {
                continue;
            };
            let label = disk.name.as_deref().unwrap_or(&disk.id);
            if !physical.connected {
                return Err(format!("Cannot mount startup disk {label} because DF{drive} is disconnected in this session"));
            }
            let source = file.or_else(|| self.disks.authorized_file(Some(&disk.id)));
            let (disk, binding) =
                PlayerDisks::resolve(source, disk.prepared, opened.drives[drive].take()).map_err(
                    |error| format!("Startup disk {label} for DF{drive} is unavailable: {error}"),
                )?;
            let mut disk =
                disk.ok_or_else(|| format!("Startup disk {label} for DF{drive} is unavailable"))?;
            disk.name = ids[drive].clone();
            clock_mismatches[drive] = disk.uses_different_clock(self.video_standard());
            let disk = disk
                .into_core()
                .map_err(|error| format!("Startup disk {label} for DF{drive}: {error}"))?;
            prepared[drive] = (Some(disk), binding);
        }
        let final_bindings = std::array::from_fn(|drive| {
            if unchanged[drive] {
                self.disks.mounted[drive].as_ref()
            } else {
                prepared[drive].1.as_ref()
            }
        });
        for (drive, (_, binding)) in prepared.iter().enumerate() {
            check_unique_mount(drive, binding.as_ref(), final_bindings)?;
        }
        self.association.mounted = ids;
        for (drive, (disk, binding)) in prepared.into_iter().enumerate() {
            if unchanged[drive] {
                continue;
            }
            machine::mount_prepared(&mut self.machine, &mut self.sources, drive, disk)?;
            self.disks.invalidate_mount(drive);
            self.set_disk_binding(drive, binding);
            self.disks.write_failed[drive] = false;
            self.disks.managed[drive] = true;
            self.disks.read_only[drive] = startup.read_only[drive];
        }
        self.refresh_disk_protection();
        self.warn_about_disk_clocks(clock_mismatches);
        Ok(())
    }
}

fn mount_rejection(drive: usize, name: Option<&str>, error: String) -> String {
    match name {
        Some(name) => format!("Could not open DF{drive} ({name}): {error}"),
        None => format!("Could not open DF{drive}: {error}"),
    }
}

fn check_unique_mount(
    drive: usize,
    binding: Option<&DiskBinding>,
    peers: DriveArray<Option<&DiskBinding>>,
) -> Result<(), String> {
    let Some(binding) = binding else {
        return Ok(());
    };
    if let Some((other, _)) = peers
        .into_iter()
        .enumerate()
        .find(|(other, peer)| *other != drive && peer.is_some_and(|peer| peer.same_file(binding)))
    {
        return Err(format!(
            "DF{drive} cannot mount {} because DF{other} already uses the same disk",
            binding.name
        ));
    }
    Ok(())
}
