#![allow(clippy::unwrap_used, clippy::panic)]

use super::host_session;
use super::video_read::{InspectPicture, VideoRead};

use crate::commands::{HostCommand, HostObservation, HostRequest, HostValue};
use crate::input::{HostInputEvent, InputQueue, INPUT_QUEUE_CAPACITY};
use crate::test_support::binary_fixture::LoadBinaryFixture;
use crate::worker::input::InputConsumer;
use crate::worker::MachineOwner;
use config::VideoStandard;
use host_session::session;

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
    assert_eq!(session.machine.memory_bus.cia_a.pins.port_a_input & 0x40, 0);
    assert_eq!(
        session.machine.memory_bus.paula.pins.pot_input_high & 0x0500,
        0
    );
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
    assert_eq!(
        session.machine.memory_bus.cia_a.pins.port_a_input & 0x40,
        0x40
    );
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
                    assert!(source.machine.memory_bus.write_custom_word(
                        config::custom_reg::denise::REGISTER_BPLCON0,
                        config::mask::bplcon0::BIT_LACE
                    ));
                }
                let variant = (standard, interlace, lifecycle);
                let (first_field_origin, first_odd, first_budget) = {
                    // Watch Denise reach field assembly without the host scheduler.
                    let mut probe = source.machine.clone();
                    for _ in 0..probe.memory_bus.agnus.field_ccks() {
                        if probe.memory_bus.denise.sync.field_started() {
                            break;
                        }
                        probe.step_cck();
                    }
                    assert!(
                        probe.memory_bus.denise.sync.field_started(),
                        "{variant:?}: receiver did not start field assembly at {:?}",
                        probe.memory_bus.denise.sync
                    );
                    (
                        probe.cck,
                        probe.memory_bus.denise.frame_builder.field_odd,
                        u64::from(probe.memory_bus.agnus.field_ccks() / 3),
                    )
                };
                let mut owner =
                    MachineOwner::from_debugger(*source, crate::commands::ViewMode::ScreenOnly);
                let video = MachineOwner::new_video_exchange();
                let initial = owner.status();
                let generation = initial.generation;
                assert!(!owner.publish(&video).unwrap());
                owner
                    .execute(initial.request(0, HostCommand::CurrentPicture { cck: initial.cck }))
                    .value
                    .unwrap();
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
    let mut owner = MachineOwner::from_debugger(*source, crate::commands::ViewMode::ScreenOnly);
    let video = MachineOwner::new_video_exchange();
    let initial = owner.status();
    owner
        .execute(initial.request(0, HostCommand::CurrentPicture { cck: initial.cck }))
        .value
        .unwrap();
    assert!(owner.publish(&video).unwrap());
    assert_eq!(
        video.try_consume(1, |_, _| ()).unwrap(),
        VideoRead::Frame(())
    );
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
    assert_eq!(
        session.machine.memory_bus.denise.pins.game_port_inputs[1],
        0x06
    );
    assert_eq!(session.machine.memory_bus.cia_a.pins.port_a_input & 0x80, 0);
    assert_eq!(
        session.machine.memory_bus.paula.pins.pot_input_high & 0x4000,
        0
    );
    input.pending.push(HostInputEvent::ReleaseAll);
    input.run_slice(
        &mut session.machine,
        1,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(session.machine.game_ports.pins.direction_pins[1], 0x0f);
    assert_eq!(
        session.machine.memory_bus.cia_a.pins.port_a_input & 0x80,
        0x80
    );
    assert_eq!(
        session.machine.memory_bus.paula.pins.pot_input_high & 0x4000,
        0x4000
    );
}

#[test]
fn a_field_boundary_preserves_the_remaining_ordered_input_for_the_next_slice() {
    let mut session = session(VideoStandard::Pal);
    session.toggle_run();
    let initial_field = session.machine.memory_bus.denise.frame_builder.frame_number;
    let mut saw_field_start = false;
    let before_boundary = (0..machine_loop::emulator_loop::MAX_FRAME_SLICE_CCK).any(|_| {
        let mut sync = session.machine.memory_bus.denise.sync;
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
        session.machine.memory_bus.denise.frame_builder.frame_number,
        initial_field
    );
    assert!(
        !session
            .machine
            .memory_bus
            .denise
            .frame_cursor
            .field_finished
    );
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
    assert!(
        session
            .machine
            .memory_bus
            .denise
            .frame_cursor
            .field_finished
    );
    assert_eq!(
        session.machine.memory_bus.denise.frame_builder.frame_number,
        initial_field + 1
    );
    assert_eq!(session.machine.memory_bus.cia_a.pins.port_a_input & 0x40, 0);
    assert!(!input.pending.is_empty());
    input.run_slice(
        &mut session.machine,
        1,
        machine_loop::A500Machine::run_slice,
    );
    assert_eq!(session.machine.cck, boundary + 1);
    assert_eq!(
        session.machine.memory_bus.cia_a.pins.port_a_input & 0x40,
        0x40
    );
    assert!(input.pending.is_empty());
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
    assert_eq!(session.machine.memory_bus.denise.joy0dat(), 0);
    assert!(input.pending.is_empty());
}

#[test]
fn repeated_mouse_release_on_second_port_freezes_its_quadrature_without_releasing_joystick() {
    use save_state::machine::DeviceKind;
    let mut session = session(VideoStandard::Pal);
    save_state::machine::reconcile_ports(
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
