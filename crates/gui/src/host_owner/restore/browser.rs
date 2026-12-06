//! Find authorized browser handles needed to restore the page's quicksave.

use super::{MachineOwner, RestoreMedia};
use crate::host_commands::DiskFile;

impl MachineOwner {
    pub(in crate::host_owner) fn manual_restore_files(
        &self,
        media: &RestoreMedia,
    ) -> Vec<DiskFile> {
        let Ok(saved) = self.manual_save_for_restore() else {
            return Vec::new();
        };
        let Ok(choices) = self.player_disk_choices(
            saved.progress.saved_drives(),
            &saved.association,
            media,
            true,
        ) else {
            return Vec::new();
        };
        choices
            .into_iter()
            .flatten()
            .filter_map(|disk| disk.file.cloned())
            .collect()
    }
}
