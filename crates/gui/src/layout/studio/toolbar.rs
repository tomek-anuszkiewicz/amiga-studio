//! Studio session toolbar.

use crate::app::EmulatorApp;
use crate::host_commands::HostCommand;
use crate::keyboard_input::{KeyCommand, StudioKeyCommand};
use crate::layout::help::Guide;
use crate::ViewMode;
use crate::{AppTheme, ScreenScale};

const ZOOM_SELECTION_TOLERANCE: f32 = 0.01;

pub(super) fn render_toolbar(app: &mut EmulatorApp, ui: &mut egui::Ui) -> bool {
    let ctx = ui.ctx().clone();
    let theme = (
        app.studio.appearance.theme,
        app.studio.appearance.theme_selected,
    );
    if let Some(inspection) = app.studio.inspection.as_deref_mut() {
        if !app.host.continuous_requested() || (!inspection.ready && !app.host.status.pause_pending)
        {
            if let Some(data) = &app.host.data {
                inspection.refresh_status(data);
            }
        }
    }

    let mut finish_register_edit = false;
    egui::Panel::top("studio_toolbar")
        .frame(egui::Frame::menu(ui.style()))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.visuals_mut().button_frame = true;
                if app.host.switch_pending() {
                    ui.label("Switching view…");
                } else {
                    render_snapshot_files(app, ui);
                    render_debugger_execution(app, ui);
                    if app.shortcut_tooltip(
                        ui.button("🎮 Game View"),
                        KeyCommand::Studio(StudioKeyCommand::ToggleView),
                        "Pause this machine, release held gameplay controls and open Game view.",
                    ).clicked() {
                        if !app.host.status.running
                            && app.host.can_edit()
                            && app.studio.active_reg_edit.is_some()
                        {
                            finish_register_edit = true;
                        } else {
                            app.set_view_mode(ViewMode::ScreenOnly);
                        }
                    }
                }


                app.help.button(ui, Guide::Studio);
                render_machine_status(app, ui);
                if let Some(inspection) = app.studio.inspection.as_deref() {
                    ui.label(&inspection.cck_label);
                    ui.label(&inspection.instruction_label);
                }
                render_speed(app, ui);
                let fps = if app.host.status.running { app.host.status.fps } else { 0.0 };
                ui.label(format!("FPS: {fps:.1}"))
                    .on_hover_text("Completed emulated video fields per host second, sampled over one second. Paused execution shows zero.");
                render_presentation_preferences(app, ui, &ctx);
                ui.small(if app.player.captured {
                    "Mouse captured. Middle mouse frees it."
                } else {
                    "Mouse free. Click the Amiga display to capture it."
                });
                if let Some(configuration) = &app.player.active_configuration {
                    let release = &configuration.controls.host.frontend.release;
                    if cfg!(not(target_arch = "wasm32"))
                        && app.player.captured
                        && crate::host_keys::frontend_key_position(release) == Some("Escape")
                    {
                        ui.small("Saved Escape release shortcut is inactive while captured.");
                    } else if !release.is_empty() {
                        ui.small(format!("Mouse release key: {}", crate::host_keys::frontend_binding_name(release)));
                    }
                }
            });
        });
    if (
        app.studio.appearance.theme,
        app.studio.appearance.theme_selected,
    ) != theme
    {
        ui.set_style(ctx.global_style());
    }
    finish_register_edit
}

fn render_snapshot_files(app: &mut EmulatorApp, ui: &mut egui::Ui) {
    for (label, action, help) in [
        (
            "Export state file…",
            KeyCommand::SaveState,
            "Export a snapshot of the current machine.",
        ),
        (
            "Import state file…",
            KeyCommand::LoadState,
            "Restore a machine from a snapshot file.",
        ),
    ] {
        if app
            .shortcut_tooltip(
                ui.add_enabled(!app.player.busy, egui::Button::new(label)),
                action,
                help,
            )
            .clicked()
        {
            app.apply_key_command(action, ui.ctx());
        }
    }
}

