//! Start and restore native Library games.

use super::{PlayerEffect, PlayerState};
use crate::game_library::LibraryGame;
use crate::host_commands::{GameStartup, HostCommand, RestoreMedia};
use crate::runtime::HostEffect;
use crate::EmulatorApp;
use exchange::machine_config::{DeviceKind, MachineConfig};
use exchange::media::{MachineSetup, StartupDisk};
use exchange::save_metadata::SaveAssociation;
use std::path::{Path, PathBuf};

enum LaunchCommand {
    Boot(HostCommand),
    Load(FileLoad),
}

struct FileLoad {
    path: PathBuf,
    media: RestoreMedia,
    game_id: String,
    ports: [DeviceKind; 2],
    quick: bool,
    resume: bool,
}

impl FileLoad {
    fn read(self) -> Result<HostCommand, String> {
        let json = std::fs::read_to_string(&self.path)
            .map_err(|error| format!("Could not load save: {}: {error}", self.path.display()))?;
        Ok(if self.quick {
            HostCommand::LoadPlayerQuick {
                show_game: true,
                json,
                media: self.media,
                game_id: self.game_id,
                ports: self.ports,
            }
        } else {
            HostCommand::RestorePlayer {
                show_game: true,
                json,
                media: self.media,
                game_id: Some(self.game_id),
                ports: self.ports,
                resume: self.resume,
            }
        })
    }
}

#[derive(Debug)]
pub(super) struct PendingLibraryLoad {
    reply: async_channel::Receiver<Result<HostCommand, String>>,
    effect: HostEffect,
}

impl PlayerState {
    fn library_contains(&self, game: &crate::game_library::LibraryGame) -> bool {
        self.native
            .library_root
            .as_deref()
            .zip(game.directory.parent())
            .is_some_and(|(root, parent)| {
                root == parent
                    || root
                        .canonicalize()
                        .ok()
                        .zip(parent.canonicalize().ok())
                        .is_some_and(|(root, parent)| root == parent)
            })
    }
}

impl LibraryGame {
    pub(super) fn startup_disks(&self) -> Result<GameStartup, String> {
        let disks = self.session_disks()?;
        let selected = self.manifest.mounted.each_ref().map(|id| {
            id.as_ref()
                .and_then(|id| disks.iter().find(|disk| &disk.id == id))
        });
        Ok(GameStartup {
            game_id: self.manifest.id.clone(),
            disks: selected.map(|disk| {
                disk.map(|disk| StartupDisk {
                    id: disk.id.clone(),
                    bytes: None,
                    name: Some(disk.label.clone()),
                })
            }),
            read_only: selected.map(|disk| disk.is_none_or(|disk| disk.read_only)),
            disk_files: selected.map(|disk| disk.and_then(|disk| disk.file.clone())),
        })
    }
}

impl EmulatorApp {
    pub fn start_library_game(
        &mut self,
        game: crate::game_library::LibraryGame,
        save: Option<std::path::PathBuf>,
    ) {
        self.open_library_game(game, save, false);
    }

