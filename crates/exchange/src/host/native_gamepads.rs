//! Native gamepad listener, outside emulated time.

use crate::input_mapping::GamepadSample;
use crate::player_config::{
    PAD_BUTTON_COUNT, PAD_DOWN, PAD_EAST, PAD_LEFT, PAD_LEFT_SHOULDER, PAD_LEFT_THUMB,
    PAD_LEFT_TRIGGER, PAD_NORTH, PAD_RIGHT, PAD_RIGHT_SHOULDER, PAD_RIGHT_THUMB, PAD_RIGHT_TRIGGER,
    PAD_SELECT, PAD_SOUTH, PAD_START, PAD_UP, PAD_WEST,
};
use gilrs::{Axis, Button, EventType, GamepadId};
use std::collections::HashMap;

#[derive(Debug)]
struct Connection {
    serial: u64,
    uuid: [u8; 16],
    identity: String,
}

impl Connection {
    fn new(session: u128, serial: u64, id: GamepadId, uuid: [u8; 16]) -> Self {
        let provider_id = usize::from(id);
        Self {
            serial,
            uuid,
            identity: format!("native-{session}-{serial}-{provider_id}-{uuid:x?}"),
        }
    }
}

#[derive(Debug)]
pub struct NativeGamepads {
    context: gilrs::Gilrs,
    connections: HashMap<GamepadId, Connection>,
    serial: u64,
    session: u128,
}

impl NativeGamepads {
    pub fn new() -> Option<Self> {
        gilrs::GilrsBuilder::new()
            .with_force_feedback(false)
            .build()
            .map(|context| Self {
                context,
                connections: HashMap::new(),
                serial: 0,
                session: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
            })
            .map_err(|error| eprintln!("Native gamepad input unavailable: {error}"))
            .ok()
    }

    pub(super) fn update_samples(&mut self, samples: &mut Vec<GamepadSample>) {
        self.connections
            .retain(|id, _| self.context.gamepad(*id).is_connected());
        let mut sample_count = 0;
        for (id, pad) in self.context.gamepads() {
            let uuid = pad.uuid();
            let connection = self.connections.entry(id).or_insert_with(|| {
                self.serial = self.serial.wrapping_add(1);
                Connection::new(self.session, self.serial, id, uuid)
            });
            if connection.uuid != uuid {
                *connection = Connection::new(self.session, connection.serial, id, uuid);
            }

            let sample = ordered_sample(samples, sample_count, &connection.identity, pad.name());
            sample.axes.resize(4, 0.0);
            sample.axes.copy_from_slice(&[
                pad.value(Axis::LeftStickX),
                -pad.value(Axis::LeftStickY),
                pad.value(Axis::RightStickX),
                -pad.value(Axis::RightStickY),
            ]);
            sample.buttons.resize(PAD_BUTTON_COUNT, false);
            for (index, button) in [
                (PAD_SOUTH, Button::South),
                (PAD_EAST, Button::East),
                (PAD_WEST, Button::West),
                (PAD_NORTH, Button::North),
                (PAD_LEFT_SHOULDER, Button::LeftTrigger),
                (PAD_RIGHT_SHOULDER, Button::RightTrigger),
                (PAD_LEFT_TRIGGER, Button::LeftTrigger2),
                (PAD_RIGHT_TRIGGER, Button::RightTrigger2),
                (PAD_LEFT_THUMB, Button::LeftThumb),
                (PAD_RIGHT_THUMB, Button::RightThumb),
                (PAD_SELECT, Button::Select),
                (PAD_START, Button::Start),
                (PAD_UP, Button::DPadUp),
                (PAD_DOWN, Button::DPadDown),
                (PAD_LEFT, Button::DPadLeft),
                (PAD_RIGHT, Button::DPadRight),
            ] {
                sample.buttons[index] = pad.is_pressed(button);
            }
            sample_count += 1;
        }
        samples.truncate(sample_count);
    }
}

fn ordered_sample<'a>(
    samples: &'a mut Vec<GamepadSample>,
    index: usize,
    identity: &str,
    name: &str,
) -> &'a mut GamepadSample {
    let remaining = &mut samples[index..];
    if remaining
        .first()
        .is_none_or(|sample| sample.identity != identity)
    {
        if let Some(position) = remaining
            .iter()
            .position(|sample| sample.identity == identity)
        {
            remaining[..=position].rotate_right(1);
        } else {
            samples.insert(
                index,
                GamepadSample {
                    identity: identity.into(),
                    name: name.into(),
                    axes: vec![0.0; 4],
                    buttons: vec![false; PAD_BUTTON_COUNT],
                },
            );
        }
    }
    let sample = &mut samples[index];
    if sample.name != name {
        name.clone_into(&mut sample.name);
    }
    sample
}

pub fn listen_gamepads() {
    let Some(mut gamepads) = NativeGamepads::new() else {
        return;
    };
    super::collect_native_gamepad(&mut gamepads, std::time::SystemTime::now());
    while let Some(event) = gamepads.context.next_event_blocking(None) {
        if matches!(event.event, EventType::Disconnected) {
            gamepads.connections.remove(&event.id);
        }
        super::collect_native_gamepad(&mut gamepads, event.time);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/host/test_native_gamepads.rs"]
mod test_native_gamepads;
