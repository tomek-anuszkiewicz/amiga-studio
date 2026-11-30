#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
use common::TestContext as _;
use egui::{Color32, Context, RawInput};
use gui::{
    host_commands::{HostCommand, HostStatus},
    host_owner::MachineOwner,
    AppTheme, EmulatorApp, ViewMode,
};

fn pending_step_session() -> debugger::DebuggerSession {
    let mut session = debugger::DebuggerSession::new();
    // Give the CPU a valid idle loop during the CIA writes in this ROM-free fixture.
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    use physical_memory::{AddressBus, BusResult};
    let m = &mut session.machine;
    for (address, value) in [
        (0xbfd100, 0xff),
        (0xbfd300, 0xff),
        (0xbfd100, 0xf5),
        (0xbfd100, 0xf4),
    ] {
        loop {
            if matches!(
                m.memory_bus().write_byte(address, value),
                BusResult::Ready(())
            ) {
                break;
            }
            m.step_cck();
        }
        m.step_cck();
    }
    m.step_cycles(10); // Hold STEP low before leaving its rising edge pending.
    m.paula.disk_activity.sequences[0] = u64::MAX;
    loop {
        if matches!(
            m.memory_bus().write_byte(0xbfd100, 0xf5),
            BusResult::Ready(())
        ) {
            break;
        }
        m.step_cck();
    }
    session
}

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

    // Leave presentation to callers so the Game indicator starts its hold
    // on the first frame rendered at the test's controlled time.
    let mut send = |command| {
        let reply = common::idle_command(app, command);
        assert!(
            matches!(reply.value, Ok(gui::host_commands::HostValue::Done)),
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
        let stepped = send(HostCommand::StepCck);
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

#[test]
fn head_step_lights_fixed_indicator_for_120_ms_and_restore_clears_it() {
    let ctx = Context::default();
    let mut app = EmulatorApp::default();
    app.set_view_mode(ViewMode::ScreenOnly);
    let session = pending_step_session();
    let json = session.save_state_to_json().unwrap();
    common::command(
        &mut app,
        HostCommand::RestorePlayer {
            start: false,
            media: gui::host_commands::RestoreMedia::default(),
            json: json.clone(),
            game_id: None,
            ports: [
                save_state::launch::DeviceKind::Mouse,
                save_state::launch::DeviceKind::Joystick,
            ],
            resume: false,
        },
    );
    let tokens = AppTheme::Dark.tokens();
    let idle = frame(&mut app, &ctx, 1.0);
    let bounds = indicator(&idle, tokens.border_subtle).unwrap();
    assert!(indicator(&idle, tokens.accent_success).is_none());

    // Drain replies from the preceding frame at the same controlled time.
    common::settle(&mut app, &ctx);
    step_from_game(&mut app, 1);
    assert_eq!(app.host.status.drives[0].activity_sequence, 0);
    let active = frame(&mut app, &ctx, 1.01);
    assert_eq!(indicator(&active, tokens.accent_success), Some(bounds));
    assert!(indicator(&frame(&mut app, &ctx, 1.129), tokens.accent_success).is_some());
    assert!(indicator(&frame(&mut app, &ctx, 1.131), tokens.accent_success).is_none());

    common::command(
        &mut app,
        HostCommand::RestorePlayer {
            start: false,
            media: gui::host_commands::RestoreMedia::default(),
            json: json.clone(),
            game_id: None,
            ports: [
                save_state::launch::DeviceKind::Mouse,
                save_state::launch::DeviceKind::Joystick,
            ],
            resume: false,
        },
    );
    let restored = frame(&mut app, &ctx, 1.14);
    assert!(indicator(&restored, tokens.accent_success).is_none());
    assert_eq!(indicator(&restored, tokens.border_subtle), Some(bounds));

    common::settle(&mut app, &ctx);
    step_from_game(&mut app, 1);
    assert!(indicator(&frame(&mut app, &ctx, 1.15), tokens.accent_success).is_some());
    common::command(
        &mut app,
        HostCommand::RestorePlayer {
            start: false,
            media: gui::host_commands::RestoreMedia::default(),
            json: json,
            game_id: None,
            ports: [
                save_state::launch::DeviceKind::Mouse,
                save_state::launch::DeviceKind::Joystick,
            ],
            resume: false,
        },
    );
    // Restore while the light is still on must cancel its remaining hold time.
    assert!(indicator(&frame(&mut app, &ctx, 1.16), tokens.accent_success).is_none());
}

#[test]
fn guest_and_stepped_keyboard_resets_cancel_the_light_without_a_host_generation_change() {
    for keyboard_reset in [false, true] {
        let mut session = pending_step_session();
        session
            .load_binary(0x1000, &[0x4e, 0x71, 0x4e, 0x70, 0x60, 0xfe], true)
            .unwrap();
        // A delivered keyboard reset is captured after the initial head step.
        session.machine.keyboard.pins.reset_line_asserted = keyboard_reset;
        session.machine.keyboard_reset_asserted = false;
        let mut owner = MachineOwner::from_debugger(session, ViewMode::Developer);
        let mut app = EmulatorApp::default();
        app.set_view_mode(ViewMode::ScreenOnly);
        let ctx = Context::default();
        common::settle(&mut app, &ctx);
        assert_eq!(app.host.status.view, ViewMode::ScreenOnly);
        // A view handoff would release the preloaded keyboard contact. Keep
        // stepping in Studio and feed its drive observations to the Game view.
        drop(app.host.runtime.take());
        *app.player = Default::default();
        let mut draw = |status: HostStatus, time| {
            app.host.status.generation = status.generation;
            app.host.status.drive_reset_sequence = status.drive_reset_sequence;
            app.host.status.drives = status.drives;
            frame(&mut app, &ctx, time)
        };
        let tokens = AppTheme::Dark.tokens();
        let initial = owner.status();
        let idle = draw(initial, 1.0);
        let bounds = indicator(&idle, tokens.border_subtle).unwrap();
        assert!(indicator(&idle, tokens.accent_success).is_none());

        let head_step = owner.execute(initial.request(1, HostCommand::StepCck));
        head_step.value.unwrap();
        let mut status = head_step.status;
        assert_eq!(status.drive_reset_sequence, initial.drive_reset_sequence);
        assert!(!status.drives[0].sustained_activity);
        assert_eq!(
            indicator(&draw(status, 1.01), tokens.accent_success),
            Some(bounds)
        );
        for id in 2..=4 {
            let command = if keyboard_reset {
                HostCommand::StepCck
            } else {
                HostCommand::StepInstruction
            };
            let reply = owner.execute(status.request(id, command));
            reply.value.unwrap();
            status = reply.status;
            if status.drive_reset_sequence != initial.drive_reset_sequence {
                break;
            }
        }
        assert_ne!(
            status.drive_reset_sequence, initial.drive_reset_sequence,
            "reset source: keyboard={keyboard_reset}"
        );
        assert_eq!(status.generation, initial.generation);
        let reset = draw(status, 1.02);
        assert!(indicator(&reset, tokens.accent_success).is_none());
        assert_eq!(indicator(&reset, tokens.border_subtle), Some(bounds));
    }
}

#[test]
fn restored_running_selection_is_sustained_and_deselection_starts_the_hold() {
    use physical_memory::{AddressBus, BusResult};
    let mut session = debugger::DebuggerSession::new();
    let m = &mut session.machine;
    for (address, value) in [
        (0xbfd100, 0xff),
        (0xbfd300, 0xff),
        (0xbfd100, 0x7f),
        (0xbfd100, 0x77),
    ] {
        loop {
            if matches!(
                m.memory_bus().write_byte(address, value),
                BusResult::Ready(())
            ) {
                break;
            }
            m.step_cck();
        }
        m.step_cck();
    }
    m.step_cycles(2);
    assert!(m.floppy.drive(0).selected && m.floppy.drive(0).motor_on);
    let json = session.save_state_to_json().unwrap();
    let m = &mut session.machine;
    // Leave a real CIA capture pending for the first explicit owner step.
    loop {
        if matches!(
            m.memory_bus().write_byte(0xbfd100, 0x7f),
            BusResult::Ready(())
        ) {
            break;
        }
        m.step_cck();
    }
    let mut app = EmulatorApp::with_session(Box::new(session));
    app.set_view_mode(ViewMode::ScreenOnly);
    let ctx = Context::default();
    common::settle(&mut app, &ctx);
    let tokens = AppTheme::Dark.tokens();
    let active = frame(&mut app, &ctx, 1.0);
    let bounds = indicator(&active, tokens.accent_success).unwrap();
    assert_eq!(
        indicator(&frame(&mut app, &ctx, 10.0), tokens.accent_success),
        Some(bounds)
    );
    step_from_game(&mut app, 2);
    assert!(!app.host.status.drives[0].sustained_activity);
    assert!(indicator(&frame(&mut app, &ctx, 10.01), tokens.accent_success).is_some());
    assert!(indicator(&frame(&mut app, &ctx, 10.129), tokens.accent_success).is_some());
    assert_eq!(
        indicator(&frame(&mut app, &ctx, 10.131), tokens.border_subtle),
        Some(bounds)
    );
    common::command(
        &mut app,
        HostCommand::RestorePlayer {
            start: false,
            media: gui::host_commands::RestoreMedia::default(),
            json,
            game_id: None,
            ports: [
                save_state::launch::DeviceKind::Mouse,
                save_state::launch::DeviceKind::Joystick,
            ],
            resume: false,
        },
    );
    assert!(app.host.status.drives[0].sustained_activity);
    assert_eq!(
        indicator(&frame(&mut app, &ctx, 10.14), tokens.accent_success),
        Some(bounds)
    );
    common::command(&mut app, HostCommand::Reset);
    assert!(!app.host.status.drives[0].sustained_activity);
    assert!(indicator(&frame(&mut app, &ctx, 10.15), tokens.accent_success).is_none());
}
