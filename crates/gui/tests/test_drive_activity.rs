#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
use common::TestContext as _;
use egui::{Color32, Context, RawInput};
use gui::{
    host_commands::{HostCommand, HostStatus, StudioCommand},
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
    loop {
        if matches!(
            m.memory_bus().write_byte(0xbfd100, 0xf5),
            BusResult::Ready(())
        ) {
            break;
        }
        m.step_cck();
    }
    for _ in 0..10 {
        if m.floppy
            .pins
            .incoming
            .is_some_and(|pins| pins.control == 0xf5)
        {
            assert_eq!(m.floppy.pins.control_input, 0xf4);
            return session;
        }
        m.step_cck();
    }
    panic!("STEP release was not captured");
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
    assert_eq!(app.host.status.drives[0].activity_sequence, 1);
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

        let head_step =
            owner.execute(initial.request(1, HostCommand::Studio(StudioCommand::StepCck)));
        head_step.value.unwrap();
        let mut status = head_step.status;
        assert_eq!(status.drive_reset_sequence, initial.drive_reset_sequence);
        assert_eq!(status.drives[0].activity_sequence, 1);
        assert_eq!(
            indicator(&draw(status, 1.01), tokens.accent_success),
            Some(bounds)
        );
        for id in 2..=4 {
            let command = if keyboard_reset {
                HostCommand::Studio(StudioCommand::StepCck)
            } else {
                HostCommand::Studio(StudioCommand::StepInstruction)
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
fn selected_empty_drive_and_deselection_remain_idle_through_restore() {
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
    assert_eq!(app.host.status.drives[0].activity_sequence, 0);
    assert!(indicator(&frame(&mut app, &ctx, 10.14), tokens.accent_success).is_none());
    common::command(&mut app, HostCommand::Reset);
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

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reset_and_manual_restore_clear_pending_activity_and_resume_head_travel_once() {
    for cold in [false, true] {
        let mut source = pending_step_session();
        source.machine.step_cck(); // An accepted seek has not yet been published.
        let mut owner = MachineOwner::from_debugger(source, ViewMode::Developer);
        let reset = if cold {
            HostCommand::Reset
        } else {
            HostCommand::ResetWarm
        };
        let status = owner.status();
        let reply = owner.execute(status.request(1, reset));
        reply.value.unwrap();
        assert_ne!(
            reply.status.drive_reset_sequence,
            status.drive_reset_sequence
        );
        let stepped = owner.execute(
            reply
                .status
                .request(2, HostCommand::Studio(StudioCommand::StepCck)),
        );
        stepped.value.unwrap();
        assert_eq!(stepped.status.drives[0].activity_sequence, 0);
    }
    for already_moving in [false, true] {
        let mut source = pending_step_session();
        if already_moving {
            source.machine.step_cck();
        }
        let mut owner = MachineOwner::from_debugger(source, ViewMode::Developer);
        let saved = owner.execute(owner.status().request(1, HostCommand::QuickSave));
        saved.value.unwrap();
        let step = owner.execute(
            saved
                .status
                .request(2, HostCommand::Studio(StudioCommand::StepCck)),
        );
        step.value.unwrap();
        assert_eq!(step.status.drives[0].activity_sequence, 1);
        let loaded = owner.execute(step.status.request(
            3,
            HostCommand::QuickLoad {
                media: Default::default(),
                ports: step.status.ports,
            },
        ));
        loaded.value.unwrap();
        assert!(loaded.status.running);
        assert_ne!(
            loaded.status.drive_reset_sequence,
            step.status.drive_reset_sequence
        );
        assert_eq!(loaded.status.drives[0].activity_sequence, 0);
        let video = gui::host_video::VideoExchange::new(vec![0; owner.video_storage_len()]);
        owner.publish(&video).unwrap();
        for tick in 0..100 {
            owner.advance(f64::from(tick) / 1000.0, || 0.0);
            owner.publish(&video).unwrap();
            if owner.status().field_number != loaded.status.field_number {
                break;
            }
        }
        let completed = owner.status();
        assert_eq!(completed.field_number, loaded.status.field_number + 1);
        assert_eq!(
            completed.drives[0].activity_sequence,
            u64::from(!already_moving)
        );
        let state = owner.execute(completed.request(
            4,
            HostCommand::Observe(gui::host_commands::HostObservation::MachineState),
        ));
        let gui::host_commands::HostValue::MachineState(machine) = state.value.unwrap() else {
            panic!("Missing restored machine");
        };
        assert_eq!(machine.floppy.drives[0].cylinder, 1);
    }
}
