//! Central EmulatorApp Orchestrator (Pure View & Presentation Layer)
//!
//! Owns the UI state, themes, and views, delegating machine execution orchestration
//! to the resident machine owner.

use crate::app_host::AppHost;
use crate::host_commands::{EditRegister, HostCommand, ViewMode};
use crate::host_owner::MachineOwner;
use crate::layout::help::Help;
use crate::layout::studio::right_dock::breakpoints_panel::BreakpointFormState;
use crate::layout::studio::right_dock::memory_search::MemorySearchState;
use crate::layout::studio::workspace::disassembly::DisasmEditState;
use crate::layout::{game::GameTexture, studio::StudioTexture};
use crate::video_frame::VideoFrame;
use debugger::temporal::DEFAULT_TEMPORAL_CAPACITY;
use debugger::DebuggerSession;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

mod frame;
mod preferences;
use preferences::AppliedAppearance;
pub use preferences::{UserPreferences, ViewAppearance};
#[cfg(not(target_arch = "wasm32"))]
mod screenshot;

pub(crate) const RTC_BATTERY_STORAGE_KEY: &str = "rtc_battery";
pub const APPLICATION_TITLE: &str = "Amiga 500 Developer Studio";

const WIDE_LAYOUT_MIN_WIDTH: f32 = 1680.0;
const DESKTOP_LAYOUT_MIN_WIDTH: f32 = 1200.0;

/// Responsive layout tier based on viewport width
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutTier {
    /// Full HD and Ultrawide ($W \ge 1680\text{px}$): 4-pane Studio Workbench layout
    FullHdWide,
    /// Standard desktop ($1200\text{px} \le W < 1680\text{px}$): adaptive 3-column layout
    StandardDesktop,
    /// Compact / Small displays ($W < 1200\text{px}$): dense 3-column layout with scrollbars
    Compact,
}

impl LayoutTier {
    pub(crate) fn from_width(width: f32) -> Self {
        if width >= WIDE_LAYOUT_MIN_WIDTH {
            LayoutTier::FullHdWide
        } else if width >= DESKTOP_LAYOUT_MIN_WIDTH {
            LayoutTier::StandardDesktop
        } else {
            LayoutTier::Compact
        }
    }
}

fn default_disasm_pane_width() -> f32 {
    460.0
}

fn default_crt_pane_height() -> f32 {
    380.0
}

fn default_right_dock_bottom_height() -> f32 {
    260.0
}

#[cfg(not(target_arch = "wasm32"))]
struct StartStateDeletionClock(Box<dyn FnMut() -> Instant + Send + Sync>);

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for StartStateDeletionClock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StartStateDeletionClock")
            .finish_non_exhaustive()
    }
}

/// Central Amiga 500 Emulator GUI Application (View Layer)
#[derive(Debug)]
pub struct EmulatorApp {
    /// GUI-owned command handle and retained inspection data.
    pub host: Box<AppHost>,
    pub(crate) game_texture: GameTexture,
    pub(crate) studio_texture: StudioTexture,
    pub(crate) latest_video: Option<VideoFrame>,
    pub(crate) inspection: Option<Box<crate::inspection::Inspection>>,
    pub player: Box<crate::player::PlayerState>,
    #[cfg(not(target_arch = "wasm32"))]
    start_state_deletion_clock: StartStateDeletionClock,
    #[cfg(feature = "game-fps-benchmark")]
    pub(crate) game_fps: Option<Box<crate::game_fps::GameFps>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub file_history: crate::file_actions::FileHistory,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) native_file_picker: crate::file_actions::NativeFilePicker,
    #[cfg(target_arch = "wasm32")]
    pub(crate) browser_file_task: Option<crate::file_actions::BrowserFileTask>,

    // UI Configuration & Themes
    pub game_appearance: ViewAppearance,
    pub studio_appearance: ViewAppearance,
    pub view_mode: ViewMode,
    pub(crate) help: Help,
    applied_appearance: Option<AppliedAppearance>,
    startup_egui_theme: Option<egui::Theme>,

    // Interactive Edit states
    pub active_reg_edit: Option<(EditRegister, String)>,
    pub active_disasm_edit: Option<DisasmEditState>,

    // Resizable Splitter Sizes
    pub disasm_pane_width: f32,
    pub crt_pane_height: f32,
    pub right_dock_bottom_height: f32,

    // Selection & Stream Navigation
    pub memory_selected_addr: Option<u32>,
    pub disassembly_view_addr: Option<u32>,
    pub disassembly_selected_addr: Option<u32>,

    // UI Panel States
    pub show_microcode: bool,
    pub hex_base_addr: u32,
    pub hex_edit_buffer: (u32, String),
    pub memory_search_state: MemorySearchState,
    pub goto_addr_str: String,
    pub target_cck_input: String,
    pub temporal_capacity_selection: usize,
    pub breakpoint_form: BreakpointFormState,

    // File feedback
    pub file_error: Option<String>,
    pub toast_message: Option<(String, usize)>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) closing: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) close_ready: bool,
}

impl Default for EmulatorApp {
    fn default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self::with_start_state_deletion_clock(Instant::now)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self::with_defaults()
        }
    }
}

