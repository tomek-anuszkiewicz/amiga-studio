#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
use common::TestContext as _;
use egui::{Color32, Context, RawInput};
use exchange::commands::{HostCommand, HostStatus, HostValue, StudioCommand};
use exchange::machine_config::DeviceKind;
use exchange::test_support::{DriveActivityFixture, NativeFixture};
use exchange::Startup;
use gui::{AppTheme, EmulatorApp, ViewMode};

fn frame(app: &mut EmulatorApp, ctx: &Context, time: f64) -> common::FrameOutput {
    ctx.run_test_ui(
        RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            ..Default::default()
        },
        |ui| app.update_ui(ui),
    )
}

fn step_from_game(app: &mut EmulatorApp, clocks: u64) {
    let initial = app.host.status;
    assert_eq!(initial.view, ViewMode::ScreenOnly);
    assert!(!initial.running);

    // Start the hold on the first frame drawn at the test's controlled time.
    let mut send = |command| {
        let reply = common::idle_command(app, command);
        assert!(
            matches!(reply.value, Ok(HostValue::Done)),
            "Unexpected owner reply: {:?}",
            reply.value
        );
        app.host.status = reply.status;
        assert_eq!(reply.status.generation, initial.generation);
        assert!(!reply.status.running);
        assert!(!reply.status.switch_pending);
        reply.status
    };
    let studio = send(HostCommand::SwitchView(ViewMode::Developer));
    assert_eq!(studio.view, ViewMode::Developer);
    assert_eq!(studio.cck, initial.cck);
    for elapsed in 1..=clocks {
        let stepped = send(HostCommand::Studio(StudioCommand::StepCck));
        assert_eq!(stepped.cck, initial.cck + elapsed);
    }
    let game = send(HostCommand::SwitchView(ViewMode::ScreenOnly));
    assert_eq!(game.view, ViewMode::ScreenOnly);
    assert_eq!(game.cck, initial.cck + clocks);
}

fn indicator(output: &egui::FullOutput, color: Color32) -> Option<egui::Rect> {
    output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::epaint::Shape::Circle(circle) if circle.fill == color => {
                Some(circle.visual_bounding_rect())
            }
            _ => None,
        })
}

fn restore(app: &mut EmulatorApp, json: &str) {
    let reply = common::command(
        app,
        HostCommand::RestorePlayer {
            show_game: false,
            media: Default::default(),
            json: json.to_owned(),
            game_id: None,
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            resume: false,
        },
    );
    assert!(matches!(reply.value, Ok(HostValue::PlayerRestored(_))));
}

#[test]
fn head_step_lights_fixed_indicator_for_120_ms_and_restore_clears_it() {
    let ctx = Context::default();
    let mut app = EmulatorApp::default();
    app.set_view_mode(ViewMode::ScreenOnly);
    let json = DriveActivityFixture::PendingSeek.save().unwrap();
    restore(&mut app, &json);
    let tokens = AppTheme::Dark.tokens();
    let idle = frame(&mut app, &ctx, 1.0);
    let bounds = indicator(&idle, tokens.border_subtle).unwrap();
    assert!(indicator(&idle, tokens.accent_success).is_none());

    // Drain replies from the preceding frame at the same controlled time.
    common::settle(&mut app, &ctx);
    step_from_game(&mut app, 1);
    assert_eq!(app.host.status.drives[0].activity_sequence, 1);
    let active = frame(&mut app, &ctx, 1.01);
    assert_eq!(indicator(&active, tokens.accent_success), Some(bounds));
    assert!(indicator(&frame(&mut app, &ctx, 1.129), tokens.accent_success).is_some());
    assert!(indicator(&frame(&mut app, &ctx, 1.131), tokens.accent_success).is_none());

    restore(&mut app, &json);
    let restored = frame(&mut app, &ctx, 1.14);
    assert!(indicator(&restored, tokens.accent_success).is_none());
    assert_eq!(indicator(&restored, tokens.border_subtle), Some(bounds));

    common::settle(&mut app, &ctx);
    step_from_game(&mut app, 1);
    assert!(indicator(&frame(&mut app, &ctx, 1.15), tokens.accent_success).is_some());
    restore(&mut app, &json);
    // Restore while the light is still on must cancel its remaining hold time.
    assert!(indicator(&frame(&mut app, &ctx, 1.16), tokens.accent_success).is_none());
}

