//! Manage mounted player media, source access, and write protection.

use super::MachineOwner;
use crate::commands::{DiskFile, GameStartup};
use crate::media::MachineSetup;
use crate::save_metadata::SaveAssociation;
use crate::shared::storage::{BoundAdf, OpenedAdf, PreparedMedia};
use config::FLOPPY_DRIVE_COUNT;
use floppy_image::validate_adf;
use floppy_image::DiskImageFormats;
use machine_loop::A500Machine;
use save_state::machine;
use save_state::SourceImage;

mod read_plan;
pub(super) use read_plan::read_adf;
#[cfg(not(target_arch = "wasm32"))]
mod library;
mod restore;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/support/test_player_drives.rs"]
mod test_player_drives;
mod writes;
use crate::shared::storage::{ClosedTrack, WriteMount};
use std::collections::BTreeMap;
use writes::OutstandingWrites;

type DriveArray<T> = [T; FLOPPY_DRIVE_COUNT];

#[derive(Debug)]
pub(super) struct PlayerDisks {
    pub(super) read_only: DriveArray<bool>,
    pub(super) managed: DriveArray<bool>,
    pub(super) write_failed: DriveArray<bool>,
    settling_write_protection: DriveArray<bool>,
    mounted: DriveArray<Option<BoundAdf>>,
    // Keep the grid used to prepare the mounted tracks when a file is reopened.
    mounted_formats: DiskImageFormats,
    authorized: Vec<(String, BoundAdf)>,
    mounts: DriveArray<Option<WriteMount>>,
    next_mount: u64,
    outstanding: BTreeMap<u64, OutstandingWrites>,
    staged: Vec<ClosedTrack>,
    ready: Vec<ClosedTrack>,
}

type OpenDisk = (Option<SourceImage>, Option<BoundAdf>);

fn source_locator(
    game_id: Option<&str>,
    disk_id: Option<&str>,
    name: Option<String>,
    file: Option<&DiskFile>,
) -> Result<Option<String>, String> {
    if game_id.is_some() {
        return Ok(disk_id.map(str::to_owned));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(file) = file {
        return file
            .locator()
            .map(|path| Some(path.to_owned()))
            .ok_or_else(|| "The ADF path cannot be represented in a save file".into());
    }
    #[cfg(target_arch = "wasm32")]
    let _ = file;
    Ok(name)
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
            mounted_formats: Default::default(),
            authorized: Vec::new(),
            mounts: Default::default(),
            next_mount: 0,
            outstanding: BTreeMap::new(),
            staged: Vec::new(),
            ready: Vec::new(),
        }
    }

    fn authorize(&mut self, id: Option<&str>, file: Option<&BoundAdf>) {
        if let (Some(id), Some(file)) = (id, file) {
            if let Some((_, existing)) = self.authorized.iter_mut().find(|(key, _)| key == id) {
                *existing = file.authorization_copy();
            } else {
                self.authorized
                    .push((id.to_owned(), file.authorization_copy()));
            }
        }
    }

    fn authorized(&self, id: Option<&str>) -> Option<&BoundAdf> {
        self.authorized
            .iter()
            .find(|(key, _)| Some(key.as_str()) == id)
            .map(|(_, file)| file)
    }

    fn authorized_file(&self, id: Option<&str>) -> Option<&DiskFile> {
        self.authorized(id).map(|file| &file.file)
    }

    pub(super) fn write_source(&self, drive: usize) -> bool {
        self.mounted[drive].is_some()
    }

    pub(super) fn write_access(&self, drive: usize) -> bool {
        self.mounted[drive]
            .as_ref()
            .is_some_and(|file| file.writable)
    }

    fn resolve(
        file: Option<&DiskFile>,
        bytes: Option<Vec<u8>>,
        name: Option<String>,
        opened: Option<OpenedAdf>,
    ) -> Result<OpenDisk, String> {
        if file.is_some() {
            let opened = opened.ok_or("The host did not prepare this disk")?;
            return Ok((
                Some(SourceImage {
                    name,
                    bytes: opened.bytes,
                }),
                Some(opened.binding),
            ));
        }
        Ok((bytes.map(|bytes| SourceImage { name, bytes }), None))
    }
}