fn render_debugger_execution(app: &mut EmulatorApp, ui: &mut egui::Ui) {
    let run_label = if app.host.status.pause_pending {
        "Pausing..."
    } else if app.host.status.running {
        "⏸ Pause"
    } else {
        "▶ Run"
    };
    let run_button = egui::Button::new(run_label).fill(if app.host.status.running {
        egui::Color32::from_rgb(180, 140, 20)
    } else {
        egui::Color32::from_rgb(34, 139, 34)
    });
    if app
        .shortcut_tooltip(
            ui.add_enabled(!app.host.status.pause_pending, run_button),
            KeyCommand::Pause,
            app.execution_help(),
        )
        .on_disabled_hover_text("Waiting for the machine owner to finish pausing.")
        .clicked()
    {
        app.apply_key_command(KeyCommand::Pause, ui.ctx());
    }

    let can_step = !app.host.status.running && app.host.can_edit();
    for (label, action, description) in [
        ("⏭ Step Inst", KeyCommand::Studio(StudioKeyCommand::StepInstruction), "Execute the current CPU instruction, even at a breakpoint. The image may be partway through a field."),
        ("▶ Step CCK", KeyCommand::Studio(StudioKeyCommand::StepCck), "Advance the entire machine by one Color Clock. The image may be partway through a field."),
        ("Step Line", KeyCommand::Studio(StudioKeyCommand::StepLine), "Advance to the next natural raster-line rollover. Breakpoints and CPU halts take precedence. Pause cancels a pending line step."),
        ("Step Frame", KeyCommand::Studio(StudioKeyCommand::StepField), "Advance to the next completed PAL/NTSC video field and pause, including while the CPU is stopped. Breakpoints and CPU halts take precedence."),
        ("⏮ Rewind", KeyCommand::Studio(StudioKeyCommand::HistoryBack), "Go back one instruction in the recorded history."),
    ] {
        if app.shortcut_tooltip(
            ui.add_enabled(can_step, egui::Button::new(label)), action, description,
        ).on_disabled_hover_text("Pause the machine before using this control.").clicked() {
            app.apply_key_command(action, ui.ctx());
        }
    }
}

fn render_machine_status(app: &mut EmulatorApp, ui: &mut egui::Ui) {
    let inspection = app.studio.inspection.as_deref();
    let halted = inspection.map_or(app.host.status.halted, |inspection| inspection.halted);
    let tokens = super::tokens(app.studio.appearance.theme);
    let (status_text, color) = if halted {
        ("HALTED", tokens.accent_error)
    } else if inspection.is_some_and(|inspection| inspection.stopped) {
        ("STOPPED", tokens.accent_pc)
    } else if app.host.status.running {
        ("RUNNING", tokens.accent_success)
    } else {
        ("PAUSED", tokens.accent_warning)
    };
    ui.colored_label(color, format!(" • [{status_text}] "))
        .on_hover_text("STOPPED means the CPU is waiting for an interrupt. During Run, chip clocks and video continue. Pause suspends the machine. HALTED ends Run.");

    if let Some((message, frames)) = &mut app.toast_message {
        // A long path should wrap without changing how the controls are sized.
        ui.colored_label(tokens.accent_diff, message.as_str());
        *frames = frames.saturating_sub(1);
        if *frames == 0 {
            app.toast_message = None;
        }
    }
}

