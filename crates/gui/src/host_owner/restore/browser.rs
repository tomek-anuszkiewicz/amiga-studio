//! Find the authorized browser handles needed before restoring a player session.

use super::{FileLoad, MachineOwner, PlayerProgress, RestoreMedia};
use crate::host_commands::DiskFile;

impl MachineOwner {
    pub(in crate::host_owner) fn file_restore_files(
        &self,
        json: &str,
        game_id: Option<&str>,
        kind: FileLoad,
        media: &RestoreMedia,
    ) -> Vec<DiskFile> {
        let Ok(saved) = self.file_save_for_restore(json, game_id, kind) else {
            return Vec::new();
        };
        self.player_restore_files(PlayerProgress::File(saved), media)
    }

    pub(in crate::host_owner) fn manual_restore_files(
        &self,
        media: &RestoreMedia,
    ) -> Vec<DiskFile> {
        let Ok(saved) = self.manual_save_for_restore() else {
            return Vec::new();
        };
        self.player_restore_files(PlayerProgress::Manual(saved), media)
    }

    fn player_restore_files(
        &self,
        saved: PlayerProgress<'_>,
        media: &RestoreMedia,
    ) -> Vec<DiskFile> {
        let (drives, association) = saved.disk_references();
        let Ok(choices) = self.player_disk_choices(
            drives,
            association,
            media,
            matches!(&saved, PlayerProgress::Manual(_)),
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
