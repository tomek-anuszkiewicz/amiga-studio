//! Shared physical keyboard policy for window and browser events.

use crate::host_input::KeyboardEvent;
use crate::host_keys::{amiga_key_code, frontend_key_position};
use crate::player_config::{FrontendAction, FrontendBindings};
use std::collections::HashMap;

#[cfg(not(target_arch = "wasm32"))]
mod desktop;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use desktop::{begin_editor_collection, text_edit};
#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{receive_pointer_press, StudioKeyCommand, StudioKeyboardPolicy};

#[derive(Debug, Clone, serde::Deserialize)]
pub struct PhysicalKey {
    pub physical: String,
    pub logical: String,
    pub pressed: bool,
    pub repeat: bool,
    pub synthetic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCommand {
    Release,
    Pause,
    QuickSave,
    QuickLoad,
    #[cfg(not(target_arch = "wasm32"))]
    Studio(StudioKeyCommand),
    SaveState,
    LoadState,
    ZoomIn,
    ZoomOut,
    NormalZoom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyRoute {
    Command { action: KeyCommand, pressed: bool },
    Gameplay(KeyboardEvent),
    Consumed,
    Rejected(&'static str),
}

#[derive(Debug, Clone)]
pub struct KeyboardPolicy {
    pub focused: bool,
    pub gui_owns_input: bool,
    pub session: bool,
    pub running: bool,
    pub pause_pending: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub studio: StudioKeyboardPolicy,
    pub native_mouse_captured: bool,
    pub bindings: FrontendBindings,
    pub additional_guest_positions: Vec<String>,
}

impl KeyboardPolicy {
    pub(crate) fn frontend_active(&self) -> bool {
        self.focused && self.session && !self.gui_owns_input
    }

    pub(crate) fn gameplay_active(&self) -> bool {
        self.frontend_active() && self.running && !self.pause_pending
    }

    fn native_capture_active(&self) -> bool {
        self.native_mouse_captured && self.gameplay_active()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeldKey {
    Available,
    Guest,
    Command(KeyCommand),
    Blocked,
    Recorded,
}

#[derive(Debug, Default, Clone)]
pub struct KeyboardRouter {
    held: HashMap<String, HeldKey>,
}

#[derive(Debug, Clone)]
pub(crate) struct KeyboardDecision {
    pub route: KeyRoute,
    pub generation: u64,
}

#[derive(Debug, Default, Clone)]
pub(crate) enum KeyRecording {
    #[default]
    Idle,
    Waiting,
    Received(String),
    Cancelled,
}

/// Both platforms use this inbox before sending a key to their egui adapter.
#[derive(Debug, Default, Clone)]
pub(crate) struct KeyboardInbox {
    router: KeyboardRouter,
    policy: Option<KeyboardPolicy>,
    generation: u64,
    pending: Vec<KeyboardDecision>,
    recording: KeyRecording,
}

const KEYBOARD_INBOX_ID: &str = "keyboard_routing_inbox";

pub(crate) fn with_inbox<T>(ctx: &egui::Context, f: impl FnOnce(&mut KeyboardInbox) -> T) -> T {
    ctx.data_mut(|data| {
        f(data.get_temp_mut_or_default::<KeyboardInbox>(egui::Id::unique(KEYBOARD_INBOX_ID)))
    })
}

/// Returns whether the key belongs to gameplay or an application command.
pub fn receive_key(ctx: &egui::Context, mut key: PhysicalKey, generation: Option<u64>) -> bool {
    match key.physical.as_str() {
        "SuperLeft" => key.physical = "MetaLeft".into(),
        "SuperRight" => key.physical = "MetaRight".into(),
        _ => {}
    }
    with_inbox(ctx, |inbox| inbox.receive(key, generation))
}

/// Updates ownership immediately, including between application frames.
pub fn receive_focus(ctx: &egui::Context, focused: bool, generation: Option<u64>) {
    with_inbox(ctx, |inbox| inbox.set_focus(focused, generation));
}

impl KeyboardInbox {
    #[cfg(windows)]
    pub(crate) fn native_capture_active(&self) -> bool {
        self.policy
            .as_ref()
            .is_some_and(KeyboardPolicy::native_capture_active)
    }

    pub(crate) fn start_recording(&mut self) {
        self.router.suspend();
        self.recording = KeyRecording::Waiting;
    }

    pub(crate) fn stop_recording(&mut self) {
        self.recording = KeyRecording::Idle;
    }

    pub(crate) fn take_recording(&mut self) -> KeyRecording {
        match self.recording {
            KeyRecording::Received(_) => {
                std::mem::replace(&mut self.recording, KeyRecording::Waiting)
            }
            KeyRecording::Cancelled => std::mem::take(&mut self.recording),
            KeyRecording::Idle => KeyRecording::Idle,
            KeyRecording::Waiting => KeyRecording::Waiting,
        }
    }

    pub fn set_policy(&mut self, policy: KeyboardPolicy, generation: u64) {
        if self.generation != generation {
            self.cancel_recording();
            self.router.suspend();
            self.pending.clear();
            self.generation = generation;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let policy = self.retain_queued_view(policy);
        if let Some(previous) = &self.policy {
            let context_changed = (previous.frontend_active() && !policy.frontend_active())
                || (previous.gameplay_active() && !policy.gameplay_active());
            #[cfg(not(target_arch = "wasm32"))]
            let context_changed =
                context_changed || previous.studio.developer != policy.studio.developer;
            if previous.focused && !policy.focused {
                self.set_focus(false, None);
            } else if context_changed {
                self.suspend_guest();
            }
        }
        self.policy = Some(policy);
    }

    fn suspend_guest(&mut self) {
        self.router.suspend();
        self.pending.retain(|decision| {
            !matches!(
                decision.route,
                KeyRoute::Gameplay(KeyboardEvent::Key { .. })
            )
        });
    }

    fn set_focus(&mut self, focused: bool, generation: Option<u64>) {
        if generation.is_some_and(|generation| generation != self.generation) {
            return;
        }
        if let Some(policy) = &mut self.policy {
            if policy.focused == focused {
                return;
            }
            policy.focused = focused;
            // The platform may never report releases outside our window. Repeats
            // and synthesized presses cannot establish fresh gameplay input.
            self.router.release();
            if !focused {
                policy.native_mouse_captured = false;
                self.cancel_recording();
                self.release_pending();
            }
        }
    }

    fn cancel_recording(&mut self) {
        if !matches!(self.recording, KeyRecording::Idle) {
            self.recording = KeyRecording::Cancelled;
        }
    }

    fn receive(&mut self, key: PhysicalKey, generation: Option<u64>) -> bool {
        if generation.is_some_and(|generation| generation != self.generation) {
            return false;
        }
        let Some(policy) = &mut self.policy else {
            return false;
        };
        if policy.focused
            && matches!(
                self.recording,
                KeyRecording::Waiting | KeyRecording::Received(_)
            )
        {
            if self.router.capture_key(&key) && matches!(self.recording, KeyRecording::Waiting) {
                self.recording = KeyRecording::Received(key.physical);
            }
            return true;
        }
        let route = self.router.route(&key, policy);
        match route {
            KeyRoute::Consumed => return true,
            KeyRoute::Rejected(_) => return false,
            KeyRoute::Command {
                pressed: true,
                action,
            } => {
                use KeyCommand::*;
                match action {
                    #[cfg(not(target_arch = "wasm32"))]
                    Studio(StudioKeyCommand::ToggleView) => {
                        self.router.switch_view(policy);
                    }
                    Pause => {
                        policy.pause_pending = true;
                        self.router.suspend();
                    }
                    command if command.opens_keyboard_dialog() => {
                        policy.gui_owns_input = true;
                        self.router.suspend();
                    }
                    _ => {}
                }
            }
            KeyRoute::Command { pressed: false, .. } => return true,
            _ => {}
        }
        if self.pending.len() >= crate::host_input::INPUT_QUEUE_CAPACITY {
            self.router.suspend();
            self.release_pending();
        } else {
            self.pending.push(KeyboardDecision {
                route,
                generation: self.generation,
            });
        }
        true
    }

    fn release_pending(&mut self) {
        self.pending.clear();
        self.pending.push(KeyboardDecision {
            route: KeyRoute::Gameplay(KeyboardEvent::ReleaseAll),
            generation: self.generation,
        });
    }

    pub fn take(&mut self) -> Vec<KeyboardDecision> {
        std::mem::take(&mut self.pending)
    }
}

impl KeyboardRouter {
    pub fn release(&mut self) {
        self.held.clear();
    }

    fn suspend(&mut self) {
        for state in self.held.values_mut() {
            if !matches!(state, HeldKey::Command(_) | HeldKey::Recorded) {
                *state = HeldKey::Blocked;
            }
        }
    }

    fn capture_key(&mut self, key: &PhysicalKey) -> bool {
        if !key.pressed {
            self.held.remove(&key.physical);
            return false;
        }
        let fresh = !key.repeat && !key.synthetic && !self.held.contains_key(&key.physical);
        if fresh {
            self.held.insert(key.physical.clone(), HeldKey::Recorded);
        }
        fresh
    }

    pub fn route(&mut self, key: &PhysicalKey, policy: &KeyboardPolicy) -> KeyRoute {
        if key.synthetic && key.pressed {
            return KeyRoute::Rejected("synthetic_focus_press");
        }
        let previous = if key.pressed {
            self.held.get(&key.physical).copied()
        } else {
            self.held.remove(&key.physical)
        };
        if previous == Some(HeldKey::Recorded) {
            return KeyRoute::Consumed;
        }
        if let Some(HeldKey::Command(action)) = previous {
            return if key.pressed {
                KeyRoute::Consumed
            } else {
                KeyRoute::Command {
                    action,
                    pressed: false,
                }
            };
        }
        if !policy.frontend_active() {
            if key.pressed && !key.repeat {
                self.held.insert(key.physical.clone(), HeldKey::Blocked);
            }
            return KeyRoute::Rejected(if !policy.focused {
                "window_inactive"
            } else if !policy.session {
                "not_session_screen"
            } else {
                "gui_owns_input"
            });
        }
        #[cfg(target_arch = "wasm32")]
        if key.physical == F12_POSITION {
            return KeyRoute::Consumed;
        }
        let is_gameplay_key = amiga_key_code(&key.physical).is_some()
            || policy.additional_guest_positions.contains(&key.physical);
        if key.repeat || (key.pressed && previous.is_some()) {
            return if policy.gameplay_active() && is_gameplay_key {
                KeyRoute::Consumed
            } else {
                KeyRoute::Rejected("duplicate_edge_or_repeat")
            };
        }
        if key.pressed {
            if let Some(action) = self.command(&key.physical, policy) {
                self.held
                    .insert(key.physical.clone(), HeldKey::Command(action));
                return KeyRoute::Command {
                    action,
                    pressed: true,
                };
            }
            let held = if is_gameplay_key && policy.gameplay_active() {
                HeldKey::Guest
            } else {
                HeldKey::Available
            };
            self.held.insert(key.physical.clone(), held);
        }
        if !policy.running {
            return KeyRoute::Rejected("machine_not_running");
        }
        if policy.pause_pending {
            return KeyRoute::Rejected("pause_pending");
        }
        if !is_gameplay_key {
            return KeyRoute::Rejected("unmapped_physical_key");
        }
        if !key.pressed && previous != Some(HeldKey::Guest) {
            return KeyRoute::Consumed;
        }
        KeyRoute::Gameplay(KeyboardEvent::Key {
            position: key.physical.clone(),
            pressed: key.pressed,
        })
    }

    fn held(&self, physical: &str) -> bool {
        self.held
            .get(physical)
            .is_some_and(|key| !matches!(key, HeldKey::Blocked | HeldKey::Recorded))
    }

    fn command(&self, physical: &str, policy: &KeyboardPolicy) -> Option<KeyCommand> {
        #[cfg(not(target_arch = "wasm32"))]
        if physical == F12_POSITION {
            return Some(KeyCommand::Studio(StudioKeyCommand::ToggleView));
        }
        let control = self.held("ControlLeft") || self.held("ControlRight");
        let command = control
            || (!(cfg!(windows) && policy.native_capture_active())
                && (self.held("MetaLeft") || self.held("MetaRight")));
        if command {
            if let Some((_, action)) = COMMAND_SHORTCUTS
                .iter()
                .find(|(position, _)| *position == physical)
            {
                return Some(*action);
            }
        }
        if let Some(action) = FrontendAction::EDITABLE_KEYS.into_iter().find(|action| {
            frontend_key_position(policy.bindings.binding(*action)) == Some(physical)
                && !(*action == FrontendAction::Release
                    && physical == "Escape"
                    && policy.native_capture_active())
        }) {
            return action.key_command();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(command) = self.studio_command(physical, policy) {
            return Some(KeyCommand::Studio(command));
        }
        None
    }
}

impl KeyCommand {
    fn opens_keyboard_dialog(self) -> bool {
        let opens_dialog = self == Self::LoadState;
        #[cfg(not(target_arch = "wasm32"))]
        let opens_dialog = opens_dialog || self == Self::SaveState;
        opens_dialog
    }
}

impl FrontendAction {
    pub(crate) fn key_command(self) -> Option<KeyCommand> {
        match self {
            Self::Release => Some(KeyCommand::Release),
            Self::Pause => Some(KeyCommand::Pause),
            Self::Save => Some(KeyCommand::QuickSave),
            Self::Load => Some(KeyCommand::QuickLoad),
            Self::Debug => None,
        }
    }
}

pub(crate) const F12_POSITION: &str = "F12";

pub(crate) const COMMAND_SHORTCUTS: &[(&str, KeyCommand)] = &[
    ("KeyS", KeyCommand::SaveState),
    ("KeyL", KeyCommand::LoadState),
    ("Equal", KeyCommand::ZoomIn),
    ("NumpadAdd", KeyCommand::ZoomIn),
    ("Minus", KeyCommand::ZoomOut),
    ("NumpadSubtract", KeyCommand::ZoomOut),
    ("Digit0", KeyCommand::NormalZoom),
    ("Numpad0", KeyCommand::NormalZoom),
];