    pub(super) fn open_library_game(
        &mut self,
        game: crate::game_library::LibraryGame,
        save: Option<std::path::PathBuf>,
        quick_load: bool,
    ) {
        if self.player.busy {
            return;
        }
        let explicit_save = save.is_some();
        let continuing = self.continuing_game(&game, explicit_save);
        let current = match game.resolve_current() {
            Ok(current) => current,
            Err(error) => {
                self.file_error = Some(error);
                return;
            }
        };
        let save = save.map(|path| game.rebase_save_path(&current, &path));
        let game = current;
        let continuing = continuing || self.continuing_game(&game, explicit_save);
        let prepared = (|| {
            let (configuration, mappings, library_root) = if continuing {
                (
                    self.player
                        .active_configuration
                        .as_ref()
                        .ok_or("The active game has no committed controls")?,
                    &self.player.active_mappings,
                    game.directory.parent().map(Path::to_path_buf),
                )
            } else {
                if !self.player.library_available() || !self.player.library_contains(&game) {
                    return Err(
                        "Open this game's library in Configurations before starting it".into(),
                    );
                }
                (
                    self.player
                        .catalog
                        .configurations
                        .iter()
                        .find(|configuration| configuration.id == game.manifest.configuration)
                        .ok_or_else(|| {
                            let create = if self.player.catalog.configurations.is_empty() {
                                " Create a configuration for this library in Configurations first."
                            } else {
                                ""
                            };
                            format!(
                                "Configuration missing for \"{}\".{create} In Library, edit the game, select a configuration and save, then try again.",
                                game.manifest.title
                            )
                        })?,
                    &self.player.catalog.mappings,
                    self.player.native.library_root.clone(),
                )
            };
            configuration.validate(mappings)?;
            self.host_sources_available(&configuration.controls)?;
            if !explicit_save && configuration.launch.rom.is_empty() {
                return Err(format!(
                    "The saved configuration \"{}\" needs a Kickstart. In Configurations, use Add Kickstart if needed, select the Kickstart in this configuration, save and try again.",
                    configuration.name
                ));
            }
            let disks = game.session_disks()?;
            let association = SaveAssociation {
                game_id: Some(game.manifest.id.clone()),
                mounted: game.manifest.mounted.clone(),
            };

            let command = if let Some(path) = save {
                let mut media = self.player.restore_media();
                media.disk_files = disks
                    .iter()
                    .filter_map(|disk| Some((disk.id.clone(), disk.file.clone()?)))
                    .collect();
                if let Some(root) = library_root.as_deref() {
                    // The active profile supplies committed controls. The current
                    // library profile can supply a relocated ROM for that session.
                    let current = self
                        .player
                        .native
                        .library_root
                        .as_deref()
                        .filter(|path| *path == root)
                        .and_then(|_| {
                            self.player
                                .catalog
                                .configurations
                                .iter()
                                .find(|entry| entry.id == game.manifest.configuration)
                        });
                    crate::kickstarts::native::extend_restore_roms(
                        root,
                        Some(&current.unwrap_or(configuration).launch.rom),
                        &mut media.rom_files,
                    );
                }
                if let Some(opened) = self
                    .player
                    .native
                    .library_root
                    .as_deref()
                    .filter(|opened| Some(*opened) != library_root.as_deref())
                {
                    crate::kickstarts::native::extend_restore_roms(
                        opened,
                        None,
                        &mut media.rom_files,
                    );
                }
                LaunchCommand::Load(FileLoad {
                    path,
                    media,
                    game_id: game.manifest.id.clone(),
                    ports: configuration.controls.ports.each_ref().map(|p| p.device),
                    quick: quick_load,
                    resume: !continuing || !self.host.status.manually_paused,
                })
            } else {
                for (drive, id) in association.mounted.iter().enumerate() {
                    if id.is_some() && !configuration.launch.drives[drive] {
                        return Err(format!(
                            "DF{drive} is disconnected in the game's configuration"
                        ));
                    }
                }
                let root = library_root
                    .as_deref()
                    .ok_or("Choose a library in Configurations")?;
                let rom = crate::kickstarts::native::load(root, &configuration.launch.rom, true)?;
                let selected_disks = association.mounted.each_ref().map(|id| {
                    id.as_ref()
                        .and_then(|id| disks.iter().find(|disk| &disk.id == id))
                });
                let disk_names = selected_disks.map(|disk| disk.map(|disk| disk.label.clone()));
                let disk_files = selected_disks.map(|disk| disk.and_then(|disk| disk.file.clone()));
                LaunchCommand::Boot(HostCommand::Launch {
                    setup: MachineSetup {
                        config: MachineConfig {
                            preset: configuration.launch.preset,
                            video: configuration.launch.video,
                        },
                        ports: configuration.controls.ports.each_ref().map(|p| p.device),
                        drives: configuration.launch.drives,
                        rom: rom.bytes,
                        disks: Default::default(),
                    },
                    association: association.clone(),
                    rom_name: rom.name,
                    disk_names,
                    disk_files,
                    read_only: selected_disks.map(|disk| disk.is_none_or(|disk| disk.read_only)),
                })
            };
            Ok((
                command,
                configuration.clone(),
                mappings.clone(),
                library_root,
                disks,
                association,
            ))
        })();
        match prepared {
            Ok((command, configuration, mappings, library_root, disks, association)) => {
                self.player.busy = true;
                let effect = HostEffect::Player(PlayerEffect::Launch {
                    configuration,
                    mappings,
                    disks,
                    association,
                    target: super::native::LaunchTarget { game, library_root },
                });
                match command {
                    LaunchCommand::Boot(command) => self.host.queue_effect(command, effect),
                    LaunchCommand::Load(load) => {
                        let (send, reply) = async_channel::bounded(1);
                        blocking::unblock(move || {
                            let _ = send.try_send(load.read());
                        })
                        .detach();
                        self.player.native.pending_library_load =
                            Some(PendingLibraryLoad { reply, effect });
                    }
                }
            }
            Err(error) => {
                self.file_error = Some(if explicit_save {
                    format!("Could not load save: {error}")
                } else {
                    error
                });
            }
        }
    }

    pub(crate) fn poll_library_load(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.player.native.pending_library_load else {
            return;
        };
        let result = match pending.reply.try_recv() {
            Ok(result) => result,
            Err(async_channel::TryRecvError::Empty) => {
                ctx.request_repaint_after(exchange::host_runtime::HOST_RETRY_DELAY);
                return;
            }
            Err(async_channel::TryRecvError::Closed) => {
                Err("Background save reading stopped unexpectedly".into())
            }
        };
        if let Some(pending) = self.player.native.pending_library_load.take() {
            if self.closing {
                self.player.busy = false;
            } else {
                match result {
                    Ok(command) => self.host.queue_effect(command, pending.effect),
                    Err(error) => {
                        self.player.busy = false;
                        self.file_error = Some(error);
                    }
                }
            }
        }
    }

    fn continuing_game(&self, game: &crate::game_library::LibraryGame, has_save: bool) -> bool {
        has_save
            && self
                .player
                .native
                .active_game
                .as_ref()
                .is_some_and(|active| {
                    active.same_entry(game)
                        || (active.manifest.id == game.manifest.id
                            && active
                                .resolve_current()
                                .is_ok_and(|current| current.same_entry(game)))
                })
            && self.player.active_configuration.is_some()
    }
}
