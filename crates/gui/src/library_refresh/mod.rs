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

#[derive(Debug, Default)]
pub(crate) struct SaveDetailsReads {
    selected_target: Option<SaveReadTarget>,
    selected: Option<SaveDetailsRead<SelectedGameDetails>>,
    session: Option<SaveDetailsRead<Result<SaveCatalog, String>>>,
}

impl SaveDetailsReads {
    pub(crate) fn pending(&self, active: bool) -> bool {
        if active {
            self.session.is_some()
        } else {
            self.selected.is_some()
        }
    }
}

#[derive(Debug)]
struct SaveDetailsRead<T> {
    target: SaveReadTarget,
    reply: Receiver<T>,
}

impl<T: Send + 'static> SaveDetailsRead<T> {
    fn start(game: LibraryGame, read: fn(&LibraryGame) -> T) -> Self {
        let target = SaveReadTarget::from(&game);
        let (send, reply) = async_channel::bounded(1);
        blocking::unblock(move || {
            let _ = send.try_send(read(&game));
        })
        .detach();
        Self { target, reply }
    }

    fn poll(read: &mut Option<Self>, ctx: &egui::Context) -> Option<(SaveReadTarget, T)> {
        let pending = read.as_ref()?;
        match pending.reply.try_recv() {
            Ok(result) => read.take().map(|pending| (pending.target, result)),
            Err(async_channel::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(10));
                None
            }
            Err(async_channel::TryRecvError::Closed) => {
                *read = None;
                None
            }
        }
    }
}

impl crate::player::PlayerState {
    pub(crate) fn clear_library_listing(&mut self) {
        self.native.library = GameLibrary::default();
        self.native.selected_game = None;
        self.native.save_details.selected = None;
        self.native.save_details.selected_target = None;
        self.set_selected_details(None);
        self.native.library_editor = None;
    }

    pub(crate) fn selected_entry(&self) -> Option<&crate::game_library::LibraryGame> {
        let id = self.native.selected_game.as_ref()?;
        self.native
            .library
            .games
            .iter()
            .find(|game| &game.manifest.id == id)
    }

    fn set_selected_details(&mut self, details: Option<SelectedGameDetails>) {
        self.native.save_catalog.times.changed();
        let (saves, unavailable_start_states) = details.map_or_else(
            || (Ok(SaveCatalog::default()), Default::default()),
            |details| (details.saves, details.unavailable_start_states),
        );
        self.native.unavailable_start_states = unavailable_start_states;
        match saves {
            Ok(saves) => {
                self.native.selected_saves = saves.entries;
                self.native.selected_save_error = saves.warning;
            }
            Err(error) => {
                self.native.selected_saves.clear();
                self.native.selected_save_error = Some(error);
            }
        }
    }

    pub(crate) fn set_session_saves(&mut self, result: Result<SaveCatalog, String>) {
        self.native.save_catalog.times.changed();
        match result {
            Ok(saves) => {
                self.native.saves = saves.entries;
                self.native.session_save_error = saves.warning;
            }
            Err(error) => {
                self.native.saves.clear();
                self.native.session_save_error = Some(error);
            }
        }
    }

    pub(crate) fn refresh_selected_game_details(&mut self) {
        let game = self.selected_entry().cloned();
        let target = game.as_ref().map(SaveReadTarget::from);
        let same_entry = self
            .native
            .save_details
            .selected_target
            .as_ref()
            .zip(target.as_ref())
            .is_some_and(|(previous, current)| previous.same_entry(current));
        if !same_entry {
            self.set_selected_details(None);
        }
        self.native.save_details.selected_target = target;
        self.native.save_details.selected =
            game.map(|game| SaveDetailsRead::start(game, SelectedGameDetails::read));
    }
}

impl crate::EmulatorApp {
    pub(crate) fn refresh_player_saves(&mut self) {
        self.player.native.save_details.session = self
            .player
            .native
            .active_game
            .clone()
            .map(|game| SaveDetailsRead::start(game, game_library::saves));
    }

    fn poll_save_details(&mut self, ctx: &egui::Context) {
        if let Some((target, selected)) =
            SaveDetailsRead::poll(&mut self.player.native.save_details.selected, ctx)
        {
            if self
                .player
                .selected_entry()
                .is_some_and(|game| target.matches(game))
            {
                self.player.set_selected_details(Some(selected));
            }
        }
        if let Some((target, session)) =
            SaveDetailsRead::poll(&mut self.player.native.save_details.session, ctx)
        {
            if self
                .player
                .native
                .active_game
                .as_ref()
                .is_some_and(|game| target.matches(game))
            {
                self.player.set_session_saves(session);
            }
        }
    }

    pub(crate) fn poll_library(&mut self, ctx: &egui::Context) {
        if self.closing {
            self.player.native.library_sync = None;
            return;
        }
        self.poll_save_details(ctx);
        let setting = self.player.native.library_root.as_ref();
        let watched = self
            .player
            .native
            .library_sync
            .as_ref()
            .map(|sync| &sync.setting);
        if watched != setting {
            let setting = setting.cloned();
            if self.player.native.library_sync.take().is_some() {
                self.player.clear_library_listing();
            }
            if let Some(setting) = setting {
                let mut sync = NativeLibrary::new(setting);
                if sync.read_error.is_none() {
                    sync.scan(
                        ctx,
                        true,
                        self.player.native.selected_game.clone(),
                        self.player.native.active_game.as_ref(),
                    );
                }
                self.player.native.library_sync = Some(sync);
            }
            return;
        }
        let selection = self.player.native.selected_game.clone();
        let active = self.player.native.active_game.as_ref();
        let Some(sync) = &mut self.player.native.library_sync else {
            return;
        };
        match sync.poll(ctx, selection, active) {
            Some(Ok(discovered)) => {
                sync.read_error = None;
                sync.canonical_root = discovered.canonical_root;
                self.player.native.library = discovered.library;
                self.reconcile_library_catalog(discovered.catalog, ctx);
                self.install_kickstarts(discovered.kickstarts);
                match discovered.selected {
                    Some((id, details))
                        if self.player.native.selected_game.as_ref() == Some(&id) =>
                    {
                        if self.player.native.save_details.selected.is_none() {
                            self.player.native.save_details.selected_target =
                                self.player.selected_entry().map(SaveReadTarget::from);
                            self.player.set_selected_details(Some(details));
                        }
                    }
                    _ if self.player.selected_entry().is_some() => {
                        // The player picked another entry while discovery was in flight.
                        if let Some(sync) = &self.player.native.library_sync {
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
                        .native
                        .active_game
                        .as_ref()
                        .is_some_and(|game| details.target.matches(game))
                    {
                        if self.player.busy {
                            if let Some(sync) = &mut self.player.native.library_sync {
                                if sync.schedule.notifications().changed() {
                                    ctx.request_repaint();
                                }
                            }
                            return;
                        }
                        if let Some(game) = &details.game {
                            self.apply_active_library_game(game, ctx);
                        }
                        if self.player.native.save_details.session.is_none() {
                            self.player.set_session_saves(details.saves);
                        }
                    }
                }
            }
            Some(Err(error)) => {
                sync.read_error = Some(error);
                self.player.native.library = GameLibrary::default();
                self.player.set_selected_details(None);
            }
            None => {}
        }
    }
}
