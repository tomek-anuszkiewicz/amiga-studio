//! Desktop profile publication, rollback and navigation within the live session.

use super::ConfigurationEdit;
use crate::app_host::HostEffect;
use crate::host_commands::{HostCommand, HostValue};
use crate::player::{PlayerScreen, PlayerState};
use crate::{EmulatorApp, ViewMode};
use std::path::PathBuf;

#[derive(Debug)]
pub struct Transaction {
    pub library_root: Option<PathBuf>,
    source: Option<Vec<u8>>,
    write: Option<crate::library_catalog::CatalogWrite>,
    owner_applied: bool,
    rollback_error: Option<String>,
    pub(crate) deletion: Option<crate::configuration_delete::ConfigurationDeletion>,
    origin_mode: ViewMode,
    destination_developer: bool,
}

impl Transaction {
    pub(super) fn origin_view(&self) -> ViewMode {
        self.origin_mode
    }

    pub(super) fn clear_destination(&mut self) {
        self.destination_developer = false;
    }

    pub(super) fn destination_view(&self, destination: Option<PlayerScreen>) -> ViewMode {
        if self.destination_developer {
            ViewMode::Developer
        } else if destination.is_some() {
            ViewMode::ScreenOnly
        } else {
            self.origin_mode
        }
    }
}

impl ConfigurationEdit {
    pub(crate) fn defer_entering_studio(&mut self) {
        self.desktop.destination_developer = true;
    }

    pub(crate) fn library_changed(&self, player: &PlayerState) -> bool {
        self.desktop.library_root != player.desktop.library_root
    }

    pub(super) fn complete_configuration_rollback(
        &mut self,
        result: &Result<HostValue, String>,
    ) -> bool {
        let Some(error) = self.desktop.rollback_error.take() else {
            return false;
        };
        self.saving = false;
        self.error = Some(match result {
            Ok(_) => error,
            Err(owner) => format!("{error}. Previous machine ports could not be restored: {owner}"),
        });
        true
    }

    pub(super) fn configuration_ports_applied(&mut self) {
        self.desktop.owner_applied = true;
    }

    pub(super) fn discard_configuration_write(&mut self) {
        self.desktop.write = None;
    }

    pub(super) fn configuration_owner_unavailable(&mut self) -> String {
        self.discard_configuration_write();
        let error = "The machine owner is unavailable";
        match self.desktop.rollback_error.take() {
            Some(save) => format!("{save}. {error}"),
            None => error.into(),
        }
    }
}

impl EmulatorApp {
    pub(super) fn begin_configuration_transaction(&self) -> Transaction {
        Transaction {
            library_root: self.player.desktop.library_root.clone(),
            source: self.player.desktop.catalog_source.clone(),
            write: None,
            owner_applied: false,
            rollback_error: None,
            deletion: None,
            origin_mode: self.view_mode,
            destination_developer: false,
        }
    }

    pub(super) fn restore_configuration_view(&mut self, mode: ViewMode) {
        self.set_view_mode(mode);
    }

    pub(super) fn reload_configuration_transaction(&self, transaction: &mut Transaction) {
        transaction.library_root = self.player.desktop.library_root.clone();
        transaction.source = self.player.desktop.catalog_source.clone();
        transaction.write = None;
        transaction.owner_applied = false;
        transaction.rollback_error = None;
        transaction.deletion = None;
    }

    pub(super) fn precheck_configuration_save(&mut self) -> bool {
        let Some(editor) = &self.player.editor else {
            return false;
        };
        if editor.desktop.library_root != self.player.desktop.library_root {
            self.save_library_root_edit();
            return false;
        }
        if editor.catalog != editor.baseline && !self.player.library_available() {
            let error = self.player.desktop.library_error.as_ref().map_or_else(
                || "Choose an accessible library directory before saving profiles".into(),
                |error| format!("Could not prepare configuration save: {error}"),
            );
            self.configuration_error(error);
            return false;
        }
        true
    }

