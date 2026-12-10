//! Prepare and install saved Library sessions and in-memory progress.

use super::{MachineOwner, ManualQuickSave};
use crate::commands::{HostCommand, HostValue, RestoreMedia};
use crate::machine_config::DeviceKind;
use crate::media::SourceImage;
use crate::shared::storage::{BoundAdf, PreparedMedia};
use config::FLOPPY_DRIVE_COUNT;
use floppy_image::DiskImageFormats;
use machine_loop::A500State;
use save_state::SaveState;
use save_state::{machine, MediaSources, SaveAssociation, SavedDrive};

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

pub(in crate::worker) struct FileRestore {
    pub(in crate::worker) state: SaveState,
    manually_paused_at_request: bool,
    #[cfg(not(target_arch = "wasm32"))]
    show_game: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileLoad {
    SavedProgress,
    Quick,
}

impl MachineOwner {
    fn finish_user_load(&mut self, ports: [DeviceKind; 2]) {
        self.new_generation();
        machine::reconcile_ports(&mut self.machine, ports.map(DeviceKind::into_core));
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
        if game_id.is_some() {
            let mounted = &saved.header.association.mounted;
            for (drive, id) in mounted.iter().enumerate() {
                let Some(id) = id.as_ref() else { continue };
                if let Some(first) = mounted[..drive]
                    .iter()
                    .position(|other| other.as_ref() == Some(id))
                {
                    return Err(format!(
                        "The save assigns the same Library disk to both DF{first} and DF{drive}"
                    ));
                }
            }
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

    pub(in crate::worker) fn decode_file_restore(
        &self,
        command: &HostCommand,
    ) -> Option<Result<FileRestore, String>> {
        let saved = match command {
            HostCommand::RestorePlayer { json, game_id, .. } => {
                self.file_save_for_restore(json, game_id.as_deref(), FileLoad::SavedProgress)
            }
            HostCommand::LoadPlayerQuick { json, game_id, .. } => {
                self.file_save_for_restore(json, Some(game_id), FileLoad::Quick)
            }
            _ => return None,
        };
        Some(saved.map(|state| FileRestore {
            state,
            manually_paused_at_request: self.manually_paused,
            #[cfg(not(target_arch = "wasm32"))]
            show_game: matches!(
                command,
                HostCommand::RestorePlayer {
                    show_game: true,
                    ..
                } | HostCommand::LoadPlayerQuick {
                    show_game: true,
                    ..
                }
            ),
        }))
    }

    pub(super) fn adf_reads_for_file_restore(
        &self,
        saved: &SaveState,
        media: &RestoreMedia,
    ) -> Result<Vec<crate::shared::storage::AdfRead>, String> {
        #[cfg(target_arch = "wasm32")]
        if !media.roms.iter().any(|rom| saved.rom_matches(&rom.bytes)) {
            return Err("The save requires a different Kickstart from this game".into());
        }
        self.restore_adf_reads(
            saved.saved_drives(),
            &saved.header.association,
            media,
            saved.header.read_only,
            false,
        )
    }

    pub(super) fn adf_reads_for_manual_restore(
        &self,
        media: &RestoreMedia,
    ) -> Result<Vec<crate::shared::storage::AdfRead>, String> {
        let saved = self.manual_save_for_restore()?;
        self.restore_adf_reads(
            saved.progress.saved_drives(),
            &saved.association,
            media,
            saved.read_only,
            true,
        )
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn rom_read_for_file_restore(
        &self,
        saved: &SaveState,
        media: &RestoreMedia,
    ) -> Option<crate::shared::storage::RomRead> {
        if media.rom_files.is_empty()
            || saved.synthetic_rom()
            || self.available_restore_rom(saved, media).is_some()
        {
            return None;
        }
        let (sha256, name) = saved.rom_identity();
        Some(crate::shared::storage::RomRead {
            sha256: sha256.to_owned(),
            name: name.map(str::to_owned),
            candidates: media.rom_files.clone(),
        })
    }

    fn available_restore_rom(
        &self,
        saved: &SaveState,
        media: &RestoreMedia,
    ) -> Option<save_state::SourceImage> {
        media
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
    }

    fn prepare_player_restore(
        &self,
        saved: PlayerProgress<'_>,
        candidates: &RestoreMedia,
        opened: &mut PreparedMedia,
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
                    #[cfg(not(target_arch = "wasm32"))]
                    let requested = opened.rom.take().map(SourceImage::into_core);
                    #[cfg(target_arch = "wasm32")]
                    let requested = None;
                    sources.rom =
                        requested.or_else(|| self.available_restore_rom(&saved, candidates));
                    #[cfg(not(target_arch = "wasm32"))]
                    if sources.rom.is_none() {
                        sources.rom = candidates
                            .roms
                            .first()
                            .cloned()
                            .map(SourceImage::into_core)
                            .or_else(|| self.sources.rom.clone());
                    }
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
        manually_paused: bool,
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
        saved: FileRestore,
        media: RestoreMedia,
        ports: [DeviceKind; 2],
        resume: bool,
        kind: FileLoad,
        opened: &mut PreparedMedia,
    ) -> Result<HostValue, String> {
        let manually_paused = self.manually_paused
            && (!resume || kind == FileLoad::Quick || !saved.manually_paused_at_request);
        let restore =
            self.prepare_player_restore(PlayerProgress::File(saved.state), &media, opened)?;
        #[cfg(not(target_arch = "wasm32"))]
        if saved.show_game {
            self.select_game_for_restore();
        }
        let keep_sources = kind == FileLoad::Quick
            || (self.association.game_id.is_none() && restore.association.game_id.is_none());
        let resume = resume && !manually_paused;
        Ok(self.install_player_restore(restore, ports, resume, manually_paused, keep_sources))
    }

    pub(super) fn restore_manual_quicksave(
        &mut self,
        media: RestoreMedia,
        ports: [DeviceKind; 2],
        opened: &mut PreparedMedia,
    ) -> Result<HostValue, String> {
        let saved = self.manual_save_for_restore()?;
        let restore = self.prepare_player_restore(PlayerProgress::Manual(saved), &media, opened)?;
        let keep_sources = restore.association.game_id == self.association.game_id;
        Ok(self.install_player_restore(restore, ports, true, false, keep_sources))
    }
}
