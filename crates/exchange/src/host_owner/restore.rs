//! Prepare and install saved Library sessions and in-memory progress.

use super::{MachineOwner, ManualQuickSave};
use crate::host_commands::{HostCommand, HostValue, RestoreMedia};
use crate::host_media::{BoundAdf, PreparedAdfs};
use crate::machine_config::DeviceKind;
use crate::media::SourceImage;
use config::FLOPPY_DRIVE_COUNT;
use machine_loop::A500State;
use save_state::disk_image::DiskImageFormats;
use save_state::SaveState;
use save_state::{launch, MediaSources, SaveAssociation, SavedDrive};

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
    SavedProgress,
    Quick,
}

impl MachineOwner {
    fn finish_user_load(&mut self, ports: [DeviceKind; 2]) {
        self.new_generation();
        launch::reconcile_ports(&mut self.machine, ports.map(DeviceKind::into_core));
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

    pub(super) fn adf_reads_for_restore(
        &self,
        command: &HostCommand,
    ) -> Result<Vec<crate::host_media::AdfRead>, String> {
        let file;
        let (saved, media) = match command {
            HostCommand::RestorePlayer {
                json,
                game_id,
                media,
                ..
            } => {
                file =
                    self.file_save_for_restore(json, game_id.as_deref(), FileLoad::SavedProgress)?;
                (PlayerProgress::File(file), media)
            }
            HostCommand::LoadPlayerQuick {
                json,
                game_id,
                media,
                ..
            } => {
                file = self.file_save_for_restore(json, Some(game_id), FileLoad::Quick)?;
                (PlayerProgress::File(file), media)
            }
            HostCommand::QuickLoad { media, .. } => (
                PlayerProgress::Manual(self.manual_save_for_restore()?),
                media,
            ),
            _ => return Ok(Vec::new()),
        };
        let read_only = match &saved {
            PlayerProgress::File(saved) => saved.header.read_only,
            PlayerProgress::Manual(saved) => saved.read_only,
        };
        let (drives, association) = saved.disk_references();
        let from_ram = matches!(&saved, PlayerProgress::Manual(_));
        self.restore_adf_reads(drives, association, media, read_only, from_ram)
    }

    fn prepare_player_restore(
        &self,
        saved: PlayerProgress<'_>,
        candidates: &RestoreMedia,
        opened: &mut PreparedAdfs,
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
            opened,
            matches!(&saved, PlayerProgress::Manual(_)),
        )?;
        let mut sources = MediaSources { rom: None, disks };
        let (state, formats) = match saved {
            PlayerProgress::File(saved) => {
                if !saved.synthetic_rom() {
                    sources.rom = candidates
                        .roms
                        .iter()
                        .find(|image| saved.rom_matches(&image.bytes))
                        .cloned()
                        .map(SourceImage::into_core)
                        .or_else(|| {
                            self.sources
                                .rom
                                .as_ref()
                                .filter(|image| saved.rom_matches(&image.bytes))
                                .cloned()
                        })
                        .or_else(|| candidates.roms.first().cloned().map(SourceImage::into_core))
                        .or_else(|| self.sources.rom.clone());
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
        ports: [DeviceKind; 2],
        resume: bool,
        keep_sources: bool,
    ) -> HostValue {
        let manually_paused = !resume
            && self.manually_paused
            && restore.association.game_id.is_some()
            && self.association.game_id == restore.association.game_id;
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
        self.manually_paused = manually_paused;
        if resume {
            self.run();
        }
        HostValue::PlayerRestored(crate::save_metadata::SaveAssociation::from_core(
            self.association.clone(),
        ))
    }

    pub(super) fn restore_player_file(
        &mut self,
        json: &str,
        media: RestoreMedia,
        game_id: Option<&str>,
        ports: [DeviceKind; 2],
        resume: bool,
        kind: FileLoad,
        opened: &mut PreparedAdfs,
    ) -> Result<HostValue, String> {
        let saved = self.file_save_for_restore(json, game_id, kind)?;
        #[cfg(target_arch = "wasm32")]
        if !media.roms.iter().any(|rom| saved.rom_matches(&rom.bytes)) {
            return Err("The save requires a different Kickstart from this game".into());
        }
        let restore = self.prepare_player_restore(PlayerProgress::File(saved), &media, opened)?;
        let keep_sources = kind == FileLoad::Quick
            || (self.association.game_id.is_none() && restore.association.game_id.is_none());
        let resume = resume && !(kind == FileLoad::Quick && self.manually_paused);
        Ok(self.install_player_restore(restore, ports, resume, keep_sources))
    }

    pub(super) fn restore_manual_quicksave(
        &mut self,
        media: RestoreMedia,
        ports: [DeviceKind; 2],
        opened: &mut PreparedAdfs,
    ) -> Result<HostValue, String> {
        let saved = self.manual_save_for_restore()?;
        let restore = self.prepare_player_restore(PlayerProgress::Manual(saved), &media, opened)?;
        let keep_sources = restore.association.game_id == self.association.game_id;
        Ok(self.install_player_restore(restore, ports, true, keep_sources))
    }
}