    pub(super) fn prepare_configuration_write(&mut self) -> bool {
        let Some(editor) = &mut self.player.editor else {
            return false;
        };
        let write = if !crate::library_catalog::same_profiles(&editor.catalog, &editor.baseline) {
            let Some(root) = &self.player.desktop.library_root else {
                return false;
            };
            match crate::library_catalog::CatalogWrite::prepare(
                root,
                editor.desktop.source.as_deref(),
                &editor.catalog,
            ) {
                Ok(write) => Some(write),
                Err(error) => {
                    self.configuration_error(format!(
                        "Could not prepare configuration save: {error}"
                    ));
                    return false;
                }
            }
        } else {
            None
        };
        if editor.desktop.source != self.player.desktop.catalog_source {
            self.configuration_error(
                "Configurations changed on disk. Reopen Configurations before saving.".into(),
            );
            return false;
        }
        editor.desktop.write = write;
        true
    }

    pub(super) fn publish_configuration_write(
        &mut self,
        mut editor: ConfigurationEdit,
    ) -> Option<ConfigurationEdit> {
        if let Some(write) = editor.desktop.write.take() {
            match write.publish() {
                Ok(source) => {
                    self.player.desktop.catalog_source = Some(source);
                    if let Some(sync) = &mut self.player.desktop.library_sync {
                        sync.changed_locally();
                    }
                }
                Err(error) => {
                    self.fail_catalog_publication(editor, error);
                    return None;
                }
            }
        }
        Some(editor)
    }

    fn save_library_root_edit(&mut self) {
        let Some(editor) = &self.player.editor else {
            return;
        };
        if !crate::library_catalog::same_profiles(&editor.catalog, &editor.baseline) {
            self.configuration_error("Finish or discard your profile edits before switching libraries. Use Keep current directory to save them here.".into());
            return;
        }
        let target = editor
            .desktop
            .library_root
            .as_ref()
            .ok_or_else(|| "Choose a library directory".to_string())
            .and_then(|root| {
                crate::library_catalog::open(root, "")
                    .map(|(catalog, source)| (root.clone(), catalog, source))
            });
        match target {
            Ok((root, catalog, source)) => {
                if let Some(editor) = self.player.editor.take() {
                    self.commit_library_root(root, catalog, source);
                    self.finish_configuration_navigation(editor);
                }
            }
            Err(error) => self.configuration_error(error),
        }
    }

    fn fail_catalog_publication(&mut self, mut editor: ConfigurationEdit, error: String) {
        let error = format!("Could not save configurations: {error}");
        editor.ready = false;
        if let Some(active) = self
            .player
            .active_configuration
            .as_ref()
            .filter(|_| editor.desktop.owner_applied)
        {
            editor.desktop.rollback_error = Some(error);
            self.host.queue_effect(
                HostCommand::ReconfigurePorts(
                    active.controls.ports.each_ref().map(|port| port.device),
                ),
                HostEffect::Configuration,
            );
        } else {
            editor.saving = false;
            editor.error = Some(error);
        }
        editor.desktop.owner_applied = false;
        self.player.editor = Some(editor);
    }

    pub(crate) fn configuration_deletion_allowed(&self) -> bool {
        self.player.library_available()
            && self.player.editor.as_ref().is_some_and(|editor| {
                !editor.saving
                    && editor.desktop.library_root == self.player.desktop.library_root
                    && editor.desktop.source == self.player.desktop.catalog_source
                    && crate::library_catalog::same_profiles(&editor.catalog, &editor.baseline)
                    && editor.catalog.selected().is_some()
            })
    }

    pub(crate) fn refresh_clean_configuration_draft(&mut self, ctx: &egui::Context) {
        if let Some(editor) = self.player.editor.as_mut().filter(|editor| {
            !editor.saving
                && editor.desktop.deletion.is_none()
                && editor.desktop.library_root == self.player.desktop.library_root
                && editor.catalog == editor.baseline
        }) {
            if editor.recording.is_some() {
                crate::configuration_bindings::finish_recording(editor, ctx);
            }
            self.reload_configuration_draft();
        }
    }

    pub(crate) fn reload_configuration_draft(&mut self) {
        if let Some(editor) = &mut self.player.editor {
            editor.catalog = self.player.catalog.clone();
            editor.baseline = self.player.catalog.clone();
            editor.desktop.source = self.player.desktop.catalog_source.clone();
        }
    }
}