#[test]
fn guest_and_stepped_keyboard_resets_cancel_the_light_without_a_host_generation_change() {
    for keyboard_reset in [false, true] {
        let fixture = if keyboard_reset {
            DriveActivityFixture::SeekBeforeKeyboardReset
        } else {
            DriveActivityFixture::SeekBeforeGuestReset
        };
        let mut studio = common::app_with_fixture(NativeFixture::default().drive_activity(fixture));
        common::settle(&mut studio, &Context::default());
        assert_eq!(studio.host.status.view, ViewMode::Developer);

        let mut app = EmulatorApp::default();
        app.set_view_mode(ViewMode::ScreenOnly);
        let ctx = Context::default();
        common::settle(&mut app, &ctx);
        assert_eq!(app.host.status.view, ViewMode::ScreenOnly);
        // Keep the worker in Studio so a view switch cannot release the
        // preloaded keyboard contact. Draw the Game light from its replies.
        drop(app.host.runtime.take());
        drop(app.host.frontend.take());
        let mut draw = |status: HostStatus, time| {
            app.host.status.generation = status.generation;
            app.host.status.drive_reset_sequence = status.drive_reset_sequence;
            app.host.status.drives = status.drives;
            frame(&mut app, &ctx, time)
        };
        let tokens = AppTheme::Dark.tokens();
        let initial = studio.host.status;
        let idle = draw(initial, 1.0);
        let bounds = indicator(&idle, tokens.border_subtle).unwrap();
        assert!(indicator(&idle, tokens.accent_success).is_none());

        let head_step =
            common::idle_command(&mut studio, HostCommand::Studio(StudioCommand::StepCck));
        head_step.value.unwrap();
        let mut status = head_step.status;
        studio.host.status = status;
        assert_eq!(status.cck, initial.cck + 1);
        assert_eq!(status.drive_reset_sequence, initial.drive_reset_sequence);
        assert_eq!(status.drives[0].activity_sequence, 1);
        assert_eq!(
            indicator(&draw(status, 1.01), tokens.accent_success),
            Some(bounds)
        );
        for _ in 2..=4 {
            let command = if keyboard_reset {
                HostCommand::Studio(StudioCommand::StepCck)
            } else {
                HostCommand::Studio(StudioCommand::StepInstruction)
            };
            let reply = common::idle_command(&mut studio, command);
            reply.value.unwrap();
            status = reply.status;
            studio.host.status = status;
            if status.drive_reset_sequence != initial.drive_reset_sequence {
                break;
            }
        }
        assert_ne!(
            status.drive_reset_sequence, initial.drive_reset_sequence,
            "{fixture:?}"
        );
        assert_eq!(status.generation, initial.generation);
        let reset = draw(status, 1.02);
        assert!(indicator(&reset, tokens.accent_success).is_none());
        assert_eq!(indicator(&reset, tokens.border_subtle), Some(bounds));
    }
}

#[test]
fn selected_empty_drive_and_deselection_remain_idle_through_restore() {
    let startup = Startup {
        view: ViewMode::ScreenOnly,
        ..Default::default()
    }
    .with_native_fixture(
        NativeFixture::default().drive_activity(DriveActivityFixture::PendingDeselection),
    );
    let mut app = EmulatorApp::with_startup(startup);
    let ctx = Context::default();
    common::settle(&mut app, &ctx);
    let tokens = AppTheme::Dark.tokens();
    let idle = frame(&mut app, &ctx, 1.0);
    let bounds = indicator(&idle, tokens.border_subtle).unwrap();
    assert!(indicator(&idle, tokens.accent_success).is_none());
    common::settle(&mut app, &ctx);
    step_from_game(&mut app, 2);
    assert_eq!(app.host.status.drives[0].activity_sequence, 0);
    assert_eq!(
        indicator(&frame(&mut app, &ctx, 10.01), tokens.border_subtle),
        Some(bounds)
    );
    let json = DriveActivityFixture::SelectedEmpty.save().unwrap();
    restore(&mut app, &json);
    assert_eq!(app.host.status.drives[0].activity_sequence, 0);
    assert!(indicator(&frame(&mut app, &ctx, 10.14), tokens.accent_success).is_none());
    common::command(&mut app, HostCommand::Reset).value.unwrap();
    assert_eq!(app.host.status.drives[0].activity_sequence, 0);
    assert!(indicator(&frame(&mut app, &ctx, 10.15), tokens.accent_success).is_none());
}
#[test]
fn a_new_sequence_extends_the_visible_hold_through_wrap_and_a_missed_reset() {
    let ctx = Context::default();
    let mut app = EmulatorApp::default();
    app.set_view_mode(ViewMode::ScreenOnly);
    common::settle(&mut app, &ctx);
    drop(app.host.runtime.take());
    drop(app.host.frontend.take());
    app.host.status.drives[1].connected = true;
    let tokens = AppTheme::Dark.tokens();
    let idle = frame(&mut app, &ctx, 1.0);
    let bounds = indicator(&idle, tokens.border_subtle).unwrap();
    app.host.status.drives[0].activity_sequence = u64::MAX;
    ctx.enable_accesskit();
    let active = frame(&mut app, &ctx, 1.01);
    assert_eq!(indicator(&active, tokens.accent_success), Some(bounds));
    let tree = active.into_platform_output().accesskit_update.unwrap();
    let labels: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == egui::accesskit::Role::Image)
        .filter_map(|(_, node)| node.label())
        .collect();
    assert!(labels.contains(&"DF0 activity: active"));
    assert!(labels.contains(&"DF1 activity: idle"));
    app.host.status.drives[0].activity_sequence = 0;
    assert_eq!(
        indicator(&frame(&mut app, &ctx, 1.12), tokens.accent_success),
        Some(bounds)
    );
    assert_eq!(
        indicator(&frame(&mut app, &ctx, 1.239), tokens.accent_success),
        Some(bounds)
    );
    assert!(indicator(&frame(&mut app, &ctx, 1.241), tokens.accent_success).is_none());
    app.host.status.drive_reset_sequence += 1;
    app.host.status.drives[0].activity_sequence = 1;
    assert_eq!(
        indicator(&frame(&mut app, &ctx, 1.25), tokens.accent_success),
        Some(bounds)
    );
    app.host.status.drive_reset_sequence += 1;
    app.host.status.drives[0].activity_sequence = 0;
    assert!(indicator(&frame(&mut app, &ctx, 1.26), tokens.accent_success).is_none());
}
