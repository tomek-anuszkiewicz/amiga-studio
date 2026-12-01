#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use config::{A500Config, VideoStandard};
use debugger::DebuggerSession;
use gui::host_commands::{HostCommand, HostObservation, HostRequest, HostStatus, HostValue};
use gui::host_input::{HostInputEvent, InputConsumer, InputQueue, INPUT_QUEUE_CAPACITY};
use gui::host_owner::MachineOwner;
use gui::host_video::{FrameInfo, VideoExchange, VideoRead};

fn session(standard: VideoStandard) -> Box<DebuggerSession> {
    let mut session = Box::new(DebuggerSession::from_config(A500Config::standard_1mb(
        standard,
    )));
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();

    session
}

#[test]
fn queue_preserves_edges_and_opposing_motion_and_releases_on_overflow() {
    let events = [
        HostInputEvent::Key {
            code: 0x20,
            pressed: true,
        },
        HostInputEvent::MouseMotion {
            port: 0,
            dx: 4,
            dy: -2,
        },
        HostInputEvent::MouseMotion {
            port: 0,
            dx: -4,
            dy: 2,
        },
        HostInputEvent::Key {
            code: 0x20,
            pressed: false,
        },
    ];
    let mut queue = InputQueue::default();
    for event in events {
        queue.push(event);
    }
    for event in events {
        assert_eq!(queue.pop(), Some(event));
    }
    for _ in 0..=INPUT_QUEUE_CAPACITY {
        queue.push(events[0]);
    }
    assert_eq!(queue.overflow_count, 1);
    assert_eq!(queue.pop(), Some(HostInputEvent::ReleaseAll));
    assert!(queue.is_empty());
}

