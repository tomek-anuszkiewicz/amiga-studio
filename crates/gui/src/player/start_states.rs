//! Named start-state actions in the native player.

use super::native::Player;
use crate::game_library::{add_start_state, GameManifest, LibraryGame};
use crate::start_state_storage::StartStateTarget;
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
pub(super) struct PendingPromotion {
    edit: NameEdit,
    reply: async_channel::Receiver<Result<GameManifest, String>>,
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
        if self.editing_start_state_name() {
            return;
        }
        self.player.native.start_state_name = Some(NameEdit {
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
        self.player.native.start_state_name.is_some()
            || self.player.native.start_state_promotion.is_some()
    }

    pub(crate) fn complete_start_state_name(
        &mut self,
        ctx: &egui::Context,
        mut edit: NameEdit,
        confirm: bool,
    ) {
        if confirm {
            let name = edit.name.trim().to_owned();
            match &edit.action {
                NameAction::Promote {
                    directory,
                    game_id,
                    source,
                    quicksave,
                } => {
                    let (directory, game_id, source, quicksave) = (
                        directory.clone(),
                        game_id.clone(),
                        source.clone(),
                        *quicksave,
                    );
                    let (send, reply) = async_channel::bounded(1);
                    let ctx = ctx.clone();
                    blocking::unblock(move || {
                        let result =
                            add_start_state(&directory, &game_id, &source, quicksave, name);
                        let _ = send.try_send(result);
                        ctx.request_repaint();
                    })
                    .detach();
                    self.player.native.start_state_promotion =
                        Some(PendingPromotion { edit, reply });
                    return;
                }
                NameAction::Rename(target) => match target.rename(name) {
                    Ok(manifest) => {
                        self.start_state_collection_changed(&target.directory, &manifest);
                        return;
                    }
                    Err(error) => {
                        edit.error = Some(format!("Could not save the start state: {error}"))
                    }
                },
            }
        }
        self.player.native.start_state_name = Some(edit);
    }

    pub(crate) fn poll_start_state_promotion(&mut self) {
        let Some(pending) = &self.player.native.start_state_promotion else {
            return;
        };
        let result = match pending.reply.try_recv() {
            Ok(result) => result,
            Err(async_channel::TryRecvError::Empty) => return,
            Err(async_channel::TryRecvError::Closed) => {
                Err("Background start-state promotion stopped unexpectedly".into())
            }
        };
        let Some(PendingPromotion { mut edit, .. }) =
            self.player.native.start_state_promotion.take()
        else {
            return;
        };
        match result {
            Ok(manifest) => {
                if let NameAction::Promote { directory, .. } = edit.action {
                    self.start_state_collection_changed(&directory, &manifest);
                }
            }
            Err(error) => {
                edit.error = Some(format!("Could not save the start state: {error}"));
                self.player.native.start_state_name = Some(edit);
            }
        }
    }

    pub(crate) fn begin_start_state_rename(
        &mut self,
        game: &LibraryGame,
        id: String,
        name: String,
    ) {
        if self.editing_start_state_name() {
            return;
        }
        self.player.native.start_state_name = Some(NameEdit {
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
        let deadline = self.player.native.start_state_deletion_time() + UNDO_PERIOD;
        self.player
            .native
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
                self.open_library_game(game, Some(path), false);
            }
            Err(error) => {
                self.file_error = Some(format!("Could not load the start state: {error}"))
            }
        }
    }

    pub(crate) fn start_state_pending(&self, game: &LibraryGame, id: &str) -> bool {
        self.player
            .native
            .start_state_deletions
            .iter()
            .any(|pending| {
                pending.target.game_id == game.manifest.id
                    && pending.target.directory == game.directory
                    && pending.target.id == id
            })
    }

    pub(crate) fn finish_start_state_deletions(&mut self, closing: bool) -> bool {
        let now = self.player.native.start_state_deletion_time();
        if !closing
            && self
                .player
                .native
                .start_state_deletions
                .iter()
                .all(|pending| now < pending.deadline)
        {
            return true;
        }
        let mut errors = Vec::new();
        for pending in std::mem::take(&mut self.player.native.start_state_deletions) {
            if now < pending.deadline {
                self.player.native.start_state_deletions.push(pending);
                continue;
            }
            match pending.target.delete() {
                Ok(manifest) => {
                    self.start_state_collection_changed(&pending.target.directory, &manifest)
                }
                Err(error) => {
                    errors.push(format!("Could not delete {}: {error}", pending.label));
                    if let Some(sync) = &mut self.player.native.library_sync {
                        sync.changed_locally();
                    }
                }
            }
        }
        if errors.is_empty() {
            if closing {
                self.player.native.start_state_deletions.clear();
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
        for pending in &mut self.player.native.start_state_deletions {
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
            .native
            .library
            .games
            .iter_mut()
            .chain(self.player.native.active_game.iter_mut())
        {
            if game.directory == directory && game.manifest.id == manifest.id {
                game.manifest.start_states.clone_from(new_states);
            }
        }
        if let Some(game) = self.player.selected_entry() {
            if game.directory == directory && game.manifest.id == manifest.id {
                self.player
                    .native
                    .unavailable_start_states
                    .retain(|id, _| new_states.iter().any(|entry| &entry.id == id));
            }
        }
        if let Some(sync) = &mut self.player.native.library_sync {
            sync.changed_locally();
        }
    }
}
