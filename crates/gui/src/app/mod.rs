//! Central EmulatorApp Orchestrator (Pure View & Presentation Layer)
//!
//! Owns the UI state, themes, and views, delegating machine execution orchestration
//! to the resident machine owner.

#[cfg(not(target_arch = "wasm32"))]
use crate::file_actions::FilePicker;
use crate::host_commands::HostCommand;
use crate::layout::{game::GameTexture, help::Help};
use crate::runtime::AppHost;
#[cfg(not(target_arch = "wasm32"))]
use crate::{host_commands::ViewMode, layout::studio::StudioView};

mod frame;
mod lifecycle;
pub(crate) mod preferences;
use preferences::AppliedAppearance;
pub use preferences::{UserPreferences, ViewAppearance};
#[cfg(not(target_arch = "wasm32"))]
mod screenshot;

#[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
#[path = "../../tests/support/native_e2e_library.rs"]
mod native_e2e_library;

#[cfg_attr(target_arch = "wasm32", path = "browser/startup.rs")]
#[cfg_attr(not(target_arch = "wasm32"), path = "native/startup.rs")]
mod startup;

#[cfg(not(target_arch = "wasm32"))]
pub use startup::APPLICATION_ID;
pub use startup::APPLICATION_TITLE;

pub(crate) const RTC_BATTERY_STORAGE_KEY: &str = "rtc_battery";

/// Central Amiga 500 Emulator GUI Application (View Layer)
#[derive(Debug)]
pub struct EmulatorApp {
    /// GUI-owned command handle and retained inspection data.
    pub host: Box<AppHost>,
    pub(crate) game_texture: GameTexture,
    #[cfg(not(target_arch = "wasm32"))]
    pub studio: StudioView,
    pub player: Box<crate::player::PlayerState>,
    #[cfg(feature = "fps-benchmark")]
    pub(crate) game_fps: Option<Box<crate::session::GameFps>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) file_picker: FilePicker,

    // UI Configuration & Themes
    pub game_appearance: ViewAppearance,
    #[cfg(not(target_arch = "wasm32"))]
    pub view_mode: ViewMode,
    pub(crate) help: Help,
    applied_appearance: Option<AppliedAppearance>,
    startup_egui_theme: Option<egui::Theme>,

    // File feedback
    pub file_error: Option<String>,
    pub toast_message: Option<(String, usize)>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) closing: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) close_ready: bool,
}

impl EmulatorApp {
    fn with_defaults(host: AppHost) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let view_mode = host.status.view;
        Self {
            host: Box::new(host),
            game_texture: GameTexture::default(),
            #[cfg(not(target_arch = "wasm32"))]
            studio: StudioView::default(),
            player: Default::default(),
            #[cfg(feature = "fps-benchmark")]
            game_fps: None,
            #[cfg(not(target_arch = "wasm32"))]
            file_picker: FilePicker::default(),
            game_appearance: ViewAppearance::default(),
            #[cfg(not(target_arch = "wasm32"))]
            view_mode,
            help: Help::default(),
            applied_appearance: None,
            startup_egui_theme: None,
            file_error: None,
            toast_message: None,
            #[cfg(not(target_arch = "wasm32"))]
            closing: false,
            #[cfg(not(target_arch = "wasm32"))]
            close_ready: false,
        }
    }

    pub(crate) fn toggle_run(&mut self) {
        self.host.queue(if self.host.status.running {
            HostCommand::Pause
        } else {
            HostCommand::Run
        });
    }

    fn load_battery(&mut self, storage: &dyn eframe::Storage) {
        if let Some(battery) = eframe::get_value(storage, RTC_BATTERY_STORAGE_KEY) {
            self.host.load_startup_battery(battery);
        }
    }

    fn load_preferences(&mut self, storage: &dyn eframe::Storage, zoom: f32) {
        if let Some(prefs) = UserPreferences::load(storage, zoom) {
            self.apply_preferences(&prefs);
        }
    }

    fn initialize_appearance(&mut self, ctx: &egui::Context) {
        self.startup_egui_theme = Some(ctx.theme());
        self.game_appearance.theme.apply(ctx);
        ctx.set_zoom_factor(self.game_appearance.zoom_factor);
        self.sync_session_title(ctx);
    }
}
