//! Identify the disk sources that must be opened before applying a command.

use super::{mount_rejection, MachineOwner};
use crate::commands::{DiskFile, HostCommand};
use crate::shared::storage::{AdfRead, AdfSource, MediaReads};
use save_state::SaveState;

impl MachineOwner {
    pub(crate) fn plan_media_reads(
        &mut self,
        command: &HostCommand,
        saved: Option<&SaveState>,
    ) -> Result<MediaReads, String> {
        let mut sources = Vec::new();
        match command {
            HostCommand::Launch {
                disk_files,
                disk_names,
                association,
                read_only,
                ..
            } => {
                for (drive, file) in disk_files.iter().enumerate() {
                    let Some(file) = file else { continue };
                    let context = if association.game_id.is_some() {
                        let name = disk_names[drive].as_deref().unwrap_or("ADF");
                        format!("Startup disk {name} for DF{drive} is unavailable")
                    } else {
                        format!("Could not open DF{drive}")
                    };
                    sources.push(read_adf(
                        drive,
                        association.mounted[drive].clone(),
                        file,
                        read_only[drive],
                        context,
                    ));
                }
            }
            HostCommand::MountDisk {
                drive,
                file,
                disk_id,
                name,
                read_only,
                ..
            } => {
                self.check_disk_drive(*drive)?;
                if self.same_mounted_disk(*drive, disk_id.as_deref(), file.as_ref()) {
                    return Ok(self.adf_reads(sources));
                }
                let selected = name.as_deref().or(disk_id.as_deref());
                let Some(file) = file
                    .as_ref()
                    .or_else(|| self.disks.authorized_file(disk_id.as_deref()))
                    .cloned()
                else {
                    return Ok(self.adf_reads(sources));
                };
                self.eject_for_replacement(*drive)
                    .map_err(|error| mount_rejection(*drive, selected, error))?;
                sources.push(read_adf(
                    *drive,
                    disk_id.clone(),
                    &file,
                    *read_only,
                    mount_context(*drive, selected),
                ));
            }
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::MountLibraryDisk {
                drive,
                game,
                disk_id,
                name,
            } => {
                let selected = name.as_deref().unwrap_or(disk_id);
                let reject = |error| mount_rejection(*drive, Some(selected), error);
                self.check_disk_drive(*drive).map_err(reject)?;
                if self.association.game_id.as_ref() != Some(&game.game_id) {
                    return Err(reject(
                        "The selected disk belongs to a different game".into(),
                    ));
                }
                if self.same_mounted_disk(*drive, Some(disk_id), None) {
                    return Ok(self.adf_reads(sources));
                }
                self.eject_for_replacement(*drive).map_err(reject)?;
                sources.push(AdfRead {
                    drive: *drive,
                    id: Some(disk_id.clone()),
                    source: AdfSource::Library(game.clone()),
                    writable: false,
                    error_context: mount_context(*drive, Some(selected)),
                });
            }
            HostCommand::ResetPlayer(Some(startup)) => {
                if self.association.game_id.as_ref() != Some(&startup.game_id) {
                    return Err("Startup disks belong to a different game".into());
                }
                for (drive, (disk, file)) in
                    startup.disks.iter().zip(&startup.disk_files).enumerate()
                {
                    let Some(disk) = disk else { continue };
                    if self.same_mounted_disk(drive, Some(&disk.id), file.as_ref()) {
                        continue;
                    }
                    let label = disk.name.as_deref().unwrap_or(&disk.id);
                    if !self.machine.floppy.drive(drive).connected {
                        return Err(format!("Cannot mount startup disk {label} because DF{drive} is disconnected in this session"));
                    }
                    if let Some(file) = file
                        .as_ref()
                        .or_else(|| self.disks.authorized_file(Some(&disk.id)))
                    {
                        sources.push(read_adf(
                            drive,
                            Some(disk.id.clone()),
                            file,
                            startup.read_only[drive],
                            format!("Startup disk {label} for DF{drive} is unavailable"),
                        ));
                    }
                }
            }
            HostCommand::RestorePlayer { media, .. }
            | HostCommand::LoadPlayerQuick { media, .. } => {
                let saved = saved.ok_or("The save document is unavailable")?;
                let reads = self.adf_reads(self.adf_reads_for_file_restore(saved, media)?);
                #[cfg(not(target_arch = "wasm32"))]
                let reads = MediaReads {
                    rom: self.rom_read_for_file_restore(saved, media),
                    ..reads
                };
                return Ok(reads);
            }
            HostCommand::QuickLoad { media, .. } => {
                sources = self.adf_reads_for_manual_restore(media)?;
            }
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::SetDiskReadOnly {
                drive,
                read_only: false,
            } => {
                if let Some(Some(binding)) = self.disks.mounted.get(*drive) {
                    if self.machine.floppy.drive(*drive).write_protected
                        || self.disks.read_only[*drive]
                    {
                        sources.push(AdfRead {
                            drive: *drive,
                            id: self.association.mounted[*drive].clone(),
                            source: AdfSource::Reopen(binding.clone()),
                            writable: true,
                            error_context: format!(
                                "Could not enable writes on DF{drive} ({})",
                                binding.name()
                            ),
                        });
                    }
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RelocateLibraryDisks {
                game_id,
                disk_files,
            } => {
                let mut reads = self.adf_reads(sources);
                reads.relocations = self.plan_relocations(game_id, disk_files)?;
                return Ok(reads);
            }
            #[cfg(target_arch = "wasm32")]
            HostCommand::SetDiskReadOnly {
                drive,
                read_only: false,
            } => {
                if let Some(Some(binding)) = self.disks.mounted.get(*drive) {
                    if !self.disks.write_access(*drive) {
                        sources.push(read_adf(
                            *drive,
                            self.association.mounted[*drive].clone(),
                            &binding.file,
                            false,
                            mount_context(*drive, Some(&binding.name())),
                        ));
                    }
                }
            }
            _ => {}
        }
        Ok(self.adf_reads(sources))
    }

    fn adf_reads(&self, sources: Vec<AdfRead>) -> MediaReads {
        MediaReads {
            #[cfg(not(target_arch = "wasm32"))]
            rom: None,
            #[cfg(not(target_arch = "wasm32"))]
            current: if sources.is_empty() {
                Vec::new()
            } else {
                self.disks.mounted.iter().flatten().cloned().collect()
            },
            #[cfg(not(target_arch = "wasm32"))]
            relocations: Vec::new(),
            sources,
        }
    }
}

pub(in crate::worker::machine) fn read_adf(
    drive: usize,
    id: Option<String>,
    file: &DiskFile,
    read_only: bool,
    error_context: String,
) -> AdfRead {
    AdfRead {
        drive,
        id,
        source: AdfSource::File(file.clone()),
        writable: !read_only,
        #[cfg(target_arch = "wasm32")]
        allow_contention: false,
        #[cfg(target_arch = "wasm32")]
        expected_base: None,
        error_context,
    }
}

fn mount_context(drive: usize, name: Option<&str>) -> String {
    name.map_or_else(
        || format!("Could not open DF{drive}"),
        |label| format!("Could not open DF{drive} ({label})"),
    )
}
