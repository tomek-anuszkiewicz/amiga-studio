//! Prepare and install complete player sessions from file or Manual progress.

use super::{MachineOwner, ManualQuickSave};
#[cfg(target_arch = "wasm32")]
use crate::host_commands::DiskFile;
use crate::host_commands::{HostValue, RestoreMedia, ViewMode};
use crate::host_media::BoundAdf;
use config::FLOPPY_DRIVE_COUNT;
use machine_loop::A500State;
use save_state::disk_image::DiskImageFormats;
use save_state::{launch, MediaSources, SaveAssociation, SaveState, SavedDrive};

enum PlayerProgress<'a> {
    File(SaveState),
    Manual(&'a ManualQuickSave),
}

impl PlayerProgress<'_> {
    fn disk_references(&self) -> ([SavedDrive<'_>; FLOPPY_DRIVE_COUNT], &SaveAssociation) {
        match self {
            Self::File(saved) => (saved.saved_drives(), &saved.header.association),
            Self::Manual(saved) => (saved.progress.saved_drives(), &saved.association),
        }
    }
}

struct PreparedRestore {
    state: Box<A500State>,
    sources: MediaSources,
    bindings: [Option<BoundAdf>; FLOPPY_DRIVE_COUNT],
    formats: DiskImageFormats,
    association: SaveAssociation,
    read_only: [bool; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileLoad {
    Start,
    Explicit,
    Quick,
}

impl MachineOwner {
    fn finish_user_load(&mut self, ports: [launch::DeviceKind; 2]) {
        self.new_generation();
        launch::reconcile_ports(&mut self.machine, ports);
    }

    fn file_save_for_restore(
        &self,
        json: &str,
        game_id: Option<&str>,
        kind: FileLoad,
    ) -> Result<SaveState, String> {
        let saved = SaveState::from_json(json).map_err(|error| error.to_string())?;
        if saved.header.association.game_id.as_deref() != game_id
            || (kind == FileLoad::Quick && self.association.game_id.as_deref() != game_id)
        {
            return Err("This save belongs to a different game".into());
        }
        Ok(saved)
    }

    fn manual_save_for_restore(&self) -> Result<&ManualQuickSave, String> {
        let saved = self
            .manual_quicksave
            .as_ref()
            .ok_or("No quicksave is available")?;
        if self.association.game_id.is_some()
            && self.association.game_id != saved.association.game_id
        {
            return Err("This save belongs to a different game".into());
        }
        Ok(saved)
    }

    fn prepare_player_restore(
        &self,
        saved: PlayerProgress<'_>,
        candidates: &RestoreMedia,
    ) -> Result<PreparedRestore, String> {
        let read_only = match &saved {
            PlayerProgress::File(saved) => saved.header.read_only,
            PlayerProgress::Manual(saved) => saved.read_only,
        };
        let (drives, association) = saved.disk_references();
        let mut association = association.clone();
        let (disks, bindings) = self.resolve_player_disks(
            drives,
            &mut association,
            candidates,
            matches!(&saved, PlayerProgress::Manual(_)),
        )?;
        let mut sources = MediaSources { rom: None, disks };
        let (state, formats) = match saved {
            PlayerProgress::File(saved) => {
                if !saved.synthetic_rom() {
                    let mut roms = candidates.roms.iter().chain(&self.sources.rom);
                    sources.rom = roms
                        .clone()
                        .find(|image| saved.rom_matches(&image.bytes))
                        .or_else(|| roms.next())
                        .cloned();
                }
                saved.restore_with_disk_formats(&sources)
            }
            PlayerProgress::Manual(saved) => {
                sources.rom = saved.progress.rom_source().cloned();
                saved.progress.restore_with_disk_formats(&sources)
            }
        }
        .map_err(|error| error.to_string())?;
        Ok(PreparedRestore {
            state,
            sources,
            bindings,
            formats,
            association,
            read_only,
        })
    }

    fn install_player_restore(
        &mut self,
        restore: PreparedRestore,
        ports: [launch::DeviceKind; 2],
        resume: bool,
        keep_sources: bool,
    ) -> HostValue {
        self.machine.load_owned_state(*restore.state);
        self.sources = restore.sources;
        self.reset_tracking(false);
        if self.view == ViewMode::Developer {
            self.studio_control().synchronize_inspection();
        }
        self.association = restore.association;
        self.disks.read_only = restore.read_only;
        self.disks.managed = [true; FLOPPY_DRIVE_COUNT];
        if keep_sources {
            self.install_disk_bindings(restore.bindings, restore.formats);
        } else {
            self.start_disk_bindings(restore.bindings, restore.formats);
        }
        self.finish_user_load(ports);
        if resume {
            self.run();
        }
        HostValue::PlayerRestored(self.association.clone())
    }

    pub(super) fn restore_player_file(
        &mut self,
        json: &str,
        media: RestoreMedia,
        game_id: Option<&str>,
        ports: [launch::DeviceKind; 2],
        resume: bool,
        kind: FileLoad,
    ) -> Result<HostValue, String> {
        let saved = self.file_save_for_restore(json, game_id, kind)?;
        let mut restore = self.prepare_player_restore(PlayerProgress::File(saved), &media)?;
        if kind == FileLoad::Start {
            restore.read_only = [true; FLOPPY_DRIVE_COUNT];
        }
        let keep_sources = kind == FileLoad::Quick
            || (self.association.game_id.is_none() && restore.association.game_id.is_none());
        Ok(self.install_player_restore(restore, ports, resume, keep_sources))
    }

    pub(super) fn restore_manual_quicksave(
        &mut self,
        media: RestoreMedia,
        ports: [launch::DeviceKind; 2],
    ) -> Result<HostValue, String> {
        let saved = self.manual_save_for_restore()?;
        let restore = self.prepare_player_restore(PlayerProgress::Manual(saved), &media)?;
        let keep_sources = restore.association.game_id == self.association.game_id;
        Ok(self.install_player_restore(restore, ports, true, keep_sources))
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn file_restore_files(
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

    #[cfg(target_arch = "wasm32")]
    pub(super) fn manual_restore_files(&self, media: &RestoreMedia) -> Vec<DiskFile> {
        let Ok(saved) = self.manual_save_for_restore() else {
            return Vec::new();
        };
        self.player_restore_files(PlayerProgress::Manual(saved), media)
    }

    #[cfg(target_arch = "wasm32")]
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
