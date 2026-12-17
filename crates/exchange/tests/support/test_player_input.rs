#![allow(clippy::unwrap_used)]
use crate::input::HostInputEvent;
use crate::input_mapping::{GamepadInfo, InputMapping};
use crate::machine_config::DeviceKind;
use crate::player_config::{ControlConfiguration, InputSource, JoystickMapping, PortBinding};
use crate::worker::input::InputConsumer;
use save_state::machine::MachineSetup;

fn rom() -> Vec<u8> {
    let mut rom = vec![0; 262144];
    rom[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    rom
}
#[test]
fn keyboard_and_selected_gamepad_reach_independent_ports_and_release_both() {
    let ports = [
        PortBinding {
            device: DeviceKind::Joystick,
            source: InputSource::Keyboard("arrows".into()),
        },
        PortBinding {
            device: DeviceKind::Joystick,
            source: InputSource::Gamepad {
                identity: "player-two".into(),
                mapping: "arrows".into(),
            },
        },
    ];
    let controls = ControlConfiguration {
        ports,
        ..Default::default()
    };
    let mut mapping = InputMapping::default();
    mapping.configure(
        &controls,
        &[
            JoystickMapping::default(),
            JoystickMapping::wasd("wasd".into()),
        ],
    );
    mapping.update_devices(vec![
        GamepadInfo {
            identity: "wrong-pad".into(),
            name: "Other".into(),
        },
        GamepadInfo {
            identity: "player-two".into(),
            name: "Selected".into(),
        },
    ]);
    assert!(mapping
        .gamepad("wrong-pad", &[1.0, 0.0], &[true])
        .is_empty());
    mapping.gamepad("player-two", &[0.0, 0.0], &[false; 16]);
    let mut events = mapping.keyboard(0x31.into(), true); // Z is keyboard Fire 1.
    assert!(events
        .iter()
        .all(|e| !matches!(e, HostInputEvent::Key { .. })));
    events.extend(mapping.gamepad("player-two", &[1.0, 0.0], &[true]));
    let mut session = MachineSetup {
        config: config::A500Config::default(),
        ports: controls
            .ports
            .clone()
            .map(|binding| binding.device.into_core()),
        drives: [true; 4],
        rom: rom(),
        disks: std::array::from_fn(|_| None),
    }
    .prepare()
    .unwrap();

    session.machine.run();
    let mut input = InputConsumer::default();
    for event in events {
        input.pending.push(event);
    }
    input.run_slice(
        &mut session.machine,
        8,
        machine_loop::A500Machine::run_slice,
    );
    assert!(session.machine.game_ports.fire1_port1());
    assert!(session.machine.game_ports.fire1_port2());
    assert_eq!(session.machine.memory_bus.cia_a.pins.port_a_input & 0xc0, 0);
    assert_ne!(
        session.machine.game_ports.pins.direction_pins[0],
        session.machine.game_ports.pins.direction_pins[1]
    );
    input.release(&mut session.machine);
    assert!(!session.machine.game_ports.fire1_port1());
    assert!(!session.machine.game_ports.fire1_port2());
    mapping.release();
    assert!(
        mapping
            .gamepad("player-two", &[1.0, 0.0], &[true])
            .is_empty(),
        "held state must not replay after capture loss"
    );
    mapping.gamepad("player-two", &[0.0, 0.0], &[false; 16]);
    assert!(!mapping
        .gamepad("player-two", &[0.0, 0.0], &[true])
        .is_empty());
    assert_eq!(
        mapping.update_devices(vec![]),
        vec![HostInputEvent::ReleaseAll]
    );
}
