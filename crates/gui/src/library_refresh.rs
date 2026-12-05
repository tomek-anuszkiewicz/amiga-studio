//! Coordinates native library scans and applies the current listing to the frontend.

mod discovery;
pub mod watch;

use crate::game_library::{self, GameLibrary, LibraryGame, SaveCatalog};
use async_channel::Receiver;
use discovery::{Discovery, SaveReadTarget, SelectedGameDetails};
use std::path::{Path, PathBuf};
use std::time::Instant;
use watch::{LibraryRefreshSchedule, Watch};

#[derive(Debug)]
struct Scan {
    revision: u64,
    watch: Option<Watch>,
    discovery: Result<Discovery, String>,
}

#[derive(Debug)]
pub(crate) struct NativeLibrary {
    setting: PathBuf,
    pub root: PathBuf,
    canonical_root: Option<PathBuf>,
    schedule: LibraryRefreshSchedule,
    watch: Option<Watch>,
    job: Option<Receiver<Scan>>,
    pub read_error: Option<String>,
    runtime_error: Option<String>,
    revision: u64,
}

impl NativeLibrary {
    fn new(setting: PathBuf) -> Self {
        let (root, read_error) = match std::path::absolute(&setting) {
            Ok(root) => (root, None),
            Err(error) => (setting.clone(), Some(error.to_string())),
        };
        Self {
            setting,
            root,
            canonical_root: None,
            schedule: LibraryRefreshSchedule::default(),
            watch: None,
            job: None,
            read_error,
            runtime_error: None,
            revision: 0,
        }
    }

    pub(crate) fn warning(&self) -> Option<&str> {
        self.runtime_error
            .as_deref()
            .or_else(|| self.watch.as_ref()?.warning())
    }

    pub(crate) fn reconciling(&self) -> bool {
        self.schedule.needs_rescan() || (self.watch.is_none() && self.job.is_some())
    }

    pub(crate) fn writable(&self) -> bool {
        self.read_error.is_none()
            && self
                .watch
                .as_ref()
                .is_some_and(|watch| watch.write_error().is_none())
    }

    pub(crate) fn write_error(&self) -> Option<&str> {
        self.watch.as_ref()?.write_error()
    }

    pub(crate) fn owns_game(&self, game: &LibraryGame) -> bool {
        self.owns_game_directory(&game.directory)
    }

    pub(crate) fn owns_game_directory(&self, directory: &Path) -> bool {
        directory
            .parent()
            .and_then(|parent| std::path::absolute(parent).ok())
            .is_some_and(|parent| {
                parent == self.root || self.canonical_root.as_ref() == Some(&parent)
            })
    }

    pub(crate) fn changed_locally(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        let _ = self.schedule.notifications().changed();
    }

    fn scan(
        &mut self,
        ctx: &egui::Context,
        rebind: bool,
        selected: Option<String>,
        active: Option<&LibraryGame>,
    ) {
        let (sender, receiver) = async_channel::bounded(1);
        self.job = Some(receiver);
        let root = self.root.clone();
        let revision = self.revision;
        let active = active
            .filter(|game| self.owns_game(game))
            .map(SaveReadTarget::from);
        let ctx = ctx.clone();
        let notifications = self.schedule.notifications();
        let old_watch = rebind.then(|| self.watch.take()).flatten();
        blocking::unblock(move || {
            if let Some(watch) = old_watch {
                watch.close();
            }
            if sender.is_closed() {
                return;
            }
            let watch = rebind.then(|| Watch::attach(&root, notifications, ctx.clone()));
            let discovery = Discovery::read(&root, selected, active);
            if sender
                .try_send(Scan {
                    revision,
                    watch,
                    discovery,
                })
                .is_ok()
            {
                ctx.request_repaint();
            }
        })
        .detach();
    }

    fn poll(
        &mut self,
        ctx: &egui::Context,
        selected: Option<String>,
        active: Option<&LibraryGame>,
    ) -> Option<Result<Discovery, String>> {
        let now = Instant::now();
        self.schedule.receive(now);
        let error_now = self.schedule.take_error();
        if let Some(error) = &error_now {
            self.runtime_error = Some(error.clone());
        }

        let mut completed = None;
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(scan) => {
                    self.job = None;
                    if let Some(watch) = scan.watch {
                        self.watch = Some(watch);
                    }
                    if !self.schedule.needs_rescan() && scan.revision == self.revision {
                        if scan.discovery.is_ok() && error_now.is_none() {
                            self.runtime_error = None;
                        }
                        completed = Some(scan.discovery);
                    }
                }
                Err(async_channel::TryRecvError::Empty) => {}
                Err(async_channel::TryRecvError::Closed) => {
                    self.job = None;
                    completed = Some(Err("Background discovery stopped unexpectedly".into()));
                }
            }
        }
        if self.job.is_none() {
            if let Some(rebind) = self.schedule.take_ready(now) {
                self.scan(ctx, rebind, selected, active);
            } else if let Some(deadline) = self.schedule.deadline() {
                ctx.request_repaint_after(deadline.saturating_duration_since(now));
            }
        }
        completed
    }
}

