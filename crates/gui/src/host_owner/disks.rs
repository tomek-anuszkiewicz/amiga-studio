//! Player protection policy, authorized media, and pending file updates.

use super::MachineOwner;
#[cfg(target_arch = "wasm32")]
use super::{FileLoad, PlayerProgress};
use crate::host_commands::{DiskFile, GameStartup, HostCommand};
use crate::host_media::{BoundAdf, DiskReads};
use config::FLOPPY_DRIVE_COUNT;
use machine_loop::floppy::FloppyRecording;
use machine_loop::A500Machine;
use save_state::launch;
use save_state::{SaveAssociation, SourceImage};
use std::collections::VecDeque;
use std::task::Poll;

mod restore;
pub use restore::{select_manual_disks, DiskChoice};

type DriveArray<T> = [T; FLOPPY_DRIVE_COUNT];

#[derive(Debug)]
pub(super) struct PlayerDisks {
    pub read_only: DriveArray<bool>,
    pub managed: DriveArray<bool>,
    pub mounted: DriveArray<Option<BoundAdf>>,
    authorized: Vec<(String, BoundAdf)>,
    reads: DiskReads,
    pending: DriveArray<Option<PendingWrite>>,
}

#[derive(Debug)]
struct PendingWrite {
    recordings: VecDeque<FloppyRecording>,
    error: Option<String>,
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
    pub fn new(machine: &A500Machine) -> Self {
        Self {
            read_only: machine
                .floppy
                .drives()
                .map(|drive| !drive.disk_inserted || drive.write_protected),
            managed: [false; FLOPPY_DRIVE_COUNT],
            mounted: Default::default(),
            authorized: Vec::new(),
            reads: DiskReads::default(),
            pending: Default::default(),
        }
    }

