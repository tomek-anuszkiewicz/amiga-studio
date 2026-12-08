//! Ordered host input, separate from serialized peripheral state.

use machine_loop::A500Machine;
use std::collections::VecDeque;

pub const INPUT_QUEUE_CAPACITY: usize = 1024;
pub const DELIVERIES_PER_FIELD: u32 = 3;

/// Input from the window or browser before host controls are resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyboardEvent {
    Key { position: String, pressed: bool },
    ReleaseAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostInputEvent {
    Key {
        code: u8,
        pressed: bool,
    },
    MouseMotion {
        port: usize,
        dx: i32,
        dy: i32,
    },
    MouseButtons {
        port: usize,
        left: bool,
        right: bool,
        middle: bool,
    },
    Joystick {
        port: usize,
        up: bool,
        down: bool,
        left: bool,
        right: bool,
        fire1: bool,
        fire2: bool,
    },
    ReleaseMouse {
        port: usize,
    },
    ReleaseAll,
}

/// Overflow cancels the backlog and releases controls, rather than losing a release.
#[derive(Debug, Default)]
pub(crate) struct InputQueue {
    events: VecDeque<HostInputEvent>,
    pub overflow_count: u64,
}

impl InputQueue {
    pub fn push(&mut self, event: HostInputEvent) {
        if let HostInputEvent::ReleaseMouse { port } = event {
            self.discard_mouse(port);
            if self.events.contains(&HostInputEvent::ReleaseAll) || self.events.contains(&event) {
                return;
            }
        }
        if self.events.len() == INPUT_QUEUE_CAPACITY || event == HostInputEvent::ReleaseAll {
            self.events.clear();
            self.overflow_count = self
                .overflow_count
                .wrapping_add(u64::from(event != HostInputEvent::ReleaseAll));
            self.events.push_back(HostInputEvent::ReleaseAll);
            return;
        }
        self.events.push_back(event);
    }

    pub(crate) fn discard_mouse(&mut self, port: usize) {
        self.events.retain(|event| {
            !matches!(
                event,
                HostInputEvent::MouseMotion { port: pending, .. }
                    | HostInputEvent::MouseButtons { port: pending, .. }
                    if *pending == port
            )
        });
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    pub fn first(&self) -> Option<HostInputEvent> {
        self.events.front().copied()
    }

    pub fn pop(&mut self) -> Option<HostInputEvent> {
        self.events.pop_front()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

/// A local backlog for host events that could not yet enter the input transport.
#[derive(Debug, Default)]
pub struct PendingInput(InputQueue);
impl PendingInput {
    pub fn push(&mut self, event: HostInputEvent) {
        self.0.push(event);
    }
    pub fn first(&self) -> Option<HostInputEvent> {
        self.0.first()
    }
    pub fn pop(&mut self) -> Option<HostInputEvent> {
        self.0.pop()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Only the machine owner applies events. Each button edge reaches a CCK sample.
#[derive(Debug, Default)]
pub(crate) struct InputConsumer {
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
        let field = machine.denise.frame_builder.frame_number;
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
            if machine.denise.frame_builder.frame_number != field {
                return;
            }
        }
        let used = machine.cck.wrapping_sub(start) as usize;
        if used < budget {
            advance(machine, budget - used);
        }
    }
}
