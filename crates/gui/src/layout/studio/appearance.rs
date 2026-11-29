//! Studio theme and widget styling.

use crate::theme::ColorTokens;
use crate::AppTheme;
use egui::Color32;

/// Applies the theme palette to the active egui Context
pub(crate) fn apply(theme: AppTheme, ctx: &egui::Context) {
    let tokens = tokens(theme);
    match theme {
        AppTheme::Dark => {
            let mut visuals = egui::Visuals::dark();
            visuals.window_fill = tokens.canvas_bg;
            visuals.panel_fill = tokens.panel_bg;
            visuals.selection.bg_fill = tokens.accent_pc_bg;
            visuals.selection.stroke = egui::Stroke::new(1.0_f32, tokens.accent_pc);
            visuals.widgets.noninteractive.bg_fill = tokens.card_bg;
            visuals.widgets.noninteractive.fg_stroke =
                egui::Stroke::new(1.0_f32, tokens.text_secondary);
            visuals.widgets.inactive.bg_fill = tokens.panel_bg;
            visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, tokens.text_primary);
            visuals.widgets.hovered.bg_fill = tokens.card_bg;
            visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, tokens.accent_pc);
            visuals.widgets.active.bg_fill = tokens.accent_pc_bg;
            visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, tokens.text_primary);
            ctx.set_visuals(visuals);
        }
        AppTheme::Light => {
            let mut visuals = egui::Visuals::light();
            visuals.window_fill = tokens.canvas_bg;
            visuals.panel_fill = tokens.panel_bg;
            visuals.selection.bg_fill = tokens.accent_pc_bg;
            visuals.selection.stroke = egui::Stroke::new(1.0_f32, tokens.accent_pc);
            visuals.widgets.noninteractive.bg_fill = tokens.card_bg;
            visuals.widgets.inactive.bg_fill = tokens.panel_bg;
            ctx.set_visuals(visuals);
        }
        AppTheme::ClassicWorkbench => {
            let mut visuals = egui::Visuals::dark();
            visuals.window_fill = tokens.canvas_bg;
            visuals.panel_fill = tokens.panel_bg;
            visuals.selection.bg_fill = tokens.accent_pc;
            visuals.widgets.noninteractive.bg_fill = tokens.card_bg;
            visuals.widgets.noninteractive.fg_stroke =
                egui::Stroke::new(1.0_f32, tokens.text_primary);
            visuals.widgets.inactive.bg_fill = tokens.canvas_bg;
            visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, tokens.text_primary);
            visuals.widgets.hovered.bg_fill = tokens.accent_pc;
            visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
            visuals.widgets.active.bg_fill = tokens.accent_pc;
            visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
            ctx.set_visuals(visuals);
        }
    }

    // Global Scrollbar Styling (comfortable 12px width & high dormant visibility)
    let mut style = (*ctx.global_style()).clone();
    style.spacing.scroll.bar_width = 12.0;
    style.spacing.scroll.dormant_background_opacity = 0.35;
    style.spacing.scroll.dormant_handle_opacity = 0.65;
    style.spacing.scroll.active_background_opacity = 0.60;
    style.spacing.scroll.active_handle_opacity = 1.0;
    ctx.set_global_style(style);
}

pub(crate) fn tokens(theme: AppTheme) -> &'static ColorTokens {
    match theme {
        AppTheme::Dark => &DARK,
        AppTheme::Light => &LIGHT,
        AppTheme::ClassicWorkbench => &CLASSIC_WORKBENCH,
    }
}