impl MachineOwner {
    fn refresh_disk_protection(&mut self) {
        for index in 0..FLOPPY_DRIVE_COUNT {
            if self.machine.floppy.drive(index).disk_inserted && self.disks.managed[index] {
                self.machine.floppy.drive_mut(index).write_protected =
                    self.disks.settling_write_protection[index]
                        || self.disks.read_only[index]
                        || !self.disks.write_access(index);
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

    pub(super) fn start_disk_bindings(
        &mut self,
        bindings: DriveArray<Option<BoundAdf>>,
        formats: DiskImageFormats,
    ) {
        self.disks.authorized.clear();
        self.install_disk_bindings(bindings, formats);
    }

    pub(super) fn install_disk_bindings(
        &mut self,
        bindings: DriveArray<Option<BoundAdf>>,
        formats: DiskImageFormats,
    ) {
        for (id, binding) in self.association.mounted.iter().zip(&bindings) {
            self.disks.authorize(id.as_deref(), binding.as_ref());
        }
        for drive in 0..FLOPPY_DRIVE_COUNT {
            self.disks.invalidate_mount(drive);
        }
        self.disks.mounted = bindings;
        self.disks.write_failed.fill(false);
        self.disks.mounted_formats = formats;
        self.refresh_disk_protection();
    }

    pub(super) fn resolve_launch_media(
        &self,
        setup: &mut MachineSetup,
        association: &SaveAssociation,
        disk_names: &mut DriveArray<Option<String>>,
        disk_files: &DriveArray<Option<DiskFile>>,
        opened: &mut PreparedMedia,
    ) -> Result<DriveArray<Option<BoundAdf>>, String> {
        let mut bindings = DriveArray::<Option<BoundAdf>>::default();
        for (index, file) in disk_files.iter().enumerate() {
            let name = disk_names[index].clone();
            if let Some(file) = file {
                let (source, binding) =
                    PlayerDisks::resolve(Some(file), None, None, opened.drives[index].take())
                        .map_err(|error| {
                            if association.game_id.is_some() {
                                let name = name.as_deref().unwrap_or("ADF");
                                format!("Startup disk {name} for DF{index} is unavailable: {error}")
                            } else {
                                format!("Could not open DF{index}: {error}")
                            }
                        })?;
                setup.disks[index] = source.map(|source| source.bytes);
                check_unique_mount(
                    index,
                    binding.as_ref(),
                    bindings.each_ref().map(Option::as_ref),
                )?;
                bindings[index] = binding;
            }
            disk_names[index] = source_locator(
                association.game_id.as_deref(),
                association.mounted[index].as_deref(),
                name,
                file.as_ref(),
            )?;
        }
        Ok(bindings)
    }

    fn same_mounted_disk(&self, drive: usize, id: Option<&str>, file: Option<&DiskFile>) -> bool {
        id.is_some()
            && self.association.mounted[drive].as_deref() == id
            && self.machine.floppy.drive(drive).disk_inserted
            && file.is_none_or(|file| {
                self.disks.mounted[drive]
                    .as_ref()
                    .is_some_and(|known| known.file == *file)
            })
    }

    pub(super) fn mount_player_disk(
        &mut self,
        drive: usize,
        bytes: Option<Vec<u8>>,
        disk_id: Option<String>,
        name: Option<String>,
        file: Option<DiskFile>,
        read_only: bool,
        opened: Option<OpenedAdf>,
    ) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        if self.same_mounted_disk(drive, disk_id.as_deref(), file.as_ref()) {
            return Ok(());
        }
        if disk_id.is_none()
            && bytes.is_none()
            && file.is_none()
            && !self.machine.floppy.drive(drive).disk_inserted
        {
            return Ok(());
        }
        let label = name.as_deref().or(disk_id.as_deref());
        self.eject_for_replacement(drive)
            .map_err(|error| mount_rejection(drive, label, error))?;
        let file = file.or_else(|| self.disks.authorized_file(disk_id.as_deref()).cloned());
        if disk_id.is_none() && bytes.is_none() && file.is_none() {
            return Ok(());
        }
        let label = label.map(str::to_owned);
        self.mount_disk_source(drive, bytes, disk_id, name, file, read_only, opened)
            .map_err(|error| mount_rejection(drive, label.as_deref(), error))
    }

    fn mount_disk_source(
        &mut self,
        drive: usize,
        bytes: Option<Vec<u8>>,
        disk_id: Option<String>,
        name: Option<String>,
        file: Option<DiskFile>,
        read_only: bool,
        opened: Option<OpenedAdf>,
    ) -> Result<(), String> {
        let file = file.as_ref();
        let locator = source_locator(
            self.association.game_id.as_deref(),
            disk_id.as_deref(),
            name,
            file,
        )?;
        let (source, binding) = PlayerDisks::resolve(file, bytes, locator, opened)?;
        if disk_id.is_some() && source.is_none() {
            return Err("The disk source is unavailable. Return to setup.".into());
        }
        check_unique_mount(
            drive,
            binding.as_ref(),
            self.disks.mounted.each_ref().map(Option::as_ref),
        )?;
        let disk = source.map(machine::prepare_disk).transpose()?;
        self.disks.mounted_formats[drive] =
            machine::mount_prepared(&mut self.machine, &mut self.sources, drive, disk)?;
        self.disks.authorize(disk_id.as_deref(), binding.as_ref());
        self.disks.mounted[drive] = binding;
        self.disks.managed[drive] = true;
        self.disks.read_only[drive] = read_only;
        self.association.mounted[drive] = disk_id;
        self.refresh_disk_protection();
        Ok(())
    }

    pub(super) fn eject_for_replacement(&mut self, drive: usize) -> Result<(), String> {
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
        self.disks.mounted_formats[drive] = None;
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
        opened: Option<OpenedAdf>,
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
        if read_only || was_write_protected {
            self.change_disk_write_access(drive, !read_only, opened)?;
        }
        self.disks.invalidate_mount(drive);
        self.disks.read_only[drive] = read_only;
        self.refresh_disk_protection();
        let mut physical = self.machine.floppy.drive_mut(drive);
        if was_write_protected && !physical.write_protected {
            physical.signal_disk_change();
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn change_disk_write_access(
        &mut self,
        drive: usize,
        writable: bool,
        opened: Option<OpenedAdf>,
    ) -> Result<(), String> {
        let binding = self.disks.mounted[drive].as_mut();
        if writable {
            let binding = binding.ok_or_else(|| format!("DF{drive} has no writable ADF file"))?;
            let error = |cause| {
                format!(
                    "Could not enable writes on DF{drive} ({}): {cause}",
                    binding.name()
                )
            };
            let reopened =
                opened.ok_or_else(|| error("The host did not prepare this disk".to_owned()))?;
            validate_adf(&reopened.bytes).map_err(error)?;
            *binding = reopened.binding;
        } else if let Some(binding) = binding {
            binding.disable_write();
        }
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    fn change_disk_write_access(
        &mut self,
        drive: usize,
        writable: bool,
        opened: Option<OpenedAdf>,
    ) -> Result<(), String> {
        if !writable {
            if let Some(binding) = &mut self.disks.mounted[drive] {
                binding.release_write();
            }
            return Ok(());
        }
        let binding = self.disks.mounted[drive]
            .as_ref()
            .ok_or_else(|| format!("DF{drive} has no writable ADF file"))?;
        let error = |error| format!("Could not open DF{drive} ({}): {error}", binding.name());
        let reopened =
            opened.ok_or_else(|| error("The browser did not prepare this disk".into()))?;
        validate_adf(&reopened.bytes).map_err(error)?;
        if !binding.same_file(&reopened.binding) {
            return Err(format!(
                "The original file for DF{drive} was replaced. Eject and reinsert the disk."
            ));
        }
        if !reopened.binding.writable {
            return Err(format!("The ADF in DF{drive} does not allow writing"));
        }
        self.disks.mounted[drive] = Some(reopened.binding);
        Ok(())
    }

    pub(super) fn release_disk_bindings(&mut self) {
        for drive in 0..FLOPPY_DRIVE_COUNT {
            self.disks.invalidate_mount(drive);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.disks.mounted.fill_with(|| None);
        #[cfg(target_arch = "wasm32")]
        for binding in self.disks.mounted.iter_mut().flatten() {
            binding.release_write();
        }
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
        let ids = startup
            .disks
            .each_ref()
            .map(|disk| disk.as_ref().map(|disk| disk.id.as_str()));
        let mut unchanged = [false; FLOPPY_DRIVE_COUNT];
        let mut prepared: DriveArray<(Option<machine::PreparedDisk>, Option<BoundAdf>)> =
            Default::default();
        for (drive, (disk, file)) in startup.disks.iter().zip(&startup.disk_files).enumerate() {
            let physical = self.machine.floppy.drive(drive);
            unchanged[drive] = self.same_mounted_disk(drive, ids[drive], file.as_ref())
                || (disk.is_none() && !physical.disk_inserted);
            let Some(disk) = disk else { continue };
            if unchanged[drive] {
                continue;
            }
            let label = disk.name.as_deref().unwrap_or(&disk.id);
            if !physical.connected {
                return Err(format!(
                    "Cannot mount startup disk {label} because DF{drive} is disconnected in this session"
                ));
            }
            let file = file
                .as_ref()
                .or_else(|| self.disks.authorized_file(Some(&disk.id)));
            let (source, binding) = PlayerDisks::resolve(
                file,
                disk.bytes.clone(),
                Some(disk.id.clone()),
                opened.drives[drive].take(),
            )
            .map_err(|error| {
                format!("Startup disk {label} for DF{drive} is unavailable: {error}")
            })?;
            let source = source
                .ok_or_else(|| format!("Startup disk {label} for DF{drive} is unavailable"))?;
            let disk = machine::prepare_disk(source)
                .map_err(|error| format!("Startup disk {label} for DF{drive}: {error}"))?;
            prepared[drive] = (Some(disk), binding);
        }
        // Check the final drive set, including mounts that Reset keeps as they are.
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
        for (drive, (disk, binding)) in prepared.into_iter().enumerate() {
            if unchanged[drive] {
                continue;
            }
            self.disks.mounted_formats[drive] =
                machine::mount_prepared(&mut self.machine, &mut self.sources, drive, disk)?;
            self.disks.invalidate_mount(drive);
            self.disks.authorize(ids[drive], binding.as_ref());
            self.disks.mounted[drive] = binding;
            self.disks.write_failed[drive] = false;
            self.disks.managed[drive] = true;
            self.disks.read_only[drive] = startup.read_only[drive];
        }
        self.association.mounted = startup.disks.map(|disk| disk.map(|disk| disk.id));
        self.refresh_disk_protection();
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
    binding: Option<&BoundAdf>,
    peers: DriveArray<Option<&BoundAdf>>,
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
            binding.name()
        ));
    }
    Ok(())
}
