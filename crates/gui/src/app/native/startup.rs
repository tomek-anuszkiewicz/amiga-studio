//! Native application startup and view selection.

use super::EmulatorApp;
use crate::file_actions::FilePicker;
use crate::host_commands::ViewMode;
use crate::player::PlayerScreen;
use crate::runtime::AppHost;
use exchange::Startup;
use std::path::PathBuf;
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
        use exchange::machine_config::{DeviceKind, MachineConfig, VideoStandard};
        use exchange::media::MachineSetup;

        let read =
            |name| std::fs::read(directory.join(name)).map_err(|error| format!("{name}: {error}"));
        let config = MachineConfig {
            video: VideoStandard::Pal,
            ..MachineConfig::default()
        };
        let disk = crate::disk_storage::prepare_disk(&read("mounted.adf")?, config.video, None)?;
        let boot = MachineSetup {
            config,
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            drives: [true, false, false, false],
            rom: read("kickstart.rom")?,
            disks: [Some(disk), None, None, None],
        };
        let mut app = Self::with_startup(Startup::for_vigilante_checkpoint(directory, cck, boot));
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
        let mut startup = Startup::default();
        startup.view = view_mode;
        startup.utc = crate::host_clock::utc_now();
        let mut app = Self::with_startup(startup);
        app.player.native.set_start_state_deletion_clock(now);
        app
    }

    pub fn with_startup(startup: Startup) -> Self {
        Self::with_startup_and_utc(startup, crate::host_clock::utc_now)
    }

    /// Builds the native app with an explicit UTC source for its RTC samples.
    pub fn with_startup_and_utc(startup: Startup, utc_now: fn() -> i64) -> Self {
        Self::with_defaults(AppHost::new(startup, utc_now))
    }

    /// Initializes the application from the host creation context.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::with_file_picker(cc, FilePicker::default())
    }

    /// Initializes the native application with floppy reports next to the profile settings.
    pub fn with_profile_directory(cc: &eframe::CreationContext<'_>, directory: PathBuf) -> Self {
        Self::with_native_storage(cc, FilePicker::default(), Some(directory))
    }

    #[cfg(feature = "native-app-tests")]
    pub fn open_e2e_library(&mut self, root: PathBuf) -> Result<(), String> {
        let (catalog, source) = crate::library_catalog::open(&root, &self.player.catalog.selected)?;
        if source.is_none() {
            return Err("The E2E Library requires its authored configuration".into());
        }
        self.commit_library_root(root, catalog, source);
        Ok(())
    }

    /// Initializes the native application with the supplied file picker.
    pub fn with_file_picker(cc: &eframe::CreationContext<'_>, file_picker: FilePicker) -> Self {
        Self::with_native_storage(cc, file_picker, eframe::storage_dir(APPLICATION_ID))
    }

    fn with_native_storage(
        cc: &eframe::CreationContext<'_>,
        file_picker: FilePicker,
        data_directory: Option<PathBuf>,
    ) -> Self {
        let mut app = Self {
            file_picker,
            ..Self::default()
        };
        app.host.enable_floppy_log(data_directory);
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
