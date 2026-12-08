//! Native appearance for Game and Studio, including the original flat storage format.

use super::{EmulatorApp, ViewAppearance};
use crate::layout::studio::{
    default_crt_pane_height, default_disasm_pane_width, default_right_dock_bottom_height,
};
use crate::{AppTheme, ScreenScale, ViewMode};
use exchange::host_inspection::DEFAULT_TEMPORAL_CAPACITY;
use serde::{Deserialize, Serialize};

/// Visual preferences saved across application sessions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserPreferences {
    pub game_appearance: ViewAppearance,
    pub studio_appearance: ViewAppearance,
    pub view_mode: ViewMode,
    pub show_microcode: bool,
    pub temporal_capacity: usize,
    pub disasm_pane_width: f32,
    pub crt_pane_height: f32,
    pub right_dock_bottom_height: f32,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            game_appearance: ViewAppearance::default(),
            studio_appearance: ViewAppearance::default(),
            view_mode: ViewMode::Developer,
            show_microcode: true,
            temporal_capacity: DEFAULT_TEMPORAL_CAPACITY,
            disasm_pane_width: default_disasm_pane_width(),
            crt_pane_height: default_crt_pane_height(),
            right_dock_bottom_height: default_right_dock_bottom_height(),
        }
    }
}

#[derive(Deserialize)]
struct LegacyPreferences {
    theme: AppTheme,
    view_mode: ViewMode,
    screen_scale: ScreenScale,
    show_microcode: bool,
    temporal_capacity: usize,
    disasm_pane_width: f32,
    crt_pane_height: f32,
    right_dock_bottom_height: f32,
}

impl UserPreferences {
    pub(in crate::app) fn load(storage: &dyn eframe::Storage, legacy_zoom: f32) -> Option<Self> {
        eframe::get_value(storage, eframe::APP_KEY).or_else(|| {
            let legacy: LegacyPreferences = eframe::get_value(storage, eframe::APP_KEY)?;
            let appearance =
                ViewAppearance::from_legacy(legacy.theme, legacy.screen_scale, legacy_zoom);
            Some(Self {
                game_appearance: appearance,
                studio_appearance: appearance,
                view_mode: legacy.view_mode,
                show_microcode: legacy.show_microcode,
                temporal_capacity: legacy.temporal_capacity,
                disasm_pane_width: legacy.disasm_pane_width,
                crt_pane_height: legacy.crt_pane_height,
                right_dock_bottom_height: legacy.right_dock_bottom_height,
            })
        })
    }
}

impl EmulatorApp {
    /// Exports current persistent user preferences
    pub fn preferences(&self) -> UserPreferences {
        UserPreferences {
            game_appearance: self.game_appearance,
            studio_appearance: self.studio.appearance,
            view_mode: self.view_mode,
            show_microcode: self.studio.show_microcode,
            temporal_capacity: self.studio.temporal_capacity_selection,
            disasm_pane_width: self.studio.disasm_pane_width,
            crt_pane_height: self.studio.crt_pane_height,
            right_dock_bottom_height: self.studio.right_dock_bottom_height,
        }
    }

    /// Applies loaded user preferences to active app state
    pub fn apply_preferences(&mut self, prefs: &UserPreferences) {
        self.game_appearance = prefs.game_appearance;
        self.studio.appearance = prefs.studio_appearance;
        if self.view_mode != prefs.view_mode {
            self.host.switch_view(prefs.view_mode);
            self.view_mode = prefs.view_mode;
        }
        self.studio.show_microcode = prefs.show_microcode;
        self.studio.temporal_capacity_selection = prefs.temporal_capacity;
        self.studio.disasm_pane_width = prefs.disasm_pane_width;
        self.studio.crt_pane_height = prefs.crt_pane_height;
        self.studio.right_dock_bottom_height = prefs.right_dock_bottom_height;
        self.host.set_studio_capacity(prefs.temporal_capacity);
    }
}
