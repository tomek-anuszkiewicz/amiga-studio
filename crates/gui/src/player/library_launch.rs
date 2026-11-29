//! Native library game launches and configuration reference repair.

use super::{MissingConfiguration, PlayerEffect, PlayerState, SessionDisk};
use crate::app_host::HostEffect;
use crate::game_library::{self, LibraryGame};
use crate::host_commands::{GameStartup, HostCommand, RestoreMedia};
use crate::EmulatorApp;
use std::path::Path;

impl PlayerState {
    fn library_contains(&self, game: &crate::game_library::LibraryGame) -> bool {
        self.library_root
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
    pub(crate) fn session_disks(&self) -> Result<Vec<SessionDisk>, String> {
        self.manifest
            .disks
            .iter()
            .map(|disk| SessionDisk::from_library(disk, &self.directory))
            .collect()
    }

    pub(super) fn startup_disks(&self) -> Result<GameStartup, String> {
        let disks = self.session_disks()?;
        let selected = self.manifest.mounted.each_ref().map(|id| {
            id.as_ref()
                .and_then(|id| disks.iter().find(|disk| &disk.id == id))
        });
        Ok(GameStartup {
            game_id: self.manifest.id.clone(),
            disks: selected.map(|disk| {
                disk.map(|disk| save_state::launch::StartupDisk {
                    id: disk.id.clone(),
                    bytes: None,
                    name: Some(disk.label.clone()),
                })
            }),
            disk_files: selected.map(|disk| disk.and_then(|disk| disk.file.clone())),
        })
    }
}

impl EmulatorApp {
    pub(crate) fn current_library_game(&self, game: &LibraryGame) -> Result<LibraryGame, String> {
        let directory = &game.directory;
        let manifest_path = directory.join("game.json");
        if manifest_path
            .try_exists()
            .map_err(|error| error.to_string())?
            || directory.is_dir()
        {
            let current = game_library::load_game(directory)
                .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
            return if current.manifest.id == game.manifest.id {
                Ok(current)
            } else {
                Err("The game's entry changed on disk".into())
            };
        }
        let root = directory
            .parent()
            .ok_or("The game has no library directory")?;
        let (entries, errors) = game_library::discover_manifests(root)?;
        let duplicate = format!("Duplicate game ID: {}", game.manifest.id);
        if errors.iter().any(|error| error.ends_with(&duplicate)) {
            return Err("The game's current library entry is ambiguous".into());
        }
        let entry = entries
            .into_iter()
            .find(|entry| entry.manifest.id == game.manifest.id)
            .ok_or("The game's current library entry is unavailable")?;
        game_library::load_game(&entry.directory)
    }

    pub(crate) fn current_game_save_path(
        game: &LibraryGame,
        current: &LibraryGame,
        save: &Path,
    ) -> std::path::PathBuf {
        if game.directory != current.directory {
            if let Ok(relative) = save.strip_prefix(&game.directory) {
                return current.directory.join(relative);
            }
        }
        save.to_owned()
    }

