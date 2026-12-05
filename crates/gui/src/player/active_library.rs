//! Native library media for the current player session.

use super::SessionDisk;
use crate::game_library::LibraryGame;
use crate::host_commands::HostCommand;
use crate::EmulatorApp;
use std::path::Path;

impl LibraryGame {
    pub(crate) fn session_disks(&self) -> Result<Vec<SessionDisk>, String> {
        self.manifest
            .disks
            .iter()
            .map(|disk| SessionDisk::from_library(disk, &self.directory))
            .collect()
    }
}

impl EmulatorApp {
    pub(crate) fn apply_active_library_game(&mut self, game: &LibraryGame, ctx: &egui::Context) {
        let Some(active) = &self.player.desktop.active_game else {
            return;
        };
        if active.directory == game.directory && active.manifest == game.manifest {
            self.player.desktop.active_game = Some(game.clone());
            return;
        }
        let disks = match game.session_disks() {
            Ok(disks) => disks,
            Err(error) => {
                self.file_error = Some(error);
                return;
            }
        };
        let paths_changed =
            active.directory != game.directory || active.manifest.disks != game.manifest.disks;
        if paths_changed {
            let disk_files = disks
                .iter()
                .filter_map(|disk| Some((disk.id.clone(), disk.file.clone()?)))
                .collect();
            self.host.queue(HostCommand::RelocateLibraryDisks {
                game_id: game.manifest.id.clone(),
                disk_files,
            });
        }
        let renamed = active.manifest.title != game.manifest.title;
        self.player.disks = disks;
        self.player.desktop.active_library_root = game.directory.parent().map(Path::to_path_buf);
        self.player.desktop.active_game = Some(game.clone());
        if renamed {
            self.sync_session_title(ctx);
        }
    }
}
