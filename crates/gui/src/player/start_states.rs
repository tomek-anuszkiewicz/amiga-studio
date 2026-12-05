//! Named start-state actions in the native player.

use super::desktop::Player;
use crate::game_library::{add_start_state, GameManifest, LibraryGame};
use crate::start_state_storage::{self, StartStateTarget};
use crate::EmulatorApp;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const UNDO_PERIOD: Duration = Duration::from_secs(10);

pub(super) struct StartStateDeletionClock(Box<dyn FnMut() -> Instant + Send + Sync>);

impl Default for StartStateDeletionClock {
    fn default() -> Self {
        Self(Box::new(Instant::now))
    }
}

impl std::fmt::Debug for StartStateDeletionClock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StartStateDeletionClock")
            .finish_non_exhaustive()
    }
}

impl Player {
    pub(crate) fn set_start_state_deletion_clock(
        &mut self,
        now: impl FnMut() -> Instant + Send + Sync + 'static,
    ) {
        self.start_state_deletion_clock = StartStateDeletionClock(Box::new(now));
    }

    pub(crate) fn start_state_deletion_time(&mut self) -> Instant {
        (self.start_state_deletion_clock.0)()
    }
}

#[derive(Debug)]
pub struct NameEdit {
    action: NameAction,
    pub(crate) name: String,
    pub(crate) error: Option<String>,
    pub(crate) focus_name: bool,
}

impl NameEdit {
    pub(crate) fn is_promotion(&self) -> bool {
        matches!(self.action, NameAction::Promote { .. })
    }
}

#[derive(Debug)]
enum NameAction {
    Promote {
        directory: PathBuf,
        game_id: String,
        source: PathBuf,
        quicksave: bool,
    },
    Rename(StartStateTarget),
}

#[derive(Debug)]
pub struct PendingDeletion {
    target: StartStateTarget,
    pub(crate) label: String,
    pub(crate) deadline: Instant,
}

impl EmulatorApp {
    pub(crate) fn begin_start_state_promotion(
        &mut self,
        game: LibraryGame,
        source: PathBuf,
        quicksave: bool,
    ) {
        self.player.desktop.start_state_name = Some(NameEdit {
            action: NameAction::Promote {
                directory: game.directory,
                game_id: game.manifest.id,
                source,
                quicksave,
            },
            name: String::new(),
            error: None,
            focus_name: true,
        });
    }

    pub(crate) fn editing_start_state_name(&self) -> bool {
        self.player.desktop.start_state_name.is_some()
    }

    pub(crate) fn complete_start_state_name(&mut self, mut edit: NameEdit, confirm: bool) {
        if confirm {
            let name = edit.name.trim().to_owned();
            let (directory, result) = match &edit.action {
                NameAction::Promote {
                    directory,
                    game_id,
                    source,
                    quicksave,
                } => (
                    directory,
                    add_start_state(directory, game_id, source, *quicksave, name),
                ),
                NameAction::Rename(target) => (&target.directory, target.rename(name)),
            };
            match result {
                Ok(manifest) => {
                    self.start_state_collection_changed(directory, &manifest);
                    return;
                }
                Err(error) => edit.error = Some(format!("Could not save the start state: {error}")),
            }
        }
        self.player.desktop.start_state_name = Some(edit);
    }

    pub(crate) fn begin_start_state_rename(
        &mut self,
        game: &LibraryGame,
        id: String,
        name: String,
    ) {
        self.player.desktop.start_state_name = Some(NameEdit {
            action: NameAction::Rename(StartStateTarget::new(game, id)),
            name,
            error: None,
            focus_name: true,
        });
    }

    pub(crate) fn begin_start_state_deletion(
        &mut self,
        game: &LibraryGame,
        id: String,
        name: &str,
    ) {
        let deadline = self.player.desktop.start_state_deletion_time() + UNDO_PERIOD;
        self.player
            .desktop
            .start_state_deletions
            .push(PendingDeletion {
                target: StartStateTarget::new(game, id),
                label: format!("{} / {name}", game.manifest.title),
                deadline,
            });
    }

