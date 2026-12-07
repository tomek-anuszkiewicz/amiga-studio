//! Native application startup and view selection.

use super::EmulatorApp;
use crate::app_host::AppHost;
use crate::file_actions::FilePicker;
use crate::host_commands::ViewMode;
use crate::host_owner::MachineOwner;
use crate::player::PlayerScreen;
use debugger::DebuggerSession;
use std::time::Instant;

pub const APPLICATION_TITLE: &str = "Amiga 500 Developer Studio";
pub const APPLICATION_ID: &str = "amiga-studio";

impl Default for EmulatorApp {
    fn default() -> Self {
        Self::with_start_state_deletion_clock(Instant::now)
    }
}

impl EmulatorApp {
    #[cfg(all(windows, feature = "native-app-tests"))]
    #[doc(hidden)]
    pub fn for_vigilante_checkpoint(
        cc: &eframe::CreationContext<'_>,
        directory: std::path::PathBuf,
        cck: u64,
    ) -> Result<Self, String> {
        let owner = MachineOwner::for_vigilante_checkpoint(directory, cck)?;
        let mut app = Self::with_defaults(AppHost::new(owner));
        app.initialize_appearance(&cc.egui_ctx);
        Ok(app)
    }

    /// Builds the native app with a monotonic clock for named start-state deletions.
    pub fn with_start_state_deletion_clock(
        now: impl FnMut() -> Instant + Send + Sync + 'static,
    ) -> Self {
        let view_mode = match std::env::var("AMIGA_DEV_GUI").as_deref() {
            Ok("0") | Ok("false") | Ok("off") => ViewMode::ScreenOnly,
            _ => ViewMode::Developer,
        };
        let host = AppHost::new(MachineOwner::new(Self::initial_machine(), view_mode));
        let mut app = Self::with_defaults(host);
        app.player.native.set_start_state_deletion_clock(now);
        app
    }

    pub fn with_session(session: Box<DebuggerSession>) -> Self {
        let mut app = Self::default();
        app.host = Box::new(AppHost::new(MachineOwner::from_debugger(
            *session,
            app.view_mode,
        )));
        app
    }

    /// Initializes the application from the host creation context.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::with_file_picker(cc, FilePicker::default())
    }

    /// Initializes the native application with the supplied file picker.
    pub fn with_file_picker(cc: &eframe::CreationContext<'_>, file_picker: FilePicker) -> Self {
        let mut app = Self {
            file_picker,
            ..Self::default()
        };
        app.host
            .enable_floppy_log(eframe::storage_dir(APPLICATION_ID));
        app.host.enable_native_gamepads();
        let zoom = cc.egui_ctx.zoom_factor();
        app.game_appearance.zoom_factor = zoom;
        app.studio.appearance.zoom_factor = zoom;
        if let Some(storage) = cc.storage {
            app.load_battery(storage);
            app.file_picker.restore_history(storage);
            app.load_preferences(storage, zoom);
        }
        app.player.screen = PlayerScreen::Library;
        app.set_view_mode(ViewMode::ScreenOnly);
        if let Some(storage) = cc.storage {
            app.restore_native_player_settings(storage);
        }
        app.reload_library_catalog();
        app.initialize_appearance(&cc.egui_ctx);
        app
    }
}
