//! Browser Player startup and configuration loading.

use super::EmulatorApp;
use crate::app_host::AppHost;
use crate::host_owner::MachineOwner;
use crate::player::PlayerScreen;
use crate::player_config::{ConfigurationCatalog, CONFIG_STORAGE_KEY};

pub const APPLICATION_TITLE: &str = "Amiga 500 Player";

impl Default for EmulatorApp {
    fn default() -> Self {
        let host = AppHost::new(MachineOwner::new(Self::initial_machine()));
        Self::with_defaults(host)
    }
}

impl EmulatorApp {
    /// Initializes the application from the host creation context.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut app = Self::default();
        let zoom = cc.egui_ctx.zoom_factor();
        app.game_appearance.zoom_factor = zoom;
        if let Some(storage) = cc.storage {
            app.load_battery(storage);
            app.load_preferences(storage, zoom);
            if let Some(mut catalog) =
                eframe::get_value::<ConfigurationCatalog>(storage, CONFIG_STORAGE_KEY)
            {
                app.player.settings_dirty |= catalog.introduce_keyboard_presets();
                app.player.catalog = catalog;
            }
        }
        app.player.screen = PlayerScreen::Setup;
        app.initialize_appearance(&cc.egui_ctx);
        app
    }
}
