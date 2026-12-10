//! Mount current native Library sources and relink moved files.

use super::{mount_rejection, MachineOwner};
use crate::host_commands::DiskFile;
use crate::shared::storage::{AdfRelocation, OpenedAdf, PreparedRelocation};
use floppy_image::validate_adf;

impl MachineOwner {
    pub(in crate::worker::machine) fn mount_library_disk(
        &mut self,
        drive: usize,
        disk_id: String,
        name: Option<&str>,
        opened: Option<OpenedAdf>,
    ) -> Result<(), String> {
        let selected = name.unwrap_or(&disk_id).to_owned();
        let reject = |error| mount_rejection(drive, Some(&selected), error);
        self.check_disk_drive(drive).map_err(reject)?;
        if self.same_mounted_disk(drive, Some(&disk_id), None) {
            return Ok(());
        }
        let opened = opened.ok_or_else(|| reject("The host did not prepare this disk".into()))?;
        let filename = opened.binding.name();
        let file = opened.binding.file.clone();
        let read_only = !opened.binding.writable;
        self.mount_disk_source(
            drive,
            None,
            Some(disk_id),
            Some(filename.clone()),
            Some(file),
            read_only,
            Some(opened),
        )
        .map_err(|error| mount_rejection(drive, Some(&filename), error))
    }

    pub(super) fn plan_relocations(
        &self,
        game_id: &str,
        disk_files: &[(String, DiskFile)],
    ) -> Result<Vec<AdfRelocation>, String> {
        if self.association.game_id.as_deref() != Some(game_id) {
            return Err("The moved disks belong to a different game".into());
        }
        Ok(self
            .library_bindings()
            .filter_map(|(mounted_drive, id, binding)| {
                let (_, destination) = disk_files.iter().find(|(key, _)| key == id)?;
                if *destination == binding.file {
                    return None;
                }
                Some(AdfRelocation {
                    mounted_drive,
                    disk_id: id.to_owned(),
                    binding: binding.clone(),
                    destination: destination.clone(),
                })
            })
            .collect())
    }

    fn library_bindings(
        &self,
    ) -> impl Iterator<Item = (Option<usize>, &str, &crate::shared::storage::BoundAdf)> {
        let mounted = self
            .association
            .mounted
            .iter()
            .zip(&self.disks.mounted)
            .enumerate()
            .filter_map(|(drive, (id, binding))| {
                Some((Some(drive), id.as_deref()?, binding.as_ref()?))
            });
        mounted.chain(
            self.disks
                .authorized
                .iter()
                .map(|(id, binding)| (None, id.as_str(), binding)),
        )
    }

    pub(in crate::worker::machine) fn relocate_library_disks(
        &mut self,
        game_id: &str,
        disk_files: &[(String, DiskFile)],
        mut prepared: Vec<PreparedRelocation>,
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
            .enumerate()
            .filter_map(|(drive, (id, disk))| Some((Some(drive), id.as_deref()?, disk.as_mut()?)));
        let authorized = self
            .disks
            .authorized
            .iter_mut()
            .map(|(id, disk)| (None, id.as_str(), disk));
        for (drive, id, binding) in mounted.chain(authorized) {
            let Some((_, file)) = disk_files.iter().find(|(key, _)| key == id) else {
                binding.disable_write();
                continue;
            };
            if *file == binding.file {
                continue;
            }
            let relocated = prepared
                .iter()
                .position(|entry| entry.mounted_drive == drive && entry.disk_id == id)
                .ok_or_else(|| "The host did not prepare the moved disk".to_owned())
                .and_then(|index| {
                    let Some(opened) = prepared.swap_remove(index).opened else {
                        return Ok(None);
                    };
                    validate_adf(&opened.bytes)?;
                    Ok(Some(opened.binding))
                });
            match relocated {
                Ok(Some(relocated)) => *binding = relocated,
                Ok(None) => binding.disable_write(),
                Err(error) => {
                    errors.push(format!(
                        "Could not open the moved ADF {}: {error}",
                        binding.name()
                    ));
                    binding.disable_write();
                }
            }
        }
        for drive in 0..self.disks.mounted.len() {
            self.disks.invalidate_mount(drive);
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
