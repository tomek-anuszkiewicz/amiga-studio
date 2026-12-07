//! Framework persistence and update entry points.

use crate::app::{EmulatorApp, RTC_BATTERY_STORAGE_KEY};

impl eframe::App for EmulatorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.update_ui(ui);
        #[cfg(feature = "fps-benchmark")]
        crate::session::update(self, ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        if self.player.settings_dirty {
            if let Some(storage) = _frame.storage_mut() {
                self.persist_player_settings(storage);
                storage.flush();
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        #[cfg(not(target_arch = "wasm32"))]
        self.persist_player_settings(storage);
        eframe::set_value(storage, RTC_BATTERY_STORAGE_KEY, &self.host.status.battery);
        eframe::set_value(storage, eframe::APP_KEY, &self.preferences());
    }

    fn persist_egui_memory(&self) -> bool {
        true
    }
}

impl EmulatorApp {
    #[cfg(not(target_arch = "wasm32"))]
    fn persist_player_settings(&mut self, storage: &mut dyn eframe::Storage) {
        self.file_picker.persist_history(storage);
        if self.player.native.library_root.is_some() || self.player.native.migration_error.is_none()
        {
            use crate::library_catalog::{NativePlayerSettings, SETTINGS_KEY};
            eframe::set_value(
                storage,
                SETTINGS_KEY,
                &NativePlayerSettings {
                    root: self.player.native.library_root.clone(),
                    selected: self.player.catalog.selected.clone(),
                    migrated_legacy: self.player.native.migrated_legacy,
                },
            );
        }
        self.player.settings_dirty = false;
    }
}
