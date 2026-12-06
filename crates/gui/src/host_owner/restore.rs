//! Prepare and install saved Library sessions and in-memory progress.

use super::{MachineOwner, ManualQuickSave};
use crate::host_commands::{HostValue, RestoreMedia};
use crate::host_media::BoundAdf;
use config::FLOPPY_DRIVE_COUNT;
use machine_loop::A500State;
use save_state::disk_image::DiskImageFormats;
#[cfg(not(target_arch = "wasm32"))]
use save_state::SaveState;
use save_state::{launch, MediaSources, SaveAssociation, SavedDrive};

#[cfg(target_arch = "wasm32")]
mod browser;

enum PlayerProgress<'a> {
    #[cfg(not(target_arch = "wasm32"))]
    File(SaveState),
    Manual(&'a ManualQuickSave),
}

impl PlayerProgress<'_> {
    fn disk_references(&self) -> ([SavedDrive<'_>; FLOPPY_DRIVE_COUNT], &SaveAssociation) {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
pub(super) enum FileLoad {
    Start,
    SavedProgress,
    Quick,
}

impl MachineOwner {
    fn finish_user_load(&mut self, ports: [launch::DeviceKind; 2]) {
        self.new_generation();
        launch::reconcile_ports(&mut self.machine, ports);
    }

    #[cfg(not(target_arch = "wasm32"))]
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
            #[cfg(not(target_arch = "wasm32"))]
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
            #[cfg(not(target_arch = "wasm32"))]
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
        self.synchronize_restored_view();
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

    #[cfg(not(target_arch = "wasm32"))]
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
}
