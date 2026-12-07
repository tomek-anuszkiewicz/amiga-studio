//! Mount current native Library sources and relink moved files.

use super::{mount_rejection, MachineOwner};
use crate::game_library::LibraryGame;
use crate::host_commands::DiskFile;
use save_state::disk_image::validate_adf;

impl MachineOwner {
    pub(in crate::host_owner) fn mount_library_disk(
        &mut self,
        drive: usize,
        game: &LibraryGame,
        disk_id: String,
        name: Option<&str>,
    ) -> Result<(), String> {
        let selected = name.unwrap_or(&disk_id).to_owned();
        let reject = |error| mount_rejection(drive, Some(&selected), error);
        self.check_disk_drive(drive).map_err(reject)?;
        if self.association.game_id.as_ref() != Some(&game.manifest.id) {
            return Err(reject(
                "The selected disk belongs to a different game".into(),
            ));
        }
        if self.same_mounted_disk(drive, Some(&disk_id), None) {
            return Ok(());
        }
        self.eject_for_replacement(drive).map_err(reject)?;
        let game = game.resolve_current().map_err(reject)?;
        let disk = game
            .manifest
            .disks
            .iter()
            .find(|disk| disk.id == disk_id)
            .ok_or_else(|| reject("This disk is missing from the game's manifest".into()))?;
        let file = disk.asset_path(&game.directory).map_err(reject)?;
        self.mount_disk_source(
            drive,
            None,
            Some(disk_id),
            Some(disk.filename.clone()),
            Some(DiskFile::Native(file)),
            !disk.allow_writing,
        )
        .map_err(|error| mount_rejection(drive, Some(&disk.filename), error))
    }

    pub(in crate::host_owner) fn relocate_library_disks(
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
                binding.release_write();
                continue;
            };
            if *file == binding.file {
                continue;
            }
            match self.disks.reads.open(file, false) {
                Ok(opened) if opened.binding.same_file(binding) => {
                    if let Err(error) = validate_adf(&opened.bytes) {
                        errors.push(format!(
                            "Could not open the moved ADF {}: {error}",
                            binding.name()
                        ));
                        binding.release_write();
                    } else {
                        binding.relocate(opened.binding);
                    }
                }
                Ok(_) => {
                    errors.push(format!(
                        "The moved ADF {} has a different identity",
                        binding.name()
                    ));
                    binding.release_write();
                }
                Err(error) => {
                    errors.push(format!(
                        "Could not open the moved ADF {}: {error}",
                        binding.name()
                    ));
                    binding.release_write();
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
}
