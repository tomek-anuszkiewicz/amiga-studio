//! Per-view appearance and migration from the original shared configuration.

use super::EmulatorApp;
use crate::{AppTheme, ScreenScale};
use serde::{Deserialize, Serialize};

#[cfg_attr(target_arch = "wasm32", path = "preferences/browser/storage.rs")]
#[cfg_attr(not(target_arch = "wasm32"), path = "preferences/native/storage.rs")]
mod storage;

pub use storage::UserPreferences;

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

impl ViewAppearance {
    fn from_legacy(theme: AppTheme, screen_scale: ScreenScale, zoom_factor: f32) -> Self {
        Self {
            theme,
            theme_selected: theme != AppTheme::default(),
            screen_scale,
            zoom_factor,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceTarget {
    Player,
    Game,
    #[cfg(not(target_arch = "wasm32"))]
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
    pub(crate) fn synchronize_appearance(
        &mut self,
        ui: &mut egui::Ui,
        target: AppearanceTarget,
        apply_theme: fn(AppTheme, &egui::Context),
    ) {
        let ctx = ui.ctx().clone();
        let values = match target {
            AppearanceTarget::Player | AppearanceTarget::Game => &mut self.game_appearance,
            #[cfg(not(target_arch = "wasm32"))]
            AppearanceTarget::Studio => &mut self.studio.appearance,
        };
        let previous = self.applied_appearance;
        #[cfg(not(target_arch = "wasm32"))]
        let previous = previous.filter(|previous| {
            (previous.target == AppearanceTarget::Studio) == (target == AppearanceTarget::Studio)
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
            #[cfg(not(target_arch = "wasm32"))]
            Some(AppearanceTarget::Studio) => self.studio.appearance.zoom_factor = zoom,
            _ => self.game_appearance.zoom_factor = zoom,
        }
        ctx.set_zoom_factor(zoom);
    }
}