/// Retro Studio Pro Dark palette (default)
const DARK: ColorTokens = ColorTokens {
    canvas_bg: Color32::from_rgb(14, 17, 23),
    panel_bg: Color32::from_rgb(22, 27, 34),
    card_bg: Color32::from_rgb(30, 36, 48),
    border_subtle: Color32::from_rgb(46, 54, 70),
    border_active: Color32::from_rgb(56, 189, 248),

    text_primary: Color32::from_rgb(226, 232, 240),
    text_secondary: Color32::from_rgb(148, 163, 184),
    text_muted: Color32::from_rgb(100, 116, 139),
    text_monospace: Color32::from_rgb(241, 245, 249),

    accent_pc: Color32::from_rgb(56, 189, 248),
    accent_pc_bg: Color32::from_rgba_premultiplied(12, 74, 110, 140),
    accent_diff: Color32::from_rgb(103, 232, 249),
    accent_diff_bg: Color32::from_rgba_premultiplied(8, 51, 68, 120),
    accent_success: Color32::from_rgb(52, 211, 153),
    accent_warning: Color32::from_rgb(251, 191, 36),
    accent_error: Color32::from_rgb(248, 113, 113),
    address_blue: Color32::from_rgb(129, 140, 248),

    ccr_active_bg: Color32::from_rgb(5, 150, 105),
    ccr_active_text: Color32::WHITE,
    ccr_inactive_bg: Color32::from_rgb(42, 50, 65),
    ccr_inactive_text: Color32::from_rgb(226, 232, 240),
};

/// Clean Light palette
const LIGHT: ColorTokens = ColorTokens {
    canvas_bg: Color32::from_rgb(245, 247, 250),
    panel_bg: Color32::from_rgb(238, 242, 246),
    card_bg: Color32::from_rgb(228, 233, 240),
    border_subtle: Color32::from_rgb(203, 213, 225),
    border_active: Color32::from_rgb(2, 132, 199),

    text_primary: Color32::from_rgb(15, 23, 42),
    text_secondary: Color32::from_rgb(71, 85, 105),
    text_muted: Color32::from_rgb(148, 163, 184),
    text_monospace: Color32::from_rgb(15, 23, 42),

    accent_pc: Color32::from_rgb(2, 132, 199),
    accent_pc_bg: Color32::from_rgba_premultiplied(186, 230, 253, 160),
    accent_diff: Color32::from_rgb(8, 145, 178),
    accent_diff_bg: Color32::from_rgba_premultiplied(207, 250, 254, 160),
    accent_success: Color32::from_rgb(16, 185, 129),
    accent_warning: Color32::from_rgb(217, 119, 6),
    accent_error: Color32::from_rgb(225, 29, 72),
    address_blue: Color32::from_rgb(79, 70, 229),

    ccr_active_bg: Color32::from_rgb(16, 185, 129),
    ccr_active_text: Color32::WHITE,
    ccr_inactive_bg: Color32::from_rgb(203, 213, 225),
    ccr_inactive_text: Color32::from_rgb(51, 65, 85),
};

/// Classic Amiga Workbench 1.3 palette
const CLASSIC_WORKBENCH: ColorTokens = ColorTokens {
    canvas_bg: Color32::from_rgb(0, 60, 125),
    panel_bg: Color32::from_rgb(0, 85, 170),
    card_bg: Color32::from_rgb(0, 70, 140),
    border_subtle: Color32::from_rgb(0, 110, 215),
    border_active: Color32::from_rgb(255, 136, 0),

    text_primary: Color32::WHITE,
    text_secondary: Color32::from_rgb(220, 235, 255),
    text_muted: Color32::from_rgb(120, 170, 230),
    text_monospace: Color32::WHITE,

    accent_pc: Color32::from_rgb(255, 170, 0),
    accent_pc_bg: Color32::from_rgba_premultiplied(255, 136, 0, 120),
    accent_diff: Color32::from_rgb(255, 200, 50),
    accent_diff_bg: Color32::from_rgba_premultiplied(255, 170, 0, 90),
    accent_success: Color32::from_rgb(80, 220, 100),
    accent_warning: Color32::from_rgb(255, 136, 0),
    accent_error: Color32::from_rgb(255, 80, 80),
    address_blue: Color32::from_rgb(140, 200, 255),

    ccr_active_bg: Color32::from_rgb(255, 136, 0),
    ccr_active_text: Color32::BLACK,
    ccr_inactive_bg: Color32::from_rgb(0, 50, 100),
    ccr_inactive_text: Color32::WHITE,
};