    pub(crate) fn start_named_state(&mut self, mut game: LibraryGame, id: String) {
        if self.start_state_pending(&game, &id) {
            self.file_error =
                Some("Undo the pending deletion before loading this start state".into());
            return;
        }
        game = match game.resolve_current() {
            Ok(current) => current,
            Err(error) => {
                self.file_error = Some(format!("Could not load the start state: {error}"));
                return;
            }
        };
        let target = StartStateTarget::new(&game, id);
        match target.resolve() {
            Ok((path, manifest)) => {
                game.manifest = manifest;
                if self.prompt_for_missing_configuration(&game, Some(&path), false) {
                    // Verify the file before offering to write a replacement configuration reference.
                    if let Err(error) =
                        crate::game_library::read_associated_save(&path, &game.manifest)
                    {
                        self.player.desktop.missing_configuration = None;
                        self.file_error = Some(format!("Could not load the start state: {error}"));
                    } else if let Some(repair) = &mut self.player.desktop.missing_configuration {
                        repair.start_state = Some(target.id);
                    }
                } else {
                    self.open_library_game(game, Some(path), false, false);
                }
            }
            Err(error) => {
                self.file_error = Some(format!("Could not load the start state: {error}"))
            }
        }
    }

    pub(crate) fn start_state_pending(&self, game: &LibraryGame, id: &str) -> bool {
        self.player
            .desktop
            .start_state_deletions
            .iter()
            .any(|pending| {
                pending.target.game_id == game.manifest.id
                    && pending.target.directory == game.directory
                    && pending.target.id == id
            })
    }

    pub(crate) fn finish_start_state_deletions(&mut self, closing: bool) -> bool {
        let now = self.player.desktop.start_state_deletion_time();
        if !closing
            && self
                .player
                .desktop
                .start_state_deletions
                .iter()
                .all(|pending| now < pending.deadline)
        {
            return true;
        }
        let mut errors = Vec::new();
        for pending in std::mem::take(&mut self.player.desktop.start_state_deletions) {
            if now < pending.deadline {
                self.player.desktop.start_state_deletions.push(pending);
                continue;
            }
            match pending.target.delete() {
                Ok(manifest) => {
                    self.start_state_collection_changed(&pending.target.directory, &manifest)
                }
                Err(error) => {
                    errors.push(format!("Could not delete {}: {error}", pending.label));
                    if let Some(sync) = &mut self.player.desktop.library_sync {
                        sync.changed_locally();
                    }
                }
            }
        }
        if errors.is_empty() {
            if closing {
                self.player.desktop.start_state_deletions.clear();
            }
            true
        } else {
            self.file_error = Some(errors.join("\n"));
            false
        }
    }

    pub(crate) fn relocate_start_state_deletions(
        &mut self,
        original: &LibraryGame,
        game: &LibraryGame,
    ) {
        for pending in &mut self.player.desktop.start_state_deletions {
            if pending.target.game_id == original.manifest.id
                && pending.target.directory == original.directory
            {
                pending.target.directory.clone_from(&game.directory);
            }
        }
    }

    fn start_state_collection_changed(&mut self, directory: &Path, manifest: &GameManifest) {
        let new_states = &manifest.start_states;
        for game in self
            .player
            .desktop
            .library
            .games
            .iter_mut()
            .chain(self.player.desktop.active_game.iter_mut())
        {
            if game.directory == directory && game.manifest.id == manifest.id {
                game.manifest.start_states.clone_from(new_states);
            }
        }
        if let Some(game) = self.player.selected_entry() {
            if game.directory == directory && game.manifest.id == manifest.id {
                self.player.desktop.unavailable_start_states =
                    start_state_storage::unavailable(game);
            }
        }
        if let Some(sync) = &mut self.player.desktop.library_sync {
            sync.changed_locally();
        }
    }
}
