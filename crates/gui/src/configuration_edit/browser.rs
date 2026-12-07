//! Browser configuration edits use the application settings store.

use super::ConfigurationEdit;
use crate::host_commands::HostValue;
use crate::player::{PlayerScreen, PlayerState, PlayerView};
use crate::EmulatorApp;

#[derive(Debug)]
pub struct Transaction {
    pub(crate) persisted: bool,
}

impl Transaction {
    pub(super) fn origin_view(&self) -> PlayerView {
        PlayerView
    }

    pub(super) fn destination_view(&self, _destination: Option<PlayerScreen>) -> PlayerView {
        PlayerView
    }

    pub(super) fn clear_destination(&mut self) {}
}

impl ConfigurationEdit {
    pub(crate) fn library_changed(&self, _player: &PlayerState) -> bool {
        false
    }

    pub(super) fn complete_configuration_rollback(
        &mut self,
        _result: &Result<HostValue, String>,
    ) -> bool {
        false
    }

    pub(super) fn configuration_ports_applied(&mut self) {}

    pub(super) fn discard_configuration_write(&mut self) {}

    pub(super) fn configuration_owner_unavailable(&mut self) -> String {
        "The machine owner is unavailable".into()
    }
}

impl EmulatorApp {
    pub(super) fn begin_configuration_transaction(&self) -> Transaction {
        Transaction { persisted: false }
    }

    pub(super) fn restore_configuration_view(&mut self, _mode: PlayerView) {}

    pub(super) fn reload_configuration_transaction(&self, _transaction: &mut Transaction) {}

    pub(super) fn precheck_configuration_save(&mut self) -> bool {
        !self.player.busy && !self.host.storage_exhausted() && !self.player.browser.overlap
    }

    pub(super) fn prepare_configuration_write(&mut self) -> bool {
        if let Some(editor) = &mut self.player.editor {
            if std::mem::take(&mut editor.transaction.persisted) {
                return true;
            }
        }
        match self.save_package_preferences() {
            Ok(()) => {
                if let Some(editor) = &mut self.player.editor {
                    editor.saving = true;
                }
            }
            Err(error) => self.configuration_error(error),
        }
        false
    }

    pub(super) fn publish_configuration_write(
        &mut self,
        editor: ConfigurationEdit,
    ) -> Option<ConfigurationEdit> {
        Some(editor)
    }
}