    pub(crate) fn update_active_library_game(&mut self, game: &LibraryGame, ctx: &egui::Context) {
        let Some(active) = &self.player.active_game else {
            return;
        };
        if active.directory == game.directory && active.manifest == game.manifest {
            self.player.active_game = Some(game.clone());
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
        self.player.active_library_root = game.directory.parent().map(Path::to_path_buf);
        self.player.active_game = Some(game.clone());
        if renamed {
            self.sync_session_title(ctx);
        }
    }

    pub(crate) fn library_restore_media(
        &self,
        game: &LibraryGame,
        association: &save_state::SaveAssociation,
    ) -> Result<RestoreMedia, String> {
        game.manifest.validate_association(association)?;
        let mut media = self.player.restore_media();
        for disk in &game.manifest.disks {
            if association
                .mounted
                .iter()
                .flatten()
                .any(|id| id == &disk.id)
            {
                let path = disk.asset_path(&game.directory)?;
                media.disk_files.push((
                    disk.id.clone(),
                    crate::host_commands::DiskFile::Native(path),
                ));
            }
        }
        Ok(media)
    }

    pub fn start_library_game(
        &mut self,
        game: crate::game_library::LibraryGame,
        save: Option<std::path::PathBuf>,
        normal_boot: bool,
    ) {
        self.open_library_game(game, save, normal_boot, false);
    }

    pub(super) fn open_library_game(
        &mut self,
        game: crate::game_library::LibraryGame,
        save: Option<std::path::PathBuf>,
        normal_boot: bool,
        quick_load: bool,
    ) {
        let explicit_save = save.is_some();
        let continuing = self.continuing_game(&game, explicit_save, normal_boot);
        let current = match self.current_library_game(&game) {
            Ok(current) => current,
            Err(error) => {
                self.file_error = Some(error);
                self.player.initial_error =
                    !explicit_save && !normal_boot && game.manifest.initial_state.is_some();
                return;
            }
        };
        let save = save.map(|path| Self::current_game_save_path(&game, &current, &path));
        let game = current;
        let initial_state = !explicit_save && !normal_boot && game.manifest.initial_state.is_some();
        let continuing = continuing || self.continuing_game(&game, explicit_save, normal_boot);
        if !continuing && self.prompt_for_missing_configuration(&game, save.as_deref(), normal_boot)
        {
            return;
        }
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
                        .ok_or("Configuration missing")?,
                    &self.player.catalog.mappings,
                    self.player.library_root.clone(),
                )
            };
            configuration.validate(mappings)?;
            self.host_sources_available(&configuration.controls)?;
            let state_path = save.or_else(|| {
                if normal_boot {
                    None
                } else {
                    game.manifest
                        .initial_state
                        .as_ref()
                        .map(|p| game.directory.join(p))
                }
            });
            let save_document = state_path
                .map(|path| {
                    let (bytes, header) = game_library::read_associated_save(&path, &game.manifest)
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    let json = String::from_utf8(bytes)
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    Ok::<_, String>((json, header.association))
                })
                .transpose()?;
            if save_document.is_none() && configuration.launch.rom.is_empty() {
                return Err(format!(
                    "The saved configuration \"{}\" needs a Kickstart. In Configurations, use Add Kickstart if needed, select the Kickstart in this configuration, save and try again.",
                    configuration.name
                ));
            }
            let disks = game.session_disks()?;
            let association = save_state::SaveAssociation {
                game_id: Some(game.manifest.id.clone()),
                mounted: game.manifest.mounted.clone(),
            };