    fn authorize(&mut self, id: Option<&str>, file: Option<&BoundAdf>) {
        if let (Some(id), Some(file)) = (id, file) {
            if let Some((_, existing)) = self.authorized.iter_mut().find(|(key, _)| key == id) {
                existing.clone_from(file);
            } else {
                self.authorized.push((id.to_owned(), file.clone()));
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

    pub fn write_access(&self, drive: usize) -> bool {
        self.mounted[drive]
            .as_ref()
            .is_some_and(|file| file.writable)
    }

    pub fn write_conflict(&self, drive: usize) -> bool {
        !self.read_only[drive]
            && self.mounted[drive]
                .as_ref()
                .is_some_and(|file| file.writable && self.duplicate(drive, file).is_some())
    }

    pub fn error(&self, drive: usize) -> Option<&str> {
        self.pending[drive].as_ref()?.error.as_deref()
    }

    pub fn waiting_for_write(&self) -> bool {
        self.pending
            .iter()
            .flatten()
            .any(|write| write.error.is_none())
    }

    fn resolve(
        &self,
        file: Option<&DiskFile>,
        bytes: Option<Vec<u8>>,
        name: Option<String>,
    ) -> Result<OpenDisk, String> {
        if let Some(file) = file {
            let opened = self.reads.open(file)?;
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
                    || self.disks.write_conflict(index)
                    || self.disks.error(index).is_some();
            }
        }
    }

    pub(super) fn check_disk_drive(&self, drive: usize) -> Result<(), String> {
        if drive < FLOPPY_DRIVE_COUNT {
            Ok(())
        } else {
            Err("Invalid drive number".into())
        }
    }

    pub(crate) fn disk_write_error(&self, drive: usize) -> Option<&str> {
        self.disks.error(drive)
    }

    pub(super) fn collect_disk_writes(&mut self) {
        for recording in self.execution.take_floppy_recordings(&mut self.machine) {
            let drive = recording.drive;
            if !recording.is_empty()
                && !self.disks.read_only[drive]
                && self.disks.write_access(drive)
                && !self.disks.write_conflict(drive)
            {
                let write = self.disks.pending[drive].get_or_insert_with(|| PendingWrite {
                    recordings: VecDeque::new(),
                    error: None,
                });
                write.recordings.push_back(recording);
            }
        }
    }

    pub(super) fn service_disk_writes(&mut self) {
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

    pub(super) fn check_disk_barrier(&mut self, command: &HostCommand) -> Result<(), String> {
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
        let mut files = Vec::new();
        match command {
            HostCommand::Launch { disk_files, .. } => {
                files.extend(disk_files.iter().flatten().cloned())
            }
            HostCommand::MountDisk { file, disk_id, .. } => {
                files.extend(
                    file.as_ref()
                        .or_else(|| self.disks.authorized_file(disk_id.as_deref()))
                        .cloned(),
                );
            }
            HostCommand::SetDiskReadOnly {
                drive,
                read_only: false,
            } => {
                if let Some(Some(binding)) = self.disks.mounted.get(*drive) {
                    files.push(binding.file.clone());
                }
            }
            HostCommand::RestorePlayer {
                json,
                media,
                game_id,
                ..
            } => {
                if let Ok(saved) =
                    self.file_save_for_restore(json, game_id.as_deref(), FileLoad::Explicit)
                {
                    files = self.player_restore_files(PlayerProgress::File(saved), media);
                }
            }
            HostCommand::LoadPlayerQuick {
                json,
                media,
                game_id,
                ..
            } => {
                if let Ok(saved) = self.file_save_for_restore(json, Some(game_id), FileLoad::Quick)
                {
                    files = self.player_restore_files(PlayerProgress::File(saved), media);
                }
            }
            HostCommand::QuickLoad { media, .. } => {
                if let Ok(saved) = self.manual_save_for_restore() {
                    files = self.player_restore_files(PlayerProgress::Manual(saved), media);
                }
            }
            HostCommand::ResetPlayer(Some(startup)) => {
                files.extend(
                    startup
                        .disks
                        .iter()
                        .zip(&startup.disk_files)
                        .enumerate()
                        .filter_map(|(drive, (disk, file))| {
                            let id = disk.as_ref().map(|disk| disk.id.as_str());
                            (!self.same_mounted_disk(drive, id, file.as_ref()))
                                .then(|| {
                                    file.as_ref()
                                        .or_else(|| self.disks.authorized_file(id))
                                        .cloned()
                                })
                                .flatten()
                        }),
                );
            }
            _ => {}
        }
        self.disks.reads.prepare(files)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn clear_disk_reads(&mut self) {
        self.disks.reads.clear();
    }

    pub(super) fn start_disk_bindings(&mut self, bindings: DriveArray<Option<BoundAdf>>) {
        self.disks.authorized.clear();
        self.install_disk_bindings(bindings);
    }

    pub(super) fn install_disk_bindings(&mut self, bindings: DriveArray<Option<BoundAdf>>) {
        for (id, binding) in self.association.mounted.iter().zip(&bindings) {
            self.disks.authorize(id.as_deref(), binding.as_ref());
        }
        self.disks.mounted = bindings;
        self.refresh_disk_protection();
    }

    pub(super) fn resolve_launch_media(
        &self,
        setup: &mut launch::MachineSetup,
        association: &SaveAssociation,
        disk_names: &mut DriveArray<Option<String>>,
        disk_files: &DriveArray<Option<DiskFile>>,
    ) -> Result<DriveArray<Option<BoundAdf>>, String> {
        let mut bindings = DriveArray::<Option<BoundAdf>>::default();
        for (index, file) in disk_files.iter().enumerate() {
            let name = disk_names[index].clone();
            if let Some(file) = file {
                let (source, binding) =
                    self.disks
                        .resolve(Some(file), None, None)
                        .map_err(|error| {
                            if association.game_id.is_some() {
                                let name = name.as_deref().unwrap_or("ADF");
                                format!("Startup disk {name} for DF{index} is unavailable: {error}")
                            } else {
                                format!("Could not open DF{index}: {error}")
                            }
                        })?;
                setup.disks[index] = source.map(|source| source.bytes);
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
    ) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        if self.same_mounted_disk(drive, disk_id.as_deref(), file.as_ref()) {
            return Ok(());
        }
        let file = file
            .as_ref()
            .or_else(|| self.disks.authorized_file(disk_id.as_deref()));
        let locator = source_locator(
            self.association.game_id.as_deref(),
            disk_id.as_deref(),
            name,
            file,
        )?;
        let (source, binding) = self
            .disks
            .resolve(file, bytes, locator)
            .map_err(|error| format!("Could not open DF{drive}: {error}"))?;
        if disk_id.is_some() && source.is_none() {
            return Err(format!(
                "Disk is unavailable for DF{drive}; return to setup"
            ));
        }
        if let Some(binding) = &binding {
            if let Some(other) = self.disks.duplicate(drive, binding) {
                if !self.disks.read_only[other] && self.disks.write_access(other) {
                    return Err(format!(
                        "DF{drive} cannot mount the ADF because DF{other} has it open for writing"
                    ));
                }
            }
        }
        let disk = source
            .map(launch::prepare_disk)
            .transpose()
            .map_err(|error| format!("Could not open DF{drive}: {error}"))?;
        launch::mount_prepared(&mut self.machine, &mut self.sources, drive, disk)?;
        self.disks.authorize(disk_id.as_deref(), binding.as_ref());
        self.disks.mounted[drive] = binding;
        self.disks.managed[drive] = true;
        self.disks.read_only[drive] = true;
        self.association.mounted[drive] = disk_id;
        self.refresh_disk_protection();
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
        if !read_only {
            let binding = self.disks.mounted[drive]
                .as_ref()
                .ok_or_else(|| format!("DF{drive} has no writable ADF file"))?;
            let reopened = self.disks.reads.open(&binding.file).map_err(|error| {
                format!("Could not open DF{drive} ({}): {error}", binding.name())
            })?;
            machine_loop::floppy::validate_adf(&reopened.bytes).map_err(|error| {
                format!("Could not open DF{drive} ({}): {error}", binding.name())
            })?;
            if !binding.same_file(&reopened.binding) {
                return Err(format!(
                    "The original file for DF{drive} was replaced. Eject and reinsert the disk."
                ));
            }
            if !reopened.binding.writable {
                self.disks.mounted[drive] = Some(reopened.binding);
                self.refresh_disk_protection();
                return Err(format!("The ADF in DF{drive} does not allow writing"));
            }
            if let Some(other) = self.disks.duplicate(drive, &reopened.binding) {
                return Err(format!(
                    "DF{drive} cannot enable writing because DF{other} also has this ADF mounted"
                ));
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

    pub(super) fn retry_disk_write(&mut self, drive: usize) -> Result<(), String> {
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

    pub(super) fn discard_disk_write(&mut self, drive: usize) -> Result<(), String> {
        self.check_disk_drive(drive)?;
        if self.disks.error(drive).is_none() {
            return Err(format!("DF{drive} has no failed ADF update"));
        }
        self.disks.pending[drive] = None;
        self.refresh_disk_protection();
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn relocate_library_disks(
        &mut self,
        game_id: &str,
        disk_files: &[(String, DiskFile)],
    ) -> Result<(), String> {
        if self.association.game_id.as_deref() != Some(game_id) {
            return Err("The moved disks belong to a different game".into());
        }
        let mut errors = Vec::new();
        let mounted = self
            .association
            .mounted
            .iter()
            .zip(&mut self.disks.mounted)
            .filter_map(|(id, disk)| Some((id.as_deref()?, disk.as_mut()?)));
        let authorized = self
            .disks
            .authorized
            .iter_mut()
            .map(|(id, disk)| (id.as_str(), disk));
        for (id, binding) in mounted.chain(authorized) {
            let Some((_, file)) = disk_files.iter().find(|(key, _)| key == id) else {
                binding.writable = false;
                continue;
            };
            if *file == binding.file {
                continue;
            }
            match self.disks.reads.open(file) {
                Ok(opened) if opened.binding.same_file(binding) => {
                    if let Err(error) = machine_loop::floppy::validate_adf(&opened.bytes) {
                        errors.push(format!(
                            "Could not open the moved ADF {}: {error}",
                            binding.name()
                        ));
                        binding.writable = false;
                    } else {
                        *binding = opened.binding;
                    }
                }
                Ok(_) => {
                    errors.push(format!(
                        "The moved ADF {} has a different identity",
                        binding.name()
                    ));
                    binding.writable = false;
                }
                Err(error) => {
                    errors.push(format!(
                        "Could not open the moved ADF {}: {error}",
                        binding.name()
                    ));
                    binding.writable = false;
                }
            }
        }
        self.refresh_disk_protection();
        if errors.is_empty() {
            Ok(())
        } else {
            errors.sort();
            errors.dedup();
            Err(errors.join("\n"))
        }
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
            if !physical.connected {
                return Err(format!("DF{drive} is disconnected in this session"));
            }
            let file = file
                .as_ref()
                .or_else(|| self.disks.authorized_file(Some(&disk.id)));
            let (source, binding) = self
                .disks
                .resolve(file, disk.bytes.clone(), Some(disk.id.clone()))
                .map_err(|error| {
                    format!(
                        "Startup disk {} for DF{drive} is unavailable: {error}",
                        disk.id
                    )
                })?;
            let source = source
                .ok_or_else(|| format!("Startup disk {} for DF{drive} is unavailable", disk.id))?;
            let disk = launch::prepare_disk(source)
                .map_err(|error| format!("Startup disk {} for DF{drive}: {error}", disk.id))?;
            prepared[drive] = (Some(disk), binding);
        }
        for (drive, (_, binding)) in prepared.iter().enumerate() {
            if let Some(binding) = binding {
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
        for (drive, (source, binding)) in prepared.into_iter().enumerate() {
            if unchanged[drive] {
                continue;
            }
            launch::mount_prepared(&mut self.machine, &mut self.sources, drive, source)?;
            self.disks.authorize(ids[drive], binding.as_ref());
            self.disks.mounted[drive] = binding;
            self.disks.managed[drive] = true;
            self.disks.read_only[drive] = true;
        }
        self.association.mounted = startup.disks.map(|disk| disk.map(|disk| disk.id));
        self.refresh_disk_protection();
        Ok(())
    }
}
