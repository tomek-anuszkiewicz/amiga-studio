//! Detached player input selections and controller bindings.

use crate::host_keys::HostKey;
use crate::machine_config::DeviceKind;
use serde::{Deserialize, Serialize};

pub const MAX_CONTROLLER_AXIS: usize = 15;

pub const PAD_SOUTH: usize = 0;
pub const PAD_EAST: usize = 1;
pub const PAD_WEST: usize = 2;
pub const PAD_NORTH: usize = 3;
pub const PAD_LEFT_SHOULDER: usize = 4;
pub const PAD_RIGHT_SHOULDER: usize = 5;
pub const PAD_LEFT_TRIGGER: usize = 6;
pub const PAD_RIGHT_TRIGGER: usize = 7;
pub const PAD_SELECT: usize = 8;
pub const PAD_START: usize = 9;
pub const PAD_LEFT_THUMB: usize = 10;
pub const PAD_RIGHT_THUMB: usize = 11;
pub const PAD_UP: usize = 12;
pub const PAD_DOWN: usize = 13;
pub const PAD_LEFT: usize = 14;
pub const PAD_RIGHT: usize = 15;
pub const PAD_BUTTON_COUNT: usize = 16;

const DEFAULT_PAD_AXES: [usize; 2] = [0, 1];
const DEFAULT_AXIS_THRESHOLD: f32 = 0.5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputSource {
    None,
    SystemMouse,
    Keyboard(String),
    Gamepad { identity: String, mapping: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortBinding {
    pub device: DeviceKind,
    pub source: InputSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JoystickMapping {
    pub id: String,
    pub name: String,
    /// Physical Amiga key positions: up, down, left, right, fire 1, fire 2.
    pub keys: [u8; 6],
    /// Standard controller button indices in the same order.
    pub buttons: [usize; 6],
    pub axes: [usize; 2],
    pub threshold: f32,
}

impl Default for JoystickMapping {
    fn default() -> Self {
        use crate::host_keys::{
            SCANCODE_ARROW_DOWN, SCANCODE_ARROW_LEFT, SCANCODE_ARROW_RIGHT, SCANCODE_ARROW_UP,
            SCANCODE_KEY_X, SCANCODE_KEY_Z,
        };
        Self {
            id: "arrows".into(),
            name: "Arrow keys".into(),
            keys: [
                SCANCODE_ARROW_UP,
                SCANCODE_ARROW_DOWN,
                SCANCODE_ARROW_LEFT,
                SCANCODE_ARROW_RIGHT,
                SCANCODE_KEY_Z,
                SCANCODE_KEY_X,
            ],
            buttons: [PAD_UP, PAD_DOWN, PAD_LEFT, PAD_RIGHT, PAD_SOUTH, PAD_EAST],
            axes: DEFAULT_PAD_AXES,
            threshold: DEFAULT_AXIS_THRESHOLD,
        }
    }
}

impl JoystickMapping {
    pub fn wasd(id: String) -> Self {
        use crate::host_keys::{
            SCANCODE_KEY_A, SCANCODE_KEY_D, SCANCODE_KEY_J, SCANCODE_KEY_K, SCANCODE_KEY_S,
            SCANCODE_KEY_W,
        };
        Self {
            id,
            name: "WASD".into(),
            keys: [
                SCANCODE_KEY_W,
                SCANCODE_KEY_S,
                SCANCODE_KEY_A,
                SCANCODE_KEY_D,
                SCANCODE_KEY_J,
                SCANCODE_KEY_K,
            ],
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrontendAction {
    Release,
    Pause,
    Save,
    Load,
    Debug,
}

impl FrontendAction {
    pub const CONTROLLER_ACTIONS: &[Self] = &[
        Self::Release,
        Self::Pause,
        Self::Save,
        Self::Load,
        #[cfg(not(target_arch = "wasm32"))]
        Self::Debug,
    ];
    pub const EDITABLE_KEYS: [Self; 4] = [Self::Release, Self::Pause, Self::Save, Self::Load];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamepadShortcut {
    pub identity: String,
    pub button: usize,
    pub action: FrontendAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontendBindings {
    pub release: String,
    pub pause: String,
    pub save: String,
    pub load: String,
}

impl FrontendBindings {
    pub fn binding(&self, action: FrontendAction) -> &str {
        match action {
            FrontendAction::Release => &self.release,
            FrontendAction::Pause => &self.pause,
            FrontendAction::Save => &self.save,
            FrontendAction::Load => &self.load,
            FrontendAction::Debug => "",
        }
    }

    pub fn assign(&mut self, action: FrontendAction, key: String) {
        match action {
            FrontendAction::Release => self.release = key,
            FrontendAction::Pause => self.pause = key,
            FrontendAction::Save => self.save = key,
            FrontendAction::Load => self.load = key,
            FrontendAction::Debug => {}
        }
    }
}

impl Default for FrontendBindings {
    fn default() -> Self {
        Self {
            release: String::new(),
            pause: "F5".into(),
            save: "F6".into(),
            load: "F9".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlConfiguration {
    pub ports: [PortBinding; 2],
    pub host: HostInputSettings,
}

impl ControlConfiguration {
    pub fn uses_mapping(&self, id: &str) -> bool {
        self.ports.iter().any(|port| match &port.source {
            InputSource::Keyboard(mapping) | InputSource::Gamepad { mapping, .. } => mapping == id,
            InputSource::None | InputSource::SystemMouse => false,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostInputSettings {
    pub mouse_sensitivity: f32,
    /// Host physical key position to guest raw keycode overrides.
    pub keyboard: Vec<(HostKey, u8)>,
    pub frontend: FrontendBindings,
    pub gamepad_shortcuts: Vec<GamepadShortcut>,
}

impl Default for ControlConfiguration {
    fn default() -> Self {
        Self {
            ports: [
                PortBinding {
                    device: DeviceKind::Mouse,
                    source: InputSource::SystemMouse,
                },
                PortBinding {
                    device: DeviceKind::Joystick,
                    source: InputSource::Keyboard("arrows".into()),
                },
            ],
            host: HostInputSettings::default(),
        }
    }
}

impl Default for HostInputSettings {
    fn default() -> Self {
        Self {
            gamepad_shortcuts: Vec::new(),
            mouse_sensitivity: 1.0,
            keyboard: Vec::new(),
            frontend: FrontendBindings::default(),
        }
    }
}