#[test]
fn rapid_buttons_reach_distinct_cck_samples_and_new_events_survive_release() {
    let mut session = session(VideoStandard::Pal);
    session.toggle_run();
    let mut input = InputConsumer::default();
    for event in [
        HostInputEvent::MouseButtons {
            port: 0,
            left: true,
            right: true,
            middle: true,
        },
        HostInputEvent::MouseButtons {
            port: 0,
            left: false,
            right: false,
            middle: false,
        },
    ] {
        input.pending.push(event);
    }
    input.run_slice(
        &mut session.machine,
        1,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(session.machine.cia_a.pins.port_a_input & 0x40, 0);
    assert_eq!(session.machine.paula.pins.pot_input_high & 0x0500, 0);
    assert_eq!(
        session.machine.game_ports.sample_ciaa_port_a_inputs() & 0x40,
        0
    );
    assert_eq!(session.machine.game_ports.potgor() & 0x0500, 0);
    input.run_slice(
        &mut session.machine,
        1,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(session.machine.cia_a.pins.port_a_input & 0x40, 0x40);
    assert_eq!(
        session.machine.game_ports.sample_ciaa_port_a_inputs() & 0x40,
        0x40
    );
    input.pending.push(HostInputEvent::ReleaseAll);
    input.pending.push(HostInputEvent::MouseButtons {
        port: 0,
        left: true,
        right: false,
        middle: false,
    });
    input.run_slice(
        &mut session.machine,
        2,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(
        session.machine.game_ports.sample_ciaa_port_a_inputs() & 0x40,
        0
    );
}

#[test]
fn delivery_boundaries_are_spaced_and_input_arrivals_do_not_postpone_them() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        for interlace in [false, true] {
            for lifecycle in ["initial", "cold", "warm", "keyboard"] {
                let mut source = session(standard);
                match lifecycle {
                    "cold" => source.machine.reset(),
                    "warm" => source.machine.reset_warm(),
                    "keyboard" => {
                        for code in [0x63, 0x66, 0x67] {
                            source.machine.keyboard.key_down(code);
                        }
                        source.machine.step_cycles(2);
                        assert_eq!(source.machine.cck, 0);
                    }
                    _ => {}
                }
                source.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
                if interlace {
                    assert!(source.machine.memory_bus().write_custom_word(
                        config::custom_reg::denise::REGISTER_BPLCON0,
                        config::mask::bplcon0::BIT_LACE,
                        "CPU"
                    ));
                }
                let variant = (standard, interlace, lifecycle);
                let (first_field_origin, first_odd, first_budget) = {
                    // Watch Denise reach field assembly without the host scheduler.
                    let mut probe = source.machine.clone();
                    for _ in 0..probe.agnus.field_ccks() {
                        if probe.denise.sync.field_started() {
                            break;
                        }
                        probe.step_cck();
                    }
                    assert!(
                        probe.denise.sync.field_started(),
                        "{variant:?}: receiver did not start field assembly at {:?}",
                        probe.denise.sync
                    );
                    (
                        probe.cck,
                        probe.denise.frame_builder.field_odd,
                        u64::from(probe.agnus.field_ccks() / 3),
                    )
                };
                let mut owner = MachineOwner::from_debugger(*source, gui::ViewMode::ScreenOnly);
                let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
                let initial = owner.status();
                let generation = initial.generation;
                assert!(owner.publish(&video).unwrap(), "{variant:?}");
                assert!(matches!(
                    video.try_consume(generation, |_, _| ()).unwrap(),
                    VideoRead::Frame(())
                ));
                let run = owner.execute(HostRequest {
                    id: 1,
                    generation,
                    view_epoch: 0,
                    command: HostCommand::Run,
                });
                assert!(run.value.is_ok() && run.status.running, "{variant:?}");
                let expected_fields = 4;
                let mut pictures = Vec::new();
                let mut fields = Vec::new();
                let mut deliveries = Vec::new();
                let mut previous_deliveries = initial.input_deliveries;
                let mut previous_cck = initial.cck;
                let mut previous_field = initial.field_number;
                for (code, pressed) in [(0x20, true), (0x20, false), (0x21, true)] {
                    owner.collect_input(HostInputEvent::Key { code, pressed });
                }
                let mut portion_start = initial.cck;
                for tick in 0..1000 {
                    owner.collect_input(HostInputEvent::MouseMotion {
                        port: 0,
                        dx: 1,
                        dy: 0,
                    });
                    owner.advance(tick as f64 / 10_000.0, || 0.0);
                    let status = owner.status();
                    let elapsed = status.cck - portion_start;
                    assert!(
                        elapsed <= 95_683,
                        "{variant:?}: clocks between recording collections {elapsed}"
                    );
                    if status.input_deliveries == 1 && previous_deliveries == 0 {
                        // This portion aligns to the receiver, delivers the queued input and
                        // spends the rest of the same host budget on machine clocks.
                        assert!(
                            portion_start <= status.last_input_cck
                                && status.last_input_cck < status.cck
                        );
                        assert_eq!(elapsed, first_field_origin - initial.cck + first_budget);
                        for (code, held) in [(0x20, false), (0x21, true)] {
                            let reply = owner.execute(status.request(
                                2,
                                HostCommand::Observe(HostObservation::Input { key: Some(code) }),
                            ));
                            let HostValue::Input(input) = reply.value.unwrap() else {
                                panic!("Missing keyboard state at the end of the first portion");
                            };
                            assert_eq!(input.key_held, Some(held), "{variant:?}: key {code}");
                        }
                    }
                    portion_start = status.cck;
                    if status.input_deliveries != previous_deliveries {
                        assert_eq!(
                            status.input_deliveries,
                            previous_deliveries + 1,
                            "{variant:?}: {status:?}"
                        );
                        deliveries.push(status.last_input_cck);
                        previous_deliveries = status.input_deliveries;
                    }
                    let published = owner.publish(&video).unwrap();
                    if status.field_number == previous_field {
                        assert!(!published, "{variant:?}: partial field {status:?}");
                        continue;
                    }
                    assert_eq!(status.field_number, previous_field + 1, "{variant:?}");
                    let eligible = !interlace || status.field_number % 2 == 0;
                    assert_eq!(published, eligible, "{variant:?}: {status:?}");
                    let observation = video.try_consume(generation, |info, _| info).unwrap();
                    if eligible {
                        let VideoRead::Frame(info) = observation else {
                            panic!("{variant:?}: missing picture {status:?}");
                        };
                        assert_eq!(info.field_number, status.field_number);
                        assert_eq!(info.cck, status.cck);
                        assert!(info.complete);
                        assert_eq!(info.interlaced, interlace);
                        assert_eq!(
                            info.field_odd,
                            interlace && (first_odd ^ (status.field_number % 2 == 0))
                        );
                        pictures.push(info);
                    } else {
                        assert_eq!(observation, VideoRead::Pending);
                    }
                    let [first, middle, last] = deliveries.as_slice() else {
                        panic!("{variant:?}: field {status:?} had deliveries {deliveries:?}");
                    };
                    if fields.is_empty() {
                        assert_eq!(
                            *first, first_field_origin,
                            "{variant:?}: first delivery missed the receiver origin for field {status:?}, deliveries {deliveries:?}"
                        );
                    }
                    assert!(
                        previous_cck <= *first && first < middle && middle < last && *last < status.cck,
                        "{variant:?}: field after CCK {previous_cck} ended at {status:?} with deliveries {deliveries:?}"
                    );
                    assert!(
                        (middle - first).abs_diff(last - middle) <= 1,
                        "{variant:?}: field {status:?} had uneven deliveries {deliveries:?}"
                    );
                    previous_field = status.field_number;
                    previous_cck = status.cck;
                    fields.push(status.field_number);
                    deliveries.clear();
                    if fields.len() == expected_fields {
                        break;
                    }
                }
                assert_eq!(
                    fields.len(),
                    expected_fields,
                    "{variant:?}: completed {fields:?}, pending deliveries {deliveries:?}"
                );
                assert_eq!(
                    pictures
                        .iter()
                        .map(|info| info.field_number)
                        .collect::<Vec<_>>(),
                    if interlace {
                        vec![2, 4]
                    } else {
                        vec![1, 2, 3, 4]
                    },
                    "{variant:?}"
                );
                assert!(pictures
                    .windows(2)
                    .all(|p| p[1].publication == p[0].publication + 1));
            }
        }
    }
}

#[test]
fn guest_beam_restarts_do_not_starve_host_input_and_keyboard_reset_changes_generation() {
    let mut source = session(VideoStandard::Pal);
    source
        .load_binary(
            0x1000,
            &[0x33, 0xfc, 0, 0, 0, 0xdf, 0xf0, 0x2c, 0x60, 0xf6],
            true,
        )
        .unwrap();
    let mut owner = MachineOwner::from_debugger(*source, gui::ViewMode::ScreenOnly);
    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    owner.publish(&video).unwrap();
    video.try_consume(1, |_, _| ()).unwrap();
    owner.execute(HostRequest {
        id: 1,
        generation: 1,
        view_epoch: 0,
        command: HostCommand::Run,
    });
    for tick in 0..100 {
        owner.collect_input(HostInputEvent::MouseMotion {
            port: 0,
            dx: 1,
            dy: 0,
        });
        owner.advance(tick as f64 / 1000.0, || 0.0);
    }
    assert_eq!(owner.status().field_number, 0);
    assert!(owner.status().input_deliveries >= 14);
    for code in [0x63, 0x66, 0x67] {
        owner.collect_input(HostInputEvent::Key {
            code,
            pressed: true,
        });
    }
    owner.collect_input(HostInputEvent::MouseButtons {
        port: 0,
        left: true,
        right: true,
        middle: true,
    });
    for tick in 100..110 {
        owner.advance(tick as f64 / 1000.0, || 0.0);
        if owner.status().generation != 1 {
            break;
        }
    }
    assert_eq!(owner.status().generation, 2);
    assert_eq!(owner.status().cck, 0);
}

#[test]
fn window_physical_modifiers_repeats_and_mouse_edges_preserve_their_meaning() {
    use common::keyboard::{button, translate};
    let mut events = gui::keyboard_input::KeyboardRouter::default();
    let mut mapping = gui::input_mapping::InputMapping::default();
    let key = |code, pressed| Some(HostInputEvent::Key { code, pressed });
    assert_eq!(
        translate(&mut events, &mut mapping, "ShiftRight", true, true),
        key(0x61, true)
    );
    assert_eq!(
        translate(&mut events, &mut mapping, "ShiftRight", true, true),
        None
    );
    assert_eq!(
        translate(&mut events, &mut mapping, "ShiftRight", false, true),
        key(0x61, false)
    );
    for (physical, pressed, expected) in [
        ("ControlLeft", true, key(0x63, true)),
        ("ControlRight", true, None),
        ("ControlLeft", false, None),
        ("ControlRight", false, key(0x63, false)),
    ] {
        assert_eq!(
            translate(&mut events, &mut mapping, physical, pressed, true),
            expected
        );
    }
    let mut pointer = gui::window_pointer::WindowPointer::default();
    let motion = egui::Event::MouseMoved(egui::vec2(3.0, -2.0));
    assert_eq!(pointer.translate(&motion, false), None);
    assert_eq!(
        pointer.translate(&motion, true),
        Some(HostInputEvent::MouseMotion {
            port: 0,
            dx: 3,
            dy: -2
        })
    );
    for (raw, index) in [
        (egui::PointerButton::Primary, 0),
        (egui::PointerButton::Secondary, 1),
    ] {
        for pressed in [true, false] {
            assert_eq!(
                pointer.translate(&button(raw, pressed), true),
                Some(HostInputEvent::MouseButtons {
                    port: 0,
                    left: pressed && index == 0,
                    right: pressed && index == 1,
                    middle: false
                })
            );
        }
    }
}

#[test]
fn admitted_key_releases_and_joystick_events_reach_device_pins() {
    let mut session = session(VideoStandard::Pal);
    session.toggle_run();
    let mut input = InputConsumer::default();
    for (code, pressed) in [(0x63, true), (0x66, true), (0x63, false), (0x67, true)] {
        input.pending.push(HostInputEvent::Key { code, pressed });
    }
    input.pending.push(HostInputEvent::Joystick {
        port: 1,
        up: true,
        down: false,
        left: false,
        right: true,
        fire1: true,
        fire2: true,
    });
    input.run_slice(
        &mut session.machine,
        6,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(
        session.machine.cck, 6,
        "Released Ctrl must prevent the reset combination"
    );
    assert!(!session.machine.keyboard.pins.reset_line_asserted);
    assert_eq!(session.machine.game_ports.pins.direction_pins[1], 0x06);
    assert_eq!(session.machine.denise.pins.game_port_inputs[1], 0x06);
    assert_eq!(session.machine.cia_a.pins.port_a_input & 0x80, 0);
    assert_eq!(session.machine.paula.pins.pot_input_high & 0x4000, 0);
    input.pending.push(HostInputEvent::ReleaseAll);
    input.run_slice(
        &mut session.machine,
        1,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(session.machine.game_ports.pins.direction_pins[1], 0x0f);
    assert_eq!(session.machine.cia_a.pins.port_a_input & 0x80, 0x80);
    assert_eq!(session.machine.paula.pins.pot_input_high & 0x4000, 0x4000);
}

#[test]
fn a_field_boundary_preserves_the_remaining_ordered_input_for_the_next_slice() {
    let mut session = session(VideoStandard::Pal);
    session.toggle_run();
    let initial_field = session.machine.denise.frame_builder.frame_number;
    let mut saw_field_start = false;
    let before_boundary = (0..machine_loop::execution::MAX_FRAME_SLICE_CCK).any(|_| {
        let mut sync = session.machine.denise.sync;
        if sync.field_started() {
            saw_field_start = true;
        } else if saw_field_start {
            // After the next equalization edge, the receiver finishes the
            // previous field at the blanking threshold of the new field.
            sync.hpos = sync.hpos.wrapping_add(1);
            if sync.field_started() {
                return true;
            }
        }
        session.machine.step_cck();
        false
    });
    assert!(
        before_boundary,
        "Denise did not approach the next field boundary"
    );
    assert_eq!(
        session.machine.denise.frame_builder.frame_number,
        initial_field
    );
    assert!(!session.machine.denise.frame_cursor.field_finished);
    let boundary = session.machine.cck + 1;
    let mut input = InputConsumer::default();
    for left in [true, false] {
        input.pending.push(HostInputEvent::MouseButtons {
            port: 0,
            left,
            right: false,
            middle: false,
        });
    }
    input.run_slice(
        &mut session.machine,
        8,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(session.machine.cck, boundary);
    assert!(session.machine.denise.frame_cursor.field_finished);
    assert_eq!(
        session.machine.denise.frame_builder.frame_number,
        initial_field + 1
    );
    assert_eq!(session.machine.cia_a.pins.port_a_input & 0x40, 0);
    assert!(!input.pending.is_empty());
    input.run_slice(
        &mut session.machine,
        1,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(session.machine.cck, boundary + 1);
    assert_eq!(session.machine.cia_a.pins.port_a_input & 0x40, 0x40);
    assert!(input.pending.is_empty());
}

#[test]
fn window_shortcuts_key_groups_and_uncaptured_pointer_keep_their_contracts() {
    use common::keyboard::{button, translate};
    let mut events = gui::keyboard_input::KeyboardRouter::default();
    let mut mapping = gui::input_mapping::InputMapping::default();
    let mut pointer = gui::window_pointer::WindowPointer::default();
    assert_eq!(
        pointer.translate(&button(egui::PointerButton::Primary, true), false),
        None
    );
    translate(&mut events, &mut mapping, "ControlLeft", true, true);
    assert_eq!(
        translate(&mut events, &mut mapping, "KeyR", true, true),
        Some(HostInputEvent::Key {
            code: 0x13,
            pressed: true
        })
    );
    translate(&mut events, &mut mapping, "KeyR", false, true);
    translate(&mut events, &mut mapping, "ControlLeft", false, true);
    for (physical, code) in [
        ("KeyA", 0x20),
        ("KeyQ", 0x10),
        ("Digit1", 0x01),
        ("Backquote", 0x00),
        ("IntlBackslash", 0x30),
        ("F1", 0x50),
        ("NumpadEnter", 0x43),
        ("AltRight", 0x65),
        ("F2", 0x51),
    ] {
        for pressed in [true, false] {
            assert_eq!(
                translate(&mut events, &mut mapping, physical, pressed, true),
                Some(HostInputEvent::Key { code, pressed })
            );
        }
    }
    for raw in [egui::PointerButton::Middle, egui::PointerButton::Extra1] {
        for pressed in [true, false] {
            assert_eq!(pointer.translate(&button(raw, pressed), true), None);
        }
    }
    assert_eq!(gui::host_keys::amiga_key_code("UnmappedKey"), None);
}

#[test]
fn full_release_survives_mouse_release_and_clears_held_controller_contacts() {
    for overflow in [false, true] {
        let mut session = session(VideoStandard::Pal);
        session.toggle_run();
        let mut input = InputConsumer::default();
        input.pending.push(HostInputEvent::Joystick {
            port: 1,
            up: false,
            down: false,
            left: false,
            right: false,
            fire1: true,
            fire2: false,
        });
        input.run_slice(
            &mut session.machine,
            1,
            machine_loop::A500Machine::run_slice,
        );
        assert_eq!(
            session.machine.game_ports.sample_ciaa_port_a_inputs() & 0x80,
            0
        );
        if overflow {
            for _ in 0..=INPUT_QUEUE_CAPACITY {
                input.pending.push(HostInputEvent::Key {
                    code: 0x20,
                    pressed: true,
                });
            }
            assert_eq!(input.pending.overflow_count, 1);
        } else {
            input.pending.push(HostInputEvent::ReleaseAll);
        }
        input.pending.push(HostInputEvent::ReleaseMouse { port: 0 });
        assert_eq!(input.pending.first(), Some(HostInputEvent::ReleaseAll));
        input.run_slice(
            &mut session.machine,
            1,
            machine_loop::A500Machine::run_slice,
        );
        assert_eq!(
            session.machine.game_ports.sample_ciaa_port_a_inputs() & 0x80,
            0x80
        );
        assert!(input.pending.is_empty());
    }
}

#[test]
fn mouse_release_keeps_fresh_keys_and_controller_edges_after_a_full_release() {
    let mut session = session(VideoStandard::Pal);
    session.toggle_run();
    let mut input = InputConsumer::default();
    input.pending.push(HostInputEvent::ReleaseAll);
    for pressed in [false, true] {
        input.pending.push(HostInputEvent::Joystick {
            port: 1,
            up: false,
            down: false,
            left: false,
            right: false,
            fire1: pressed,
            fire2: false,
        });
    }
    input.pending.push(HostInputEvent::Key {
        code: 0x20,
        pressed: true,
    });
    input.pending.push(HostInputEvent::ReleaseMouse { port: 0 });
    assert_eq!(input.pending.first(), Some(HostInputEvent::ReleaseAll));
    input.run_slice(
        &mut session.machine,
        4,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(
        session.machine.game_ports.sample_ciaa_port_a_inputs() & 0x80,
        0
    );
    let keyboard = serde_json::to_value(&session.machine.keyboard).unwrap();
    assert_ne!(keyboard["held"][0].as_u64().unwrap() & (1 << 0x20), 0);
    assert!(input.pending.is_empty());
}

#[test]
fn mouse_release_discards_stale_motion_and_buttons_but_keeps_joystick_edges() {
    let mut session = session(VideoStandard::Pal);
    session.toggle_run();
    let mut input = InputConsumer::default();
    input.pending.push(HostInputEvent::ReleaseAll);
    input.pending.push(HostInputEvent::Joystick {
        port: 1,
        up: false,
        down: false,
        left: false,
        right: false,
        fire1: true,
        fire2: false,
    });
    input.pending.push(HostInputEvent::MouseMotion {
        port: 0,
        dx: 20,
        dy: 20,
    });
    input.pending.push(HostInputEvent::MouseButtons {
        port: 0,
        left: true,
        right: true,
        middle: false,
    });
    input.pending.push(HostInputEvent::ReleaseMouse { port: 0 });
    input.run_slice(
        &mut session.machine,
        3,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(
        session.machine.game_ports.sample_ciaa_port_a_inputs() & 0xc0,
        0x40
    );
    assert_eq!(session.machine.denise.joy0dat(), 0);
    assert!(input.pending.is_empty());
}

#[test]
fn repeated_mouse_release_on_second_port_freezes_its_quadrature_without_releasing_joystick() {
    use save_state::launch::DeviceKind;
    let mut session = session(VideoStandard::Pal);
    save_state::launch::reconcile_ports(
        &mut session.machine,
        [DeviceKind::Joystick, DeviceKind::Mouse],
    );
    session.toggle_run();
    let mut input = InputConsumer::default();
    input.pending.push(HostInputEvent::Joystick {
        port: 0,
        up: false,
        down: false,
        left: false,
        right: false,
        fire1: true,
        fire2: false,
    });
    input.pending.push(HostInputEvent::MouseButtons {
        port: 1,
        left: true,
        right: true,
        middle: false,
    });
    input.pending.push(HostInputEvent::MouseMotion {
        port: 1,
        dx: 100,
        dy: 0,
    });
    input.run_slice(
        &mut session.machine,
        3,
        machine_loop::A500Machine::run_slice,
    );
    let before = serde_json::to_value(session.machine.game_ports.state.port2).unwrap();
    assert_eq!(before["Mouse"]["pending_x"], 99);
    assert_ne!(before["Mouse"]["phase_x"], 0);
    assert_eq!(
        session.machine.game_ports.sample_ciaa_port_a_inputs() & 0xc0,
        0
    );

    let release = HostInputEvent::ReleaseMouse { port: 1 };
    input.pending.push(release);
    input.pending.push(release);
    input.run_slice(
        &mut session.machine,
        4,
        machine_loop::A500Machine::run_slice,
    );
    let after = serde_json::to_value(session.machine.game_ports.state.port2).unwrap();
    assert_eq!(after["Mouse"]["phase_x"], before["Mouse"]["phase_x"]);
    assert_eq!(after["Mouse"]["pending_x"], 0);
    assert_eq!(after["Mouse"]["left_button"], false);
    assert_eq!(after["Mouse"]["right_button"], false);
    assert_eq!(
        session.machine.game_ports.sample_ciaa_port_a_inputs() & 0xc0,
        0x80
    );
}

fn start_accelerated_playback(
    standard: VideoStandard,
    speed: u64,
    interlace: bool,
) -> (MachineOwner, VideoExchange, FrameInfo) {
    let variant = (standard, speed, interlace);
    let mut source = session(standard);
    if interlace {
        assert!(source.machine.memory_bus().write_custom_word(
            config::custom_reg::denise::REGISTER_BPLCON0,
            config::mask::bplcon0::BIT_LACE,
            "CPU"
        ));
    }
    source.machine.step_frame();
    // Start late in the next field so the first opportunity has a fresh pair
    // even when a host period is slightly shorter than the guest field period.
    source
        .machine
        .step_cycles(7 * u64::from(source.machine.agnus.field_ccks()) / 8);
    assert!(source.machine.denise.sync.field_started(), "{variant:?}");
    let frame = &source.machine.denise.frame_builder;
    assert_eq!(frame.interlaced, interlace, "{variant:?}");
    let first_odd = frame.field_odd;
    let mut owner = MachineOwner::from_debugger(*source, gui::ViewMode::ScreenOnly);
    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    let initial = owner.status();
    let generation = initial.generation;
    assert!(owner.publish(&video).unwrap(), "{variant:?}");
    let VideoRead::Frame(initial_picture) = video.try_consume(generation, |info, _| info).unwrap()
    else {
        panic!("{variant:?}: initial inspection was not published");
    };
    assert_eq!(initial_picture.field_number, initial.field_number);
    assert_eq!(initial_picture.cck, initial.cck);
    assert!(!initial_picture.complete);
    assert_eq!(initial_picture.publication, initial.publication + 1);
    assert_eq!(
        (initial_picture.interlaced, initial_picture.field_odd),
        (interlace, first_odd)
    );

    for id in 0..speed.ilog2() {
        assert!(owner
            .execute(initial.request(u64::from(id), HostCommand::Faster))
            .value
            .is_ok());
    }
    let run = owner.execute(initial.request(3, HostCommand::Run));
    assert!(run.value.is_ok() && run.status.running, "{variant:?}");
    assert_eq!(run.status.speed, speed as f64);
    (owner, video, initial_picture)
}

fn completed_interlaced_field_odd(owner: &mut MachineOwner, status: HostStatus) -> bool {
    let reply =
        owner.execute(status.request(4, HostCommand::Observe(HostObservation::MachineState)));
    let HostValue::MachineState(machine) = reply.value.unwrap() else {
        panic!("missing machine state at field {}", status.field_number);
    };
    assert!(machine.denise.frame_cursor.field_finished);
    let field = machine.denise.frame_builder.completed_field.unwrap();
    assert!(field.interlaced && field.uniform);
    field.odd
}

fn accelerated_publication(standard: VideoStandard, period: f64, speed: u64, interlace: bool) {
    let variant = (standard, speed, interlace);
    let (mut owner, video, initial) = start_accelerated_playback(standard, speed, interlace);
    let mut newest_picture = None;
    let mut first_half = None;
    let mut publication = initial.publication;
    let mut previous_field = initial.field_number;
    let mut previous_completion_cck = initial.cck;
    const TICKS_PER_PERIOD: u32 = 24;
    for tick in 0..=2 * TICKS_PER_PERIOD {
        let now = period * (f64::from(tick) / f64::from(TICKS_PER_PERIOD));
        owner.advance(now, || 0.0);
        let status = owner.status();
        assert!(status.running, "{variant:?} at tick {tick}");
        if status.field_number != previous_field {
            assert_eq!(status.field_number, previous_field + 1, "{variant:?}");
            assert!(status.cck > previous_completion_cck, "{variant:?}");
            previous_field = status.field_number;
            previous_completion_cck = status.cck;
            if interlace {
                let odd = completed_interlaced_field_odd(&mut owner, status);
                if previous_field == initial.field_number + 1 {
                    assert_eq!(odd, initial.field_odd, "{variant:?}");
                }
                if let Some(first_odd) = first_half.take() {
                    assert_ne!(odd, first_odd, "{variant:?} at field {previous_field}");
                    newest_picture = Some((previous_field, status.cck, odd));
                } else {
                    first_half = Some(odd);
                }
            } else {
                newest_picture = Some((previous_field, status.cck, false));
            }
        }
        let selected = owner.publish(&video).unwrap();
        let picture = video
            .try_consume(initial.generation, |info, _| info)
            .unwrap();
        if tick > 0 && tick % TICKS_PER_PERIOD == 0 {
            let expected_fields = u64::from(tick / TICKS_PER_PERIOD) * speed;
            let completed_fields = previous_field - initial.field_number;
            assert!(
                (expected_fields..=expected_fields + 1).contains(&completed_fields),
                "{variant:?} at tick {tick}: completed {completed_fields} fields, expected {expected_fields} plus at most one from the starting phase"
            );
            let Some((field_number, cck, odd)) = newest_picture.take() else {
                panic!("{variant:?} at tick {tick}: missing a fresh field or pair");
            };
            assert!(selected, "{variant:?} at tick {tick}");
            let VideoRead::Frame(info) = picture else {
                panic!("{variant:?} at tick {tick}: expected a picture, received {picture:?}");
            };
            publication += 1;
            assert_eq!(
                (info.field_number, info.cck, info.complete),
                (field_number, cck, true),
                "{variant:?} at tick {tick}"
            );
            assert_eq!((info.interlaced, info.field_odd), (interlace, odd));
            assert_eq!(info.publication, publication);
        } else {
            assert!(!selected, "{variant:?} at tick {tick}");
            assert_eq!(picture, VideoRead::Pending, "{variant:?} at tick {tick}");
        }
        assert_eq!(owner.status().publication, publication);
    }
}

#[test]
fn pal_acceleration_publishes_the_latest_complete_picture_at_each_opportunity() {
    for speed in [2, 4] {
        for interlace in [false, true] {
            accelerated_publication(VideoStandard::Pal, 0.020, speed, interlace);
        }
    }
}

#[test]
fn ntsc_acceleration_publishes_the_latest_complete_picture_at_each_opportunity() {
    for speed in [2, 4] {
        for interlace in [false, true] {
            accelerated_publication(VideoStandard::Ntsc, 1.0 / 60.0, speed, interlace);
        }
    }
}

#[test]
fn pal_acceleration_keeps_the_previous_picture_until_an_interlaced_pair_finishes() {
    let (mut owner, video, initial) = start_accelerated_playback(VideoStandard::Pal, 2, true);
    let mut displayed = initial;
    let mut next_ms = 0;
    let mut previous_field = initial.field_number;
    let mut next_odd = initial.field_odd;

    for (deadline_ms, field_offset, should_publish) in
        [(20, 2, true), (40, 3, false), (60, 4, true)]
    {
        let target = initial.field_number + field_offset;
        let (completed, odd) = loop {
            assert!(
                next_ms < deadline_ms,
                "field {target} missed the test deadline"
            );
            owner.advance(f64::from(next_ms) / 1000.0, || 0.0);
            next_ms += 1;
            let status = owner.status();
            assert!(status.running);
            assert!(!owner.publish(&video).unwrap());
            assert_eq!(
                video.try_consume(initial.generation, |_, _| ()).unwrap(),
                VideoRead::Pending
            );
            assert_eq!(owner.status().publication, displayed.publication);
            if status.field_number != previous_field {
                assert_eq!(status.field_number, previous_field + 1);
                previous_field = status.field_number;
                let odd = completed_interlaced_field_odd(&mut owner, status);
                assert_eq!(odd, next_odd, "field {}", status.field_number);
                next_odd = !odd;
                if previous_field == target {
                    break (status, odd);
                }
            }
        };

        // Delay the next wake until the presentation deadline. The owner
        // advances one slice after the observed completion.
        owner.advance(f64::from(deadline_ms) / 1000.0, || 0.0);
        next_ms = deadline_ms + 1;
        let status = owner.status();
        assert_eq!(status.field_number, completed.field_number);
        assert!(status.cck > completed.cck && status.running);
        assert_eq!(owner.publish(&video).unwrap(), should_publish);
        let picture = video
            .try_consume(initial.generation, |info, _| info)
            .unwrap();
        if should_publish {
            let VideoRead::Frame(info) = picture else {
                panic!("expected a complete pair at {deadline_ms} ms, received {picture:?}");
            };
            assert_eq!(info.field_number, completed.field_number);
            assert_eq!(info.cck, completed.cck);
            assert!(info.interlaced && info.complete);
            assert_eq!(info.field_odd, odd);
            assert_eq!(info.publication, displayed.publication + 1);
            displayed = info;
        } else {
            assert!(displayed.complete);
            assert_eq!(completed.field_number, displayed.field_number + 1);
            assert_eq!(picture, VideoRead::Pending);
        }
        assert_eq!(owner.status().publication, displayed.publication);
    }
}
