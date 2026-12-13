//! Identify the sources that the host must prepare before applying a command.

use super::{mount_rejection, MachineOwner};
use crate::commands::{HostCommand, HostRequest, MediaReadKind};
use crate::shared::storage::MediaPlan;
use save_state::SaveState;

impl MachineOwner {
    pub(crate) fn plan_media_reads(
        &mut self,
        request: &HostRequest,
        saved: Option<&SaveState>,
    ) -> Result<MediaPlan, String> {
        let mut plan = MediaPlan::new(request.id, request.generation);
        let video = self.video_standard();
        match &request.command {
            HostCommand::Launch {
                setup,
                disk_files,
                disk_names,
                association,
                read_only,
                ..
            } => {
                for (drive, file) in disk_files.iter().enumerate() {
                    let Some(source) = *file else { continue };
                    let context = if association.game_id.is_some() {
                        let name = disk_names[drive].as_deref().unwrap_or("ADF");
                        format!("Startup disk {name} for DF{drive} is unavailable")
                    } else {
                        format!("Could not open DF{drive}")
                    };
                    plan.read(
                        drive,
                        association.mounted[drive].clone().unwrap_or_default(),
                        setup.config.video,
                        read_only[drive],
                        MediaReadKind::Open { source },
                        context,
                    );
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
                if self.same_mounted_disk(*drive, disk_id.as_deref(), *file) {
                    return Ok(plan);
                }
                let selected = name.as_deref().or(disk_id.as_deref());
                let Some(source) = file.or_else(|| self.disks.authorized_file(disk_id.as_deref()))
                else {
                    return Ok(plan);
                };
                self.eject_for_replacement(*drive)
                    .map_err(|error| mount_rejection(*drive, selected, error))?;
                plan.read(
                    *drive,
                    disk_id.clone().unwrap_or_default(),
                    video,
                    *read_only,
                    MediaReadKind::Open { source },
                    mount_context(*drive, selected),
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::MountLibraryDisk {
                drive,
                game_id,
                disk_id,
                name,
            } => {
                let selected = name.as_deref().unwrap_or(disk_id);
                let reject = |error| mount_rejection(*drive, Some(selected), error);
                self.check_disk_drive(*drive).map_err(reject)?;
                if self.association.game_id.as_ref() != Some(game_id) {
                    return Err(reject(
                        "The selected disk belongs to a different game".into(),
                    ));
                }
                if self.same_mounted_disk(*drive, Some(disk_id), None) {
                    return Ok(plan);
                }
                self.eject_for_replacement(*drive).map_err(reject)?;
                plan.read(
                    *drive,
                    disk_id.clone(),
                    video,
                    false,
                    MediaReadKind::Library {
                        game_id: game_id.clone(),
                    },
                    mount_context(*drive, Some(selected)),
                );
            }
            HostCommand::ResetPlayer(Some(startup)) => {
                if self.association.game_id.as_ref() != Some(&startup.game_id) {
                    return Err("Startup disks belong to a different game".into());
                }
                for (drive, (disk, file)) in
                    startup.disks.iter().zip(startup.disk_files).enumerate()
                {
                    let Some(disk) = disk else { continue };
                    if self.same_mounted_disk(drive, Some(&disk.id), file) {
                        continue;
                    }
                    let label = disk.name.as_deref().unwrap_or(&disk.id);
                    if !self.machine.floppy.drive(drive).connected {
                        return Err(format!("Cannot mount startup disk {label} because DF{drive} is disconnected in this session"));
                    }
                    if let Some(source) =
                        file.or_else(|| self.disks.authorized_file(Some(&disk.id)))
                    {
                        plan.read(
                            drive,
                            disk.id.clone(),
                            video,
                            startup.read_only[drive],
                            MediaReadKind::Open { source },
                            format!("Startup disk {label} for DF{drive} is unavailable"),
                        );
                    }
                }
            }
            HostCommand::RestorePlayer { media, .. }
            | HostCommand::LoadPlayerQuick { media, .. } => {
                let saved = saved.ok_or("The save document is unavailable")?;
                self.plan_file_restore(&mut plan, saved, media)?;
            }
            HostCommand::QuickLoad { media, .. } => self.plan_manual_restore(&mut plan, media)?,
            HostCommand::SetDiskReadOnly { drive, read_only } => {
                if let Some(Some(binding)) = self.disks.mounted.get(*drive) {
                    if *read_only
                        || self.machine.floppy.drive(*drive).write_protected
                        || self.disks.read_only[*drive]
                    {
                        plan.read(
                            *drive,
                            self.association.mounted[*drive].clone().unwrap_or_default(),
                            video,
                            *read_only,
                            MediaReadKind::Refresh {
                                binding: binding.id,
                            },
                            format!(
                                "Could not update write access on DF{drive} ({})",
                                binding.name
                            ),
                        );
                    }
                }
            }
            HostCommand::SaveSnapshot | HostCommand::QuickSave => {
                for (drive, binding) in self.disks.mounted.iter().enumerate() {
                    let Some(binding) = binding else { continue };
                    plan.read(
                        drive,
                        self.association.mounted[drive].clone().unwrap_or_default(),
                        video,
                        self.disks.read_only[drive],
                        MediaReadKind::Capture {
                            binding: binding.id,
                        },
                        format!(
                            "Could not verify DF{drive} ({}) before saving",
                            binding.name
                        ),
                    );
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RelocateLibraryDisks {
                game_id,
                disk_files,
            } => {
                self.plan_relocations(&mut plan, game_id, disk_files)?;
            }
            _ => {}
        }
        Ok(plan)
    }
}

fn mount_context(drive: usize, name: Option<&str>) -> String {
    name.map_or_else(
        || format!("Could not open DF{drive}"),
        |label| format!("Could not open DF{drive} ({label})"),
    )
}
