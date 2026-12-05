//! Connector workloads with a fixed cadence and independently expected pin values.

use super::measurement::{measure, Options, Report, Workload};
use game_ports::{GamePorts, Joystick, Mouse, PortDevice};
use keyboard::Keyboard;
use serde_json::json;

pub const CASES: &[&str] = &[
    "PORT-01-idle",
    "PORT-01-active",
    "KEY-01-idle",
    "KEY-01-active",
];
const PORT_EVENTS: usize = 16;
const PORT_INTERVAL: usize = 512;
const PORT_CCKS: usize = PORT_EVENTS * PORT_INTERVAL;
const KEY_CLOCK_HZ: u32 = 3_546_895;
const KEY_IDLE: usize = 8_192;
const KEY_MESSAGES: usize = 8;
const KEY_MESSAGE_TICKS: usize = 3_000;
const KEY_ACK_LOW_TICKS: usize = 305;
const KEY_CCKS: usize = KEY_IDLE + KEY_MESSAGES * (KEY_MESSAGE_TICKS + KEY_ACK_LOW_TICKS + 1);

fn port_round(active: bool, ports: &mut GamePorts) -> ([u16; PORT_EVENTS], [u8; PORT_EVENTS]) {
    let mut phases = [0; PORT_EVENTS];
    let mut contacts = [0; PORT_EVENTS];
    for event in 0..PORT_EVENTS {
        let forward = event % 2 == 0;
        if active {
            ports.apply_mouse_delta(0, if forward { 4 } else { -4 }, 0);
            ports.set_mouse_buttons(0, forward, false, false);
            ports.set_joystick(1, [forward, false, forward, false, !forward, false]);
        }
        for _ in 0..4 {
            ports.step_cck();
            phases[event] = (phases[event] << 4) | u16::from(ports.pins.direction_pins[0]);
        }
        contacts[event] = (ports.pins.direction_pins[1] << 4)
            | u8::from(ports.fire1_port1())
            | (u8::from(ports.fire1_port2()) << 1);
        for _ in 4..PORT_INTERVAL {
            ports.step_cck();
        }
    }
    (phases, contacts)
}

fn port_workload(case: &'static str, options: &Options, active: bool) -> Result<Report, String> {
    let expected = json!({"units": PORT_CCKS, "event_intervals": PORT_EVENTS});
    measure(
        options,
        Workload {
            id: case,
            fixture: "mouse-reversal-and-joystick-v1",
            unit: "CCK",
            expected,
        },
        || {
            let mut ports = GamePorts::new();
            ports.plug_port1(PortDevice::Mouse(Mouse::new()));
            ports.plug_port2(PortDevice::Joystick(Joystick::new()));
            Ok(ports)
        },
        |ports| Ok(port_round(active, ports)),
        |ports, (phases, contacts)| {
            for event in 0..PORT_EVENTS {
                let expected = match (active, event % 2) {
                    (true, 0) => (0xd57f, 0xa1),
                    (true, _) => (0x75df, 0xf2),
                    (false, _) => (0xffff, 0xf0),
                };
                if (phases[event], contacts[event]) != expected {
                    return Err(format!(
                        "Incorrect mouse phase or joystick contact at interval {event}"
                    ));
                }
            }
            if ports.pins.direction_pins != [0x0f; 2] {
                return Err("Mouse did not consume the scheduled movement".to_owned());
            }
            Ok(json!({"units": PORT_CCKS}))
        },
    )
}

fn keyboard_tick(keyboard: &mut Keyboard, host_high: bool) -> bool {
    let was_high = keyboard.pins.clock_high;
    keyboard.pins.host_data_high = keyboard.pins.data_high && host_high;
    keyboard.step_cck();
    !was_high && keyboard.pins.clock_high
}

fn keyboard_edges(keyboard: &mut Keyboard, ticks: usize) -> (usize, u8, Option<usize>) {
    let mut count = 0;
    let mut word = 0;
    let mut first = None;
    for cck in 0..ticks {
        if keyboard_tick(keyboard, true) {
            count += 1;
            word = (word << 1) | u8::from(keyboard.pins.data_high);
            first.get_or_insert(cck);
        }
    }
    (count, word, first)
}