            let command = if let Some((json, saved_association)) = save_document {
                let mut media = self.library_restore_media(&game, &saved_association)?;
                if let Some(root) = library_root.as_deref() {
                    // The active profile supplies committed controls. The current
                    // library profile can supply a relocated ROM for that session.
                    let current = self
                        .player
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
                    if let Some(source) =
                        self.read_legacy_save_rom(root, current.unwrap_or(configuration))
                    {
                        media.roms.push(source);
                    }
                    crate::kickstarts::native::extend_restore_roms(root, &mut media.roms);
                }
                if let Some(opened) = self
                    .player
                    .library_root
                    .as_deref()
                    .filter(|opened| Some(*opened) != library_root.as_deref())
                {
                    crate::kickstarts::native::extend_restore_roms(opened, &mut media.roms);
                }
                let ports = configuration.controls.ports.each_ref().map(|p| p.device);
                if quick_load {
                    HostCommand::LoadPlayerQuick {
                        json,
                        media,
                        game_id: game.manifest.id.clone(),
                        ports,
                    }
                } else {
                    HostCommand::RestorePlayer {
                        json,
                        media,
                        game_id: Some(game.manifest.id.clone()),
                        ports,
                        resume: true,
                        start: initial_state,
                    }
                }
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
                HostCommand::Launch {
                    setup: save_state::launch::MachineSetup {
                        config: config::A500Config::from_preset(
                            configuration.launch.preset,
                            configuration.launch.video,
                        ),
                        ports: configuration.controls.ports.each_ref().map(|p| p.device),
                        drives: configuration.launch.drives,
                        rom: rom.bytes,
                        disks: Default::default(),
                    },
                    association: association.clone(),
                    rom_name: rom.name,
                    disk_names,
                    disk_files,
                }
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
                self.host.queue_effect(
                    command,
                    HostEffect::Player(PlayerEffect::Launch {
                        configuration,
                        mappings,
                        disks,
                        association,
                        initial_state,
                        game: Some(game),
                        library_root,
                    }),
                );
            }
            Err(error) => {
                self.file_error = Some(if explicit_save {
                    format!("Could not load save: {error}")
                } else {
                    error
                });
                self.player.initial_error = initial_state;
            }
        }
    }

    pub(crate) fn read_legacy_save_rom(
        &self,
        root: &std::path::Path,
        configuration: &crate::player_config::NamedConfiguration,
    ) -> Option<save_state::SourceImage> {
        if crate::kickstarts::native::managed_path(root, &configuration.launch.rom).is_ok() {
            return None;
        }
        let path = crate::library_catalog::rom_path(root, &configuration.launch.rom).ok()?;
        Some(save_state::SourceImage {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            bytes: std::fs::read(&path).ok()?,
        })
    }

    fn continuing_game(
        &self,
        game: &crate::game_library::LibraryGame,
        has_save: bool,
        normal_boot: bool,
    ) -> bool {
        (has_save || (!normal_boot && game.manifest.initial_state.is_some()))
            && self.player.active_game.as_ref().is_some_and(|active| {
                active.same_entry(game)
                    || (active.manifest.id == game.manifest.id
                        && self
                            .current_library_game(active)
                            .is_ok_and(|current| current.same_entry(game)))
            })
            && self.player.active_configuration.is_some()
    }

    pub(super) fn prompt_for_missing_configuration(
        &mut self,
        game: &crate::game_library::LibraryGame,
        save: Option<&std::path::Path>,
        normal_boot: bool,
    ) -> bool {
        if !self.player.library_available()
            || !self.player.library_contains(game)
            || self.continuing_game(game, save.is_some(), normal_boot)
            || self
                .player
                .catalog
                .configurations
                .iter()
                .any(|configuration| configuration.id == game.manifest.configuration)
        {
            return false;
        }
        self.player.missing_configuration = Some(MissingConfiguration {
            game: game.clone(),
            save: save.map(std::path::Path::to_path_buf),
            normal_boot,
            start_state: None,
            replacement: String::new(),
            error: None,
        });
        true
    }

    pub(crate) fn repair_game_configuration(&mut self) {
        let Some(mut repair) = self.player.missing_configuration.take() else {
            return;
        };
        let result = if self.player.library_available()
            && self.player.library_contains(&repair.game)
            && self
                .player
                .catalog
                .configurations
                .iter()
                .any(|configuration| configuration.id == repair.replacement)
        {
            crate::game_library::replace_configuration(
                &repair.game.directory,
                &repair.game.manifest,
                &repair.replacement,
            )
        } else {
            Err("Choose an existing configuration from this game's library".into())
        };
        match result {
            Ok(manifest) => {
                repair.game.manifest.configuration = manifest.configuration;
                if let Some(entry) = self
                    .player
                    .library
                    .games
                    .iter_mut()
                    .find(|entry| entry.same_entry(&repair.game))
                {
                    entry
                        .manifest
                        .configuration
                        .clone_from(&repair.game.manifest.configuration);
                }
                if let Some(sync) = &mut self.player.library_sync {
                    sync.changed_locally();
                }
                self.file_error = None;
                if let Some(id) = repair.start_state {
                    self.start_named_state(repair.game, id);
                } else if let Some(path) = repair.save {
                    self.load_catalog_save(repair.game, path, false);
                } else {
                    self.start_library_game(repair.game, None, repair.normal_boot);
                }
            }
            Err(error) => {
                repair.error = Some(format!(
                    "Could not save the configuration reference: {error}"
                ));
                self.player.missing_configuration = Some(repair);
            }
        }
    }
}