fn render_speed(app: &mut EmulatorApp, ui: &mut egui::Ui) {
    let speed = app.host.status.speed;
    let label = format!("Speed {speed:.2}x");
    // Reserve one widget's worth of space so the speed controls wrap together.
    let font = egui::TextStyle::Button.resolve(ui.style());
    let measure = |text: String| {
        ui.painter()
            .layout_no_wrap(text, font.clone(), egui::Color32::WHITE)
            .size()
            .x
    };
    let padding = ui.spacing().button_padding.x;
    let button_width = |text| (measure(text) + 2.0 * padding).max(ui.spacing().interact_size.x);
    let width = measure(label.clone())
        + button_width("−".into())
        + button_width("+".into())
        + 2.0 * ui.spacing().item_spacing.x;
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            if ui.add_enabled(speed > crate::playback::MIN_SPEED, egui::Button::new("−"))
                .on_hover_text("Halve the requested emulation speed, down to 0.25x.")
                .on_disabled_hover_text("The minimum speed is 0.25x.")
                .clicked()
            {
                app.host.queue(HostCommand::Slower);
            }
            ui.label(label).on_hover_text("Requested speed relative to the configured PAL or NTSC color clock.");
            if ui.add_enabled(speed < crate::playback::MAX_SPEED, egui::Button::new("+"))
                .on_hover_text("Double the requested emulation speed, up to 4x. Actual speed depends on host capacity.")
                .on_disabled_hover_text("The maximum speed is 4x.")
                .clicked()
            {
                app.host.queue(HostCommand::Faster);
            }
        },
    );
}

fn render_presentation_preferences(app: &mut EmulatorApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    egui::ComboBox::from_id_salt("studio_theme_selector")
        .selected_text(match app.studio.appearance.theme {
            AppTheme::Dark => "Theme: Dark",
            AppTheme::Light => "Theme: Light",
            AppTheme::ClassicWorkbench => "Theme: Workbench",
        })
        .show_ui(ui, |ui| {
            for (theme, name) in [
                (AppTheme::Dark, "Dark"),
                (AppTheme::Light, "Light"),
                (AppTheme::ClassicWorkbench, "Workbench"),
            ] {
                if ui
                    .selectable_value(&mut app.studio.appearance.theme, theme, name)
                    .clicked()
                {
                    app.studio.appearance.theme_selected = true;
                    super::appearance::apply(app.studio.appearance.theme, ctx);
                }
            }
        })
        .response
        .on_hover_text("Change the appearance of the emulator interface.");

    let zoom = ctx.zoom_factor();
    egui::ComboBox::from_id_salt("studio_zoom_selector")
        .width(56.0)
        .selected_text(format!("{:.0}%", zoom * 100.0))
        .show_ui(ui, |ui| {
            for (factor, label) in [(1.0, "100%"), (1.25, "125%"), (1.5, "150%"), (2.0, "200%")] {
                let option =
                    ui.selectable_label((zoom - factor).abs() < ZOOM_SELECTION_TOLERANCE, label);
                let option = if factor == 1.0 {
                    app.shortcut_tooltip(
                        option,
                        KeyCommand::NormalZoom,
                        "Restore normal interface size.",
                    )
                } else {
                    option
                };
                if option.clicked() {
                    app.studio.appearance.zoom_factor = factor;
                    ctx.set_zoom_factor(factor);
                }
            }
        })
        .response
        .on_hover_text("Change the size of the emulator interface.");

    egui::ComboBox::new("studio_image_scale_selector", "Image scale")
        .selected_text(image_scale_label(app.studio.appearance.screen_scale))
        .show_ui(ui, |ui| {
            for scale in [ScreenScale::Fit, ScreenScale::Half, ScreenScale::One, ScreenScale::Two, ScreenScale::Four] {
                if ui.selectable_value(&mut app.studio.appearance.screen_scale, scale, image_scale_label(scale)).clicked() {
                    egui::Popup::close_all(ui.ctx());
                }
            }
        })
        .response
        .on_hover_text("Fit smoothly fills the available area while preserving proportions. Fixed scales (0.5x, 1x, 2x, 4x) use sharp pixels, independently of interface zoom and monitor DPI. Oversized images stay centered and are clipped.");
}

fn image_scale_label(scale: ScreenScale) -> &'static str {
    match scale {
        ScreenScale::Fit => "Fit (smooth)",
        ScreenScale::Half => "0.5x",
        ScreenScale::One => "1x",
        ScreenScale::Two => "2x",
        ScreenScale::Four => "4x",
    }
}
