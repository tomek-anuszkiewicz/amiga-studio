//! Ordered host input, separate from serialized peripheral state.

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
