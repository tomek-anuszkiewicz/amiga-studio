//! Per-view appearance and migration from the original shared configuration.

use super::{
    default_crt_pane_height, default_disasm_pane_width, default_right_dock_bottom_height,
    EmulatorApp, ViewMode,
};
use crate::{AppTheme, ScreenScale};
use debugger::temporal::DEFAULT_TEMPORAL_CAPACITY;
use serde::{Deserialize, Serialize};

/// Visual settings saved for one session view.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewAppearance {
    pub theme: AppTheme,
    /// An explicit palette choice takes precedence over the host startup style.
    #[serde(default)]
    pub theme_selected: bool,
    pub screen_scale: ScreenScale,
    pub zoom_factor: f32,
}

impl Default for ViewAppearance {
    fn default() -> Self {
        Self {
            theme: AppTheme::default(),
            theme_selected: false,
            screen_scale: ScreenScale::default(),
            zoom_factor: 1.0,
        }
    }
}

/// Persistent high-level user preferences saved across desktop sessions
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
    pub(super) fn load(storage: &dyn eframe::Storage, legacy_zoom: f32) -> Option<Self> {
        eframe::get_value(storage, eframe::APP_KEY).or_else(|| {
            let legacy: LegacyPreferences = eframe::get_value(storage, eframe::APP_KEY)?;
            let appearance = ViewAppearance {
                theme: legacy.theme,
                theme_selected: legacy.theme != AppTheme::default(),
                screen_scale: legacy.screen_scale,
                zoom_factor: legacy_zoom,
            };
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppearanceTarget {
    Player,
    Game,
    Studio,
}

/// The window has one egui context. Track which view's settings it is using.
#[derive(Debug, Clone, Copy)]
pub(super) struct AppliedAppearance {
    target: AppearanceTarget,
    egui_theme: egui::Theme,
    values: ViewAppearance,
}

impl EmulatorApp {
    pub(super) fn synchronize_appearance(
        &mut self,
        ui: &mut egui::Ui,
        target: AppearanceTarget,
        apply_theme: fn(AppTheme, &egui::Context),
    ) {
        let ctx = ui.ctx().clone();
        let values = match target {
            AppearanceTarget::Player | AppearanceTarget::Game => &mut self.game_appearance,
            AppearanceTarget::Studio => &mut self.studio_appearance,
        };
        let previous = self.applied_appearance.filter(|previous| {
            previous.target == target
                || (previous.target != AppearanceTarget::Studio
                    && target != AppearanceTarget::Studio)
        });
        if previous.is_some_and(|previous| previous.values.zoom_factor == values.zoom_factor) {
            values.zoom_factor = ctx.zoom_factor();
        } else {
            ctx.set_zoom_factor(values.zoom_factor);
        }
        let egui_theme = ctx.theme();
        if self.applied_appearance.is_none_or(|previous| {
            previous.target != target
                || previous.egui_theme != egui_theme
                || previous.values.theme != values.theme
                || previous.values.theme_selected != values.theme_selected
        }) {
            // eframe can receive the host theme after creating the application.
            // Preserve the framework's style in that theme until a palette is chosen.
            let use_host_style = !values.theme_selected
                && values.theme == AppTheme::default()
                && self
                    .startup_egui_theme
                    .is_some_and(|startup| startup != egui_theme);
            if use_host_style {
                ctx.set_global_style(egui_theme.default_style());
            } else {
                apply_theme(values.theme, &ctx);
            }
            ui.set_style(ctx.global_style());
        }
        self.applied_appearance = Some(AppliedAppearance {
            target,
            egui_theme,
            values: *values,
        });
    }

    pub(crate) fn set_interface_zoom(&mut self, zoom: f32, ctx: &egui::Context) {
        match self.applied_appearance.map(|applied| applied.target) {
            Some(AppearanceTarget::Studio) => self.studio_appearance.zoom_factor = zoom,
            _ => self.game_appearance.zoom_factor = zoom,
        }
        ctx.set_zoom_factor(zoom);
    }

    /// Exports current persistent user preferences
    pub fn preferences(&self) -> UserPreferences {
        UserPreferences {
            game_appearance: self.game_appearance,
            studio_appearance: self.studio_appearance,
            view_mode: self.view_mode,
            show_microcode: self.show_microcode,
            temporal_capacity: self.temporal_capacity_selection,
            disasm_pane_width: self.disasm_pane_width,
            crt_pane_height: self.crt_pane_height,
            right_dock_bottom_height: self.right_dock_bottom_height,
        }
    }

    /// Applies loaded user preferences to active app state
    pub fn apply_preferences(&mut self, prefs: &UserPreferences) {
        self.game_appearance = prefs.game_appearance;
        self.studio_appearance = prefs.studio_appearance;
        if self.view_mode != prefs.view_mode {
            self.host.switch_view(prefs.view_mode);
            self.view_mode = prefs.view_mode;
        }
        self.show_microcode = prefs.show_microcode;
        self.temporal_capacity_selection = prefs.temporal_capacity;
        self.disasm_pane_width = prefs.disasm_pane_width;
        self.crt_pane_height = prefs.crt_pane_height;
        self.right_dock_bottom_height = prefs.right_dock_bottom_height;
        self.host.studio_capacity = Some(prefs.temporal_capacity);
    }
}