fn acknowledge(keyboard: &mut Keyboard, ticks: usize) -> bool {
    let mut unexpected_edge = false;
    for _ in 0..ticks {
        unexpected_edge |= keyboard_tick(keyboard, false);
    }
    unexpected_edge | keyboard_tick(keyboard, true)
}

fn keyboard_fixture() -> Result<Keyboard, String> {
    let mut keyboard = Keyboard::new(KEY_CLOCK_HZ);
    for (count, word, ticks, ack) in [(1, 0, 1000, 4), (8, 0x04, 3000, 305), (8, 0x02, 3000, 305)] {
        let (actual_count, actual_word, _) = keyboard_edges(&mut keyboard, ticks);
        if (actual_count, actual_word) != (count, word) || acknowledge(&mut keyboard, ack) {
            return Err("Unexpected keyboard startup stream or acknowledgment".to_owned());
        }
    }
    Ok(keyboard)
}

struct KeyboardWork {
    idle_edges: usize,
    messages: [(usize, u8, Option<usize>); KEY_MESSAGES],
    acknowledgment_edge: bool,
}

fn keyboard_round(active: bool, keyboard: &mut Keyboard) -> KeyboardWork {
    let mut result = KeyboardWork {
        idle_edges: 0,
        messages: [(0, 0, None); KEY_MESSAGES],
        acknowledgment_edge: false,
    };
    if active {
        (result.idle_edges, _, _) = keyboard_edges(keyboard, KEY_IDLE);
        for message in 0..KEY_MESSAGES {
            if message % 2 == 0 {
                keyboard.key_down(0x35);
            } else {
                keyboard.key_up(0x35);
            }
            result.messages[message] = keyboard_edges(keyboard, KEY_MESSAGE_TICKS);
            result.acknowledgment_edge |= acknowledge(keyboard, KEY_ACK_LOW_TICKS);
        }
    } else {
        (result.idle_edges, _, _) = keyboard_edges(keyboard, KEY_CCKS);
    }
    result
}

fn keyboard_workload(
    case: &'static str,
    options: &Options,
    active: bool,
) -> Result<Report, String> {
    let expected = json!({"units": KEY_CCKS, "messages": if active { KEY_MESSAGES } else { 0 }});
    measure(
        options,
        Workload {
            id: case,
            fixture: "idle-and-key-burst-v1",
            unit: "CCK",
            expected,
        },
        keyboard_fixture,
        |keyboard| Ok(keyboard_round(active, keyboard)),
        |keyboard, work| {
            if work.idle_edges != 0
                || work.acknowledgment_edge
                || !keyboard.pins.clock_high
                || !keyboard.pins.data_high
            {
                return Err("Unexpected keyboard pin transition or final levels".to_owned());
            }
            if active {
                let clock_portion = (u64::from(KEY_CLOCK_HZ) * 20).div_ceil(1_000_000) as usize;
                if work.messages[0].2 != Some(2 * clock_portion) {
                    return Err("Keyboard started the first byte on the wrong CCK".to_owned());
                }
                for (index, (edges, word, _)) in work.messages.iter().copied().enumerate() {
                    let expected = if index % 2 == 0 { 0x95 } else { 0x94 };
                    if (edges, word) != (8, expected) {
                        return Err(format!("Incorrect keyboard bits at message {index}"));
                    }
                }
            }
            Ok(json!({"units": KEY_CCKS}))
        },
    )
}

pub fn run(case: &str, options: &Options) -> Result<Report, String> {
    match case {
        "PORT-01-idle" => port_workload("PORT-01-idle", options, false),
        "PORT-01-active" => port_workload("PORT-01-active", options, true),
        "KEY-01-idle" => keyboard_workload("KEY-01-idle", options, false),
        "KEY-01-active" => keyboard_workload("KEY-01-active", options, true),
        _ => Err(format!("Unknown input workload {case}")),
    }
}
