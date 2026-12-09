//! Detached input observations for GUI interaction tests.

use super::MachineObservation;
use machine_loop::game_ports::{GamePorts, PortDevice};

#[derive(Debug)]
pub struct PortInputs {
    pub ciaa_port_a: u8,
    pub direction_pins: [u8; 2],
    pub fire1_pressed: [bool; 2],
}

impl PortInputs {
    pub(super) fn from_core(ports: &GamePorts) -> Self {
        Self {
            ciaa_port_a: ports.sample_ciaa_port_a_inputs(),
            direction_pins: ports.pins.direction_pins,
            fire1_pressed: [ports.fire1_port1(), ports.fire1_port2()],
        }
    }
}

#[derive(Debug)]
pub struct MouseObservation {
    pub pending_x: i64,
    pub left_button: bool,
    pub right_button: bool,
    pub middle_button: bool,
}

impl MachineObservation {
    pub fn port_inputs(&self) -> PortInputs {
        PortInputs::from_core(&self.0.game_ports)
    }

    pub fn ciaa_port_a_input(&self) -> u8 {
        self.0.cia_a.pins.port_a_input
    }

    pub fn key_held(&self, code: u8) -> bool {
        self.0.keyboard.is_key_held(code)
    }

    pub fn joystick_contacts(&self, port: usize) -> Option<u8> {
        let PortDevice::Joystick(joystick) = self.port_device(port)? else {
            return None;
        };
        Some(!joystick.direction_pins() & 0x0f)
    }

    pub fn mouse(&self, port: usize) -> Option<MouseObservation> {
        let PortDevice::Mouse(mouse) = self.port_device(port)? else {
            return None;
        };
        let serialized = serde_json::to_value(mouse).ok()?;
        Some(MouseObservation {
            pending_x: serialized["pending_x"].as_i64()?,
            left_button: mouse.left_button,
            right_button: mouse.right_button,
            middle_button: mouse.middle_button,
        })
    }

    fn port_device(&self, port: usize) -> Option<&PortDevice> {
        match port {
            0 => Some(self.0.game_ports.port1()),
            1 => Some(self.0.game_ports.port2()),
            _ => None,
        }
    }
}
