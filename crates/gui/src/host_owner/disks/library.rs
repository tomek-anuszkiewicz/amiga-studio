// Relink the running game to moved library files.

use super::MachineOwner;
use crate::host_commands::DiskFile;
use save_state::disk_image::validate_adf;

impl MachineOwner {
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
