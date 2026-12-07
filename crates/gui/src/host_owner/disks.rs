//! Manage mounted player media, source access, and write protection.

use super::MachineOwner;
use crate::host_commands::{DiskFile, GameStartup};
use crate::host_media::{BoundAdf, DiskReads};
use config::FLOPPY_DRIVE_COUNT;
use machine_loop::A500Machine;
use save_state::disk_image::{validate_adf, DiskImageFormats};
use save_state::launch;
use save_state::{SaveAssociation, SourceImage};

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod library;
mod restore;
mod writes;
pub use restore::{select_manual_disks, DiskChoice};
use writes::PendingWrite;

type DriveArray<T> = [T; FLOPPY_DRIVE_COUNT];

#[derive(Debug)]
pub(super) struct PlayerDisks {
    pub(super) read_only: DriveArray<bool>,
    pub(super) managed: DriveArray<bool>,
    pub(super) write_failed: DriveArray<bool>,
    mounted: DriveArray<Option<BoundAdf>>,
    // Keep the grid used to prepare the mounted tracks when a file is reopened.
    mounted_formats: DiskImageFormats,
    authorized: Vec<(String, BoundAdf)>,
    reads: DiskReads,
    pending: DriveArray<Option<PendingWrite>>,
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
    if let Some(DiskFile::Native(path)) = file {
        let path = std::path::absolute(path).map_err(|error| error.to_string())?;
        return path
            .to_str()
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
            mounted: Default::default(),
            mounted_formats: Default::default(),
            authorized: Vec::new(),
            reads: DiskReads::default(),
            pending: Default::default(),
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

    fn duplicate(&self, drive: usize, file: &BoundAdf) -> Option<usize> {
        self.mounted
            .iter()
            .enumerate()
            .find_map(|(other, mounted)| {
                (other != drive
                    && mounted
                        .as_ref()
                        .is_some_and(|mounted| file.same_file(mounted)))
                .then_some(other)
            })
    }

    pub(super) fn write_source(&self, drive: usize) -> bool {
        self.mounted[drive].is_some()
    }

    pub(super) fn write_access(&self, drive: usize) -> bool {
        self.mounted[drive]
            .as_ref()
            .is_some_and(|file| file.writable)
    }

    pub(super) fn write_conflict(&self, drive: usize) -> bool {
        !self.read_only[drive]
            && self.mounted[drive]
                .as_ref()
                .is_some_and(|file| self.duplicate(drive, file).is_some())
    }

    fn resolve(
        &self,
        file: Option<&DiskFile>,
        bytes: Option<Vec<u8>>,
        name: Option<String>,
        read_only: bool,
        retain_mounted: bool,
    ) -> Result<OpenDisk, String> {
        if let Some(file) = file {
            #[cfg(not(target_arch = "wasm32"))]
            let opened = if retain_mounted {
                self.reads
                    .open_retaining(file, !read_only, self.mounted.iter().flatten())?
            } else {
                self.reads.open(file, !read_only)?
            };
            #[cfg(target_arch = "wasm32")]
            let opened = {
                let _ = retain_mounted;
                self.reads.open(file, !read_only)?
            };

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
            if self.disks.managed[index] && self.machine.floppy.drive(index).disk_inserted {
                self.machine.floppy.drive_mut(index).write_protected = self.disks.read_only[index]
                    || !self.disks.write_access(index)
                    || self.disks.write_conflict(index);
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
        self.disks.mounted = bindings;
        self.disks.write_failed.fill(false);
        self.disks.mounted_formats = formats;
        self.refresh_disk_protection();
    }

    pub(super) fn resolve_launch_media(
        &self,
        setup: &mut launch::MachineSetup,
        association: &SaveAssociation,
        disk_names: &mut DriveArray<Option<String>>,
        disk_files: &DriveArray<Option<DiskFile>>,
        read_only: DriveArray<bool>,
    ) -> Result<DriveArray<Option<BoundAdf>>, String> {
        let mut bindings = DriveArray::<Option<BoundAdf>>::default();
        for (index, file) in disk_files.iter().enumerate() {
            let name = disk_names[index].clone();
            if let Some(file) = file {
                let (source, binding) = self
                    .disks
                    .resolve(Some(file), None, None, read_only[index], true)
                    .map_err(|error| {
                        if association.game_id.is_some() {
                            let name = name.as_deref().unwrap_or("ADF");
                            format!("Startup disk {name} for DF{index} is unavailable: {error}")
                        } else {
                            format!("Could not open DF{index}: {error}")
                        }
                    })?;
                setup.disks[index] = source.map(|source| source.bytes);
                check_prepared_writer(index, binding.as_ref(), &bindings)?;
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
        self.mount_disk_source(drive, bytes, disk_id, name, file, read_only)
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
    ) -> Result<(), String> {
        let file = file.as_ref();
        let locator = source_locator(
            self.association.game_id.as_deref(),
            disk_id.as_deref(),
            name,
            file,
        )?;
        let (source, binding) = self.disks.resolve(file, bytes, locator, read_only, false)?;
        if disk_id.is_some() && source.is_none() {
            return Err("The disk source is unavailable. Return to setup.".into());
        }
        if let Some(binding) = &binding {
            if let Some(other) = self.disks.duplicate(drive, binding) {
                if binding.writable || self.disks.write_access(other) {
                    return Err(format!(
                        "DF{other} also uses this ADF and one mount requests writing"
                    ));
                }
            }
        }
        let disk = source.map(launch::prepare_disk).transpose()?;
        self.disks.mounted_formats[drive] =
            launch::mount_prepared(&mut self.machine, &mut self.sources, drive, disk)?;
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
            launch::mount_prepared(&mut self.machine, &mut self.sources, drive, None)?;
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
    ) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        let physical = self.machine.floppy.drive(drive);
        if !physical.connected || !physical.disk_inserted {
            return Err(format!("DF{drive} has no mounted disk"));
        }
        let was_write_protected = physical.write_protected;
        if read_only {
            if let Some(binding) = &mut self.disks.mounted[drive] {
                binding.release_write();
            }
        } else if was_write_protected {
            let binding = self.disks.mounted[drive]
                .as_ref()
                .ok_or_else(|| format!("DF{drive} has no writable ADF file"))?;
            if let Some(other) = self.disks.duplicate(drive, binding) {
                return Err(format!("DF{other} already has the ADF open for writing"));
            }
            let reopened = self
                .disks
                .reads
                .open(&binding.file, true)
                .map_err(|error| {
                    format!("Could not open DF{drive} ({}): {error}", binding.name())
                })?;
            validate_adf(&reopened.bytes).map_err(|error| {
                format!("Could not open DF{drive} ({}): {error}", binding.name())
            })?;
            if !binding.same_file(&reopened.binding) {
                return Err(format!(
                    "The original file for DF{drive} was replaced. Eject and reinsert the disk."
                ));
            }
            if !reopened.binding.writable {
                return Err(format!("The ADF in DF{drive} does not allow writing"));
            }
            self.disks.mounted[drive] = Some(reopened.binding);
        }
        self.disks.read_only[drive] = read_only;
        self.refresh_disk_protection();
        let mut physical = self.machine.floppy.drive_mut(drive);
        if was_write_protected && !physical.write_protected {
            physical.signal_disk_change();
        }
        Ok(())
    }

    pub(super) fn release_disk_writers(&mut self) {
        for binding in self.disks.mounted.iter_mut().flatten() {
            binding.release_write();
        }
        self.refresh_disk_protection();
    }

    pub(super) fn restore_startup_disks(&mut self, startup: GameStartup) -> Result<(), String> {
        if self.association.game_id.as_ref() != Some(&startup.game_id) {
            return Err("Startup disks belong to a different game".into());
        }
        let ids = startup
            .disks
            .each_ref()
            .map(|disk| disk.as_ref().map(|disk| disk.id.as_str()));
        let mut unchanged = [false; FLOPPY_DRIVE_COUNT];
        let mut prepared: DriveArray<(Option<launch::PreparedDisk>, Option<BoundAdf>)> =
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
            let (source, binding) = self
                .disks
                .resolve(
                    file,
                    disk.bytes.clone(),
                    Some(disk.id.clone()),
                    startup.read_only[drive],
                    true,
                )
                .map_err(|error| {
                    format!("Startup disk {label} for DF{drive} is unavailable: {error}")
                })?;
            let source = source
                .ok_or_else(|| format!("Startup disk {label} for DF{drive} is unavailable"))?;
            let disk = launch::prepare_disk(source)
                .map_err(|error| format!("Startup disk {label} for DF{drive}: {error}"))?;
            if let Some(binding) = binding.as_ref().filter(|binding| binding.writable) {
                if let Some(other) = prepared.iter().position(|(_, other)| {
                    other
                        .as_ref()
                        .is_some_and(|other| other.writable && other.same_file(binding))
                }) {
                    return Err(format!(
                        "DF{other} also requests write access to this startup ADF"
                    ));
                }
            }
            prepared[drive] = (Some(disk), binding);
        }
        for (drive, (_, binding)) in prepared.iter().enumerate() {
            if let Some(binding) = binding.as_ref().filter(|binding| binding.writable) {
                for (other, was_unchanged) in unchanged.into_iter().enumerate() {
                    if drive != other
                        && was_unchanged
                        && !self.disks.read_only[other]
                        && self.disks.write_access(other)
                        && self.disks.mounted[other]
                            .as_ref()
                            .is_some_and(|mounted| binding.same_file(mounted))
                    {
                        return Err(format!("DF{drive} cannot mount the startup ADF because DF{other} has it open for writing"));
                    }
                }
            }
        }
        for (drive, (disk, binding)) in prepared.into_iter().enumerate() {
            if unchanged[drive] {
                continue;
            }
            self.disks.mounted_formats[drive] =
                launch::mount_prepared(&mut self.machine, &mut self.sources, drive, disk)?;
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

fn check_prepared_writer(
    drive: usize,
    binding: Option<&BoundAdf>,
    prepared: &DriveArray<Option<BoundAdf>>,
) -> Result<(), String> {
    if let Some(binding) = binding.filter(|binding| binding.writable) {
        if let Some(other) = prepared.iter().position(|other| {
            other
                .as_ref()
                .is_some_and(|other| other.writable && other.same_file(binding))
        }) {
            return Err(format!(
                "DF{drive} and DF{other} both request write access to the same ADF"
            ));
        }
    }
    Ok(())
}
