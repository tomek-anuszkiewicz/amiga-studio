//! Deliver queued control edges on the machine timeline.

use crate::input::{HostInputEvent, InputQueue};
use machine_loop::A500Machine;

/// Only the machine owner applies events. Each button edge reaches a CCK sample.
#[derive(Debug, Default)]
pub struct InputConsumer {
    pub pending: InputQueue,
}

impl InputConsumer {
    pub fn release(&mut self, machine: &mut A500Machine) {
        self.pending.clear();
        Self::release_controls(machine);
    }

    fn release_controls(machine: &mut A500Machine) {
        machine.keyboard.release_keys();
        machine.game_ports.release_controls();
    }

    pub fn run_slice(
        &mut self,
        machine: &mut A500Machine,
        budget: usize,
        mut advance: impl FnMut(&mut A500Machine, usize) -> usize,
    ) {
        let field = machine.memory_bus.denise.frame_builder.frame_number;
        let start = machine.cck;
        while machine.running && machine.cck.wrapping_sub(start) < budget as u64 {
            let Some(event) = self.pending.pop() else {
                break;
            };
            match event {
                HostInputEvent::Key { code, pressed } => {
                    if pressed {
                        machine.keyboard.key_down(code);
                    } else {
                        machine.keyboard.key_up(code);
                    }
                }
                HostInputEvent::MouseMotion { port, dx, dy } => {
                    machine.game_ports.apply_mouse_delta(port, dx, dy)
                }
                HostInputEvent::MouseButtons {
                    port,
                    left,
                    right,
                    middle,
                } => machine
                    .game_ports
                    .set_mouse_buttons(port, left, right, middle),
                HostInputEvent::Joystick {
                    port,
                    up,
                    down,
                    left,
                    right,
                    fire1,
                    fire2,
                } => machine
                    .game_ports
                    .set_joystick(port, [up, down, left, right, fire1, fire2]),
                HostInputEvent::ReleaseMouse { port } => {
                    machine.game_ports.release_mouse(port);
                }
                HostInputEvent::ReleaseAll => Self::release_controls(machine),
            }
            let previous_cck = machine.cck;
            advance(machine, 1);
            if machine.running && machine.cck.wrapping_sub(previous_cck) != 1 {
                self.pending.clear();
                return;
            }
            if machine.memory_bus.denise.frame_builder.frame_number != field {
                return;
            }
        }
        let used = machine.cck.wrapping_sub(start) as usize;
        if used < budget {
            advance(machine, budget - used);
        }
    }
}