impl crate::player::PlayerState {
    pub(crate) fn clear_library_listing(&mut self) {
        self.desktop.library = GameLibrary::default();
        self.desktop.selected_game = None;
        self.set_selected_details(None);
        self.desktop.library_editor = None;
        self.desktop.missing_configuration = None;
    }

    pub(crate) fn selected_entry(&self) -> Option<&crate::game_library::LibraryGame> {
        let id = self.desktop.selected_game.as_ref()?;
        self.desktop
            .library
            .games
            .iter()
            .find(|game| &game.manifest.id == id)
    }

    fn set_selected_details(&mut self, details: Option<SelectedGameDetails>) {
        self.desktop.save_catalog.times.changed();
        let (saves, unavailable_start_states) = details.map_or_else(
            || (Ok(SaveCatalog::default()), Default::default()),
            |details| (details.saves, details.unavailable_start_states),
        );
        self.desktop.unavailable_start_states = unavailable_start_states;
        match saves {
            Ok(saves) => {
                self.desktop.selected_saves = saves.entries;
                self.desktop.selected_save_error = saves.warning;
            }
            Err(error) => {
                self.desktop.selected_saves.clear();
                self.desktop.selected_save_error = Some(error);
            }
        }
    }

    pub(crate) fn set_session_saves(&mut self, result: Result<SaveCatalog, String>) {
        self.desktop.save_catalog.times.changed();
        match result {
            Ok(saves) => {
                self.desktop.saves = saves.entries;
                self.desktop.session_save_error = saves.warning;
            }
            Err(error) => {
                self.desktop.saves.clear();
                self.desktop.session_save_error = Some(error);
            }
        }
    }

    pub(crate) fn refresh_selected_game_details(&mut self) {
        let details = self.selected_entry().map(SelectedGameDetails::read);
        self.set_selected_details(details);
    }
}

impl crate::EmulatorApp {
    pub(crate) fn refresh_player_saves(&mut self) {
        if let Some(game) = &self.player.desktop.active_game {
            let saves = game_library::saves(game);
            self.player.set_session_saves(saves);
        }
    }

    pub(crate) fn poll_library(&mut self, ctx: &egui::Context) {
        if self.closing {
            self.player.desktop.library_sync = None;
            return;
        }
        let setting = self.player.desktop.library_root.as_ref();
        let watched = self
            .player
            .desktop
            .library_sync
            .as_ref()
            .map(|sync| &sync.setting);
        if watched != setting {
            let setting = setting.cloned();
            if self.player.desktop.library_sync.take().is_some() {
                self.player.clear_library_listing();
            }
            if let Some(setting) = setting {
                let mut sync = NativeLibrary::new(setting);
                if sync.read_error.is_none() {
                    sync.scan(
                        ctx,
                        true,
                        self.player.desktop.selected_game.clone(),
                        self.player.desktop.active_game.as_ref(),
                    );
                }
                self.player.desktop.library_sync = Some(sync);
            }
            return;
        }
        let selection = self.player.desktop.selected_game.clone();
        let active = self.player.desktop.active_game.as_ref();
        let Some(sync) = &mut self.player.desktop.library_sync else {
            return;
        };
        match sync.poll(ctx, selection, active) {
            Some(Ok(discovered)) => {
                sync.read_error = None;
                sync.canonical_root = discovered.canonical_root;
                self.player.desktop.library = discovered.library;
                self.reconcile_library_catalog(discovered.catalog, ctx);
                self.install_kickstarts(discovered.kickstarts);
                match discovered.selected {
                    Some((id, details))
                        if self.player.desktop.selected_game.as_ref() == Some(&id) =>
                    {
                        self.player.set_selected_details(Some(details));
                    }
                    _ if self.player.selected_entry().is_some() => {
                        // The player picked another entry while discovery was in flight.
                        if let Some(sync) = &self.player.desktop.library_sync {
                            if sync.schedule.notifications().changed() {
                                ctx.request_repaint();
                            }
                        }
                    }
                    _ => self.player.set_selected_details(None),
                }
                if let Some(details) = discovered.active {
                    if self
                        .player
                        .desktop
                        .active_game
                        .as_ref()
                        .is_some_and(|game| details.target.matches(game))
                    {
                        if self.player.busy {
                            if let Some(sync) = &mut self.player.desktop.library_sync {
                                if sync.schedule.notifications().changed() {
                                    ctx.request_repaint();
                                }
                            }
                            return;
                        }
                        if let Some(game) = &details.game {
                            self.apply_active_library_game(game, ctx);
                        }
                        self.player.set_session_saves(details.saves);
                    }
                }
            }
            Some(Err(error)) => {
                sync.read_error = Some(error);
                self.player.desktop.library = GameLibrary::default();
                self.player.set_selected_details(None);
            }
            None => {}
        }
    }
}
