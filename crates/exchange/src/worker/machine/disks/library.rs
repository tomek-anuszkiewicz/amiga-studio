//! Mount current native Library sources and refresh moved bindings.

use super::{mount_rejection, resolve_opened, MachineOwner};
use crate::commands::{MediaPrepared, MediaReadKind};
use crate::media::DiskSource;
use crate::shared::storage::MediaPlan;
use config::FLOPPY_DRIVE_COUNT;

impl MachineOwner {
    pub(in crate::worker::machine) fn mount_library_disk(
        &mut self,
        drive: usize,
        disk_id: String,
        name: Option<&str>,
        opened: Option<MediaPrepared>,
    ) -> Result<(), String> {
        let selected = name.unwrap_or(&disk_id).to_owned();
        let reject = |error| mount_rejection(drive, Some(&selected), error);
        self.check_disk_drive(drive).map_err(reject)?;
        if self.same_mounted_disk(drive, Some(&disk_id), None) {
            return Ok(());
        }
        let opened = opened.ok_or_else(|| reject("The host did not prepare this disk".into()))?;
        let (disk, binding) = resolve_opened(opened).map_err(reject)?;
        let read_only = !binding.as_ref().is_some_and(|binding| binding.writable);
        self.mount_disk_source(
            drive,
            Some(disk_id),
            Some(selected.clone()),
            read_only,
            disk,
            binding,
        )
        .map_err(|error| mount_rejection(drive, Some(&selected), error))
    }

    pub(super) fn plan_relocations(
        &self,
        plan: &mut MediaPlan,
        game_id: &str,
        disk_files: &[(String, DiskSource)],
    ) -> Result<(), String> {
        if self.association.game_id.as_deref() != Some(game_id) {
            return Err("The moved disks belong to a different game".into());
        }
        for (drive, (id, binding)) in self
            .association
            .mounted
            .iter()
            .zip(&self.disks.mounted)
            .enumerate()
        {
            let (Some(id), Some(binding)) = (id, binding) else {
                continue;
            };
            let Some((_, source)) = disk_files.iter().find(|(key, _)| key == id) else {
                continue;
            };
            if *source != binding.source {
                plan.read(
                    drive,
                    id.clone(),
                    self.video_standard(),
                    self.disks.read_only[drive],
                    MediaReadKind::Relocate {
                        binding: binding.id,
                        source: *source,
                    },
                    format!("Could not open the moved ADF {}", binding.name),
                );
            }
        }
        for (id, current) in &self.disks.authorized {
            let Some((_, destination)) = disk_files
                .iter()
                .find(|(key, destination)| key == id && destination != current)
            else {
                continue;
            };
            let checks_mounted = plan.reads.iter().any(|request| {
                request.disk_id == *id
                    && matches!(request.kind, MediaReadKind::Relocate { source, .. } if source == *destination)
            });
            if !checks_mounted {
                plan.read(
                    FLOPPY_DRIVE_COUNT,
                    id.clone(),
                    self.video_standard(),
                    true,
                    MediaReadKind::ValidateRelocation {
                        source: *destination,
                    },
                    format!("Could not open the moved ADF {id}"),
                );
            }
        }
        Ok(())
    }

    pub(in crate::worker::machine) fn relocate_library_disks(
        &mut self,
        game_id: &str,
        disk_files: &[(String, DiskSource)],
        mut prepared: Vec<MediaPrepared>,
    ) -> Result<(), String> {
        if self.association.game_id.as_deref() != Some(game_id) {
            return Err("The moved disks belong to a different game".into());
        }
        let mut errors = Vec::new();
        let mut validated = Vec::new();
        for drive in 0..self.disks.mounted.len() {
            let (Some(id), Some(binding)) = (
                &self.association.mounted[drive],
                &mut self.disks.mounted[drive],
            ) else {
                continue;
            };
            let Some((_, source)) = disk_files.iter().find(|(key, _)| key == id) else {
                binding.writable = false;
                continue;
            };
            if *source == binding.source {
                continue;
            }
            let relocated = prepared
                .iter()
                .position(|entry| entry.drive == drive && entry.disk_id == *id)
                .ok_or_else(|| "The host did not prepare the moved disk".to_owned())
                .and_then(|index| {
                    let reply = prepared.swap_remove(index);
                    if let Some(error) = reply.error {
                        return Err(error);
                    }
                    match reply.binding {
                        Some(relocated) if relocated.source == *source => Ok(relocated),
                        _ => Err("The prepared binding does not match the moved disk".into()),
                    }
                });
            match relocated {
                Ok(relocated) => {
                    validated.push((id.clone(), *source));
                    self.disks.invalidate_mount(drive);
                    self.set_disk_binding(drive, Some(relocated));
                }
                Err(error) => {
                    errors.push(format!(
                        "Could not open the moved ADF {}: {error}",
                        binding.name
                    ));
                    binding.writable = false;
                }
            }
        }
        for (id, source) in &mut self.disks.authorized {
            let Some((_, destination)) = disk_files
                .iter()
                .find(|(key, destination)| key == id && destination != source)
            else {
                continue;
            };
            let validation = prepared
                .iter()
                .find(|reply| reply.drive == FLOPPY_DRIVE_COUNT && reply.disk_id == *id);
            if validated.iter().any(|(validated_id, validated_source)| {
                validated_id == id && validated_source == destination
            }) || validation.is_some_and(|reply| reply.error.is_none())
            {
                *source = *destination;
            } else if let Some(error) = validation.and_then(|reply| reply.error.as_deref()) {
                errors.push(format!("Could not open the moved ADF {id}: {error}"));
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
}