impl EmulatorApp {
    /// Builds the native app with a monotonic clock for named start-state deletions.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_start_state_deletion_clock(
        now: impl FnMut() -> Instant + Send + Sync + 'static,
    ) -> Self {
        Self::with_defaults(StartStateDeletionClock(Box::new(now)))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn start_state_deletion_time(&mut self) -> Instant {
        (self.start_state_deletion_clock.0)()
    }

    fn with_defaults(
        #[cfg(not(target_arch = "wasm32"))] start_state_deletion_clock: StartStateDeletionClock,
    ) -> Self {
        let view_mode = if cfg!(target_arch = "wasm32") {
            ViewMode::ScreenOnly
        } else {
            match std::env::var("AMIGA_DEV_GUI").as_deref() {
                Ok("0") | Ok("false") | Ok("off") => ViewMode::ScreenOnly,
                _ => ViewMode::Developer,
            }
        };

        let mut machine = Box::new(machine_loop::A500Machine::new(config::A500Config::default()));
        machine.rtc.supply_host_utc(crate::host_clock::utc_now());
        machine.rtc.load_battery(rtc::RtcBattery::default());
        Self {
            host: Box::new(AppHost::new(MachineOwner::new(machine, view_mode))),
            game_texture: GameTexture::default(),
            studio_texture: StudioTexture::default(),
            latest_video: None,
            inspection: None,
            player: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            start_state_deletion_clock,
            #[cfg(feature = "game-fps-benchmark")]
            game_fps: None,
            #[cfg(not(target_arch = "wasm32"))]
            file_history: crate::file_actions::FileHistory::default(),
            #[cfg(not(target_arch = "wasm32"))]
            native_file_picker: crate::file_actions::NativeFilePicker::default(),
            #[cfg(target_arch = "wasm32")]
            browser_file_task: None,
            game_appearance: ViewAppearance::default(),
            studio_appearance: ViewAppearance::default(),
            view_mode,
            help: Help::default(),
            applied_appearance: None,
            startup_egui_theme: None,
            active_reg_edit: None,
            active_disasm_edit: None,
            disasm_pane_width: default_disasm_pane_width(),
            crt_pane_height: default_crt_pane_height(),
            right_dock_bottom_height: default_right_dock_bottom_height(),
            memory_selected_addr: None,
            disassembly_view_addr: None,
            disassembly_selected_addr: None,
            show_microcode: true,
            hex_base_addr: 0x000000,
            hex_edit_buffer: (0, String::new()),
            memory_search_state: MemorySearchState::default(),
            goto_addr_str: "000000".to_string(),
            target_cck_input: String::new(),
            temporal_capacity_selection: DEFAULT_TEMPORAL_CAPACITY,
            breakpoint_form: BreakpointFormState::default(),
            file_error: None,
            toast_message: None,
            #[cfg(not(target_arch = "wasm32"))]
            closing: false,
            #[cfg(not(target_arch = "wasm32"))]
            close_ready: false,
        }
    }

    pub fn with_session(session: Box<DebuggerSession>) -> Self {
        let mut app = Self::default();
        app.host = Box::new(AppHost::new(MachineOwner::from_debugger(
            *session,
            app.view_mode,
        )));
        app
    }

    pub(crate) fn invalidate_inspection(&mut self) {
        if let Some(inspection) = &mut self.inspection {
            inspection.ready = false;
        }
    }

    pub(crate) fn toggle_run(&mut self) {
        self.host.queue(if self.host.status.running {
            HostCommand::Pause
        } else {
            HostCommand::Run
        });
    }

    /// Initializes the application from the host creation context.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self::with_native_file_picker(cc, rfd::FileDialog::pick_file)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self::initialize(Self::default(), cc)
        }
    }

    /// Uses the host's open-file dialog callback for the application's file actions.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_native_file_picker(
        cc: &eframe::CreationContext<'_>,
        pick_file: impl FnMut(rfd::FileDialog) -> Option<std::path::PathBuf> + Send + Sync + 'static,
    ) -> Self {
        let app = Self {
            native_file_picker: crate::file_actions::NativeFilePicker(Box::new(pick_file)),
            ..Self::default()
        };
        Self::initialize(app, cc)
    }

    fn initialize(mut app: Self, cc: &eframe::CreationContext<'_>) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.host.native_gamepads = true;
        }
        app.game_appearance.zoom_factor = cc.egui_ctx.zoom_factor();
        app.studio_appearance.zoom_factor = cc.egui_ctx.zoom_factor();
        if let Some(storage) = cc.storage {
            if let Some(battery) = eframe::get_value(storage, RTC_BATTERY_STORAGE_KEY) {
                app.host.queue(HostCommand::LoadRtcBattery(battery));
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                app.file_history =
                    eframe::get_value(storage, crate::file_actions::HISTORY_STORAGE_KEY)
                        .unwrap_or_default();
            }
            if let Some(prefs) = UserPreferences::load(storage, cc.egui_ctx.zoom_factor()) {
                app.apply_preferences(&prefs);
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(storage) = cc.storage {
            if let Some(mut catalog) = eframe::get_value::<crate::player_config::ConfigurationCatalog>(
                storage,
                crate::player_config::CONFIG_STORAGE_KEY,
            ) {
                app.player.settings_dirty |= catalog.introduce_keyboard_presets();
                app.player.catalog = catalog;
            }
        }
        app.player.screen = if cfg!(target_arch = "wasm32") {
            crate::player::PlayerScreen::Setup
        } else {
            crate::player::PlayerScreen::Library
        };
        app.set_view_mode(ViewMode::ScreenOnly);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(storage) = cc.storage {
                app.restore_native_player_settings(storage);
            }
            app.reload_library_catalog();
        }
        app.startup_egui_theme = Some(cc.egui_ctx.theme());
        app.game_appearance.theme.apply(&cc.egui_ctx);
        cc.egui_ctx.set_zoom_factor(app.game_appearance.zoom_factor);
        app.sync_session_title(&cc.egui_ctx);
        app
    }
}
