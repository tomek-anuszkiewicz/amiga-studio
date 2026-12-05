//! Browser Player appearance and import from earlier browser settings.

use super::{EmulatorApp, ViewAppearance};
use crate::{AppTheme, ScreenScale};
use serde::{Deserialize, Serialize};

/// Visual preferences saved across application sessions.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserPreferences {
    pub game_appearance: ViewAppearance,
}

#[derive(Deserialize)]
struct LegacyPreferences {
    theme: AppTheme,
    screen_scale: ScreenScale,
}

impl UserPreferences {
    pub(in crate::app) fn load(storage: &dyn eframe::Storage, legacy_zoom: f32) -> Option<Self> {
        eframe::get_value(storage, eframe::APP_KEY).or_else(|| {
            let legacy: LegacyPreferences = eframe::get_value(storage, eframe::APP_KEY)?;
            Some(Self {
                game_appearance: ViewAppearance::from_legacy(
                    legacy.theme,
                    legacy.screen_scale,
                    legacy_zoom,
                ),
            })
        })
    }
}

impl EmulatorApp {
    /// Exports current persistent user preferences.
    pub fn preferences(&self) -> UserPreferences {
        UserPreferences {
            game_appearance: self.game_appearance,
        }
    }

    /// Applies loaded user preferences to active app state.
    pub fn apply_preferences(&mut self, prefs: &UserPreferences) {
        self.game_appearance = prefs.game_appearance;
    }
}
