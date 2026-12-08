//! Draft input recording and application for the configuration editor.

use crate::configuration_edit::ConfigurationEdit;
use crate::host_keys::{amiga_key_code, host_key_name, record_frontend_key, HostKey};
use crate::input_mapping::{GamepadInput, GamepadRecording};
use crate::keyboard_input::{with_inbox, F12_POSITION};
use crate::player_config::{
    controller_axis_name, controller_button_name, validate_controls, ConfigurationCatalog,
    FrontendAction, GamepadShortcut, JoystickMapping, JOYSTICK_CONTACTS,
};

#[derive(Debug)]
pub enum BindingTarget {
    Frontend(usize, FrontendAction),
    Override {
        profile: usize,
        row: Option<usize>,
        destination: u8,
    },
    ControllerShortcut {
        profile: usize,
        row: Option<usize>,
    },
    JoystickKey(String, usize),
    JoystickButton(String, usize),
    JoystickAxis(String, usize),
}

#[derive(Debug)]
pub struct BindingRecording {
    pub(crate) controller: Option<GamepadRecording>,
    target: BindingTarget,
    pub(crate) label: String,
    pub(crate) error: Option<String>,
}

pub enum RecordedInput {
    Keyboard(String),
    Controller(usize),
}

impl BindingRecording {
    pub(crate) fn keyboard(ctx: &egui::Context, target: BindingTarget, label: String) -> Self {
        with_inbox(ctx, |inbox| inbox.start_recording());
        Self {
            controller: None,
            target,
            label,
            error: None,
        }
    }

    pub(crate) fn gamepad(
        ctx: &egui::Context,
        target: BindingTarget,
        label: String,
        identity: &str,
        input: GamepadInput,
    ) -> Self {
        Self {
            controller: Some(GamepadRecording {
                identity: identity.into(),
                input,
                started: ctx.cumulative_pass_nr(),
            }),
            target,
            label,
            error: None,
        }
    }

    pub(crate) fn apply(
        &self,
        catalog: &mut ConfigurationCatalog,
        input: RecordedInput,
    ) -> Result<(), String> {
        // Validate a proposed assignment before touching the draft, including
        // every named configuration that uses a shared mapping.
        let mut proposed = catalog.clone();
        match (&self.target, input) {
            (target, RecordedInput::Keyboard(key)) => {
                if cfg!(not(target_arch = "wasm32")) && key == F12_POSITION {
                    return Err("F12 is reserved. Press another key.".into());
                }
                let physical_key = || {
                    amiga_key_code(&key).ok_or_else(|| {
                        format!(
                            "{} cannot be assigned here. Press a supported physical key.",
                            host_key_name(&key)
                        )
                    })
                };
                match target {
                    BindingTarget::Frontend(profile, action) => {
                        if *action == FrontendAction::Release && key == "Escape" {
                            return Err("Escape is reserved for the guest or browser. Choose another mouse release key.".into());
                        }
                        let binding = record_frontend_key(&key).ok_or_else(|| {
                            format!(
                                "{} cannot be used as an emulator shortcut. Press another key.",
                                host_key_name(&key)
                            )
                        })?;
                        proposed.configurations[*profile]
                            .controls
                            .host
                            .frontend
                            .assign(*action, binding.into());
                    }
                    BindingTarget::Override {
                        profile,
                        row,
                        destination,
                    } => {
                        if !HostKey::valid_position(&key) {
                            return Err("Press a supported physical key.".into());
                        }
                        let host = HostKey::Position(key);
                        let overrides =
                            &mut proposed.configurations[*profile].controls.host.keyboard;
                        if let Some(row) = row {
                            overrides[*row].0 = host;
                        } else {
                            overrides.push((host, *destination));
                        }
                    }
                    BindingTarget::JoystickKey(id, index) => {
                        let key = physical_key()?;
                        let mapping = draft_mapping(&mut proposed, id)?;
                        if let Some(previous) = mapping
                            .keys
                            .iter()
                            .enumerate()
                            .position(|(row, &used)| row != *index && used == key)
                        {
                            return Err(format!(
                                "{} is assigned to {} in {}. Change that binding first or press another key.",
                                crate::host_keys::host_name_for_code(key), JOYSTICK_CONTACTS[previous], mapping.name
                            ));
                        }
                        mapping.keys[*index] = key;
                    }
                    _ => return Err("Press a controller input.".into()),
                }
            }
            (target, RecordedInput::Controller(input)) => match target {
                BindingTarget::ControllerShortcut { profile, row } => {
                    let device = self.controller.as_ref().ok_or("Select a controller.")?;
                    let shortcuts = &mut proposed.configurations[*profile]
                        .controls
                        .host
                        .gamepad_shortcuts;
                    if let Some(row) = row {
                        shortcuts[*row].button = input;
                    } else {
                        shortcuts.push(GamepadShortcut {
                            identity: device.identity.clone(),
                            button: input,
                            action: FrontendAction::Release,
                        });
                    }
                }
                BindingTarget::JoystickButton(id, index) => {
                    let mapping = draft_mapping(&mut proposed, id)?;
                    if let Some(previous) = mapping
                        .buttons
                        .iter()
                        .enumerate()
                        .position(|(row, &used)| row != *index && used == input)
                    {
                        return Err(format!(
                            "{} is assigned to {} in {}. Change that binding first or press another button.",
                            controller_button_name(input), JOYSTICK_CONTACTS[previous], mapping.name
                        ));
                    }
                    mapping.buttons[*index] = input;
                }
                BindingTarget::JoystickAxis(id, index) => {
                    let mapping = draft_mapping(&mut proposed, id)?;
                    if mapping.axes[1 - index] == input && mapping.axes[*index] != input {
                        return Err(format!(
                            "{} is already used for {} movement. Move another axis.",
                            controller_axis_name(input),
                            if *index == 0 {
                                "vertical"
                            } else {
                                "horizontal"
                            }
                        ));
                    }
                    mapping.axes[*index] = input;
                }
                _ => return Err("Press a key.".into()),
            },
        }

        for (before, after) in catalog.configurations.iter().zip(&proposed.configurations) {
            if let Err(error) = validate_controls(&after.controls, &proposed.mappings) {
                if validate_controls(&before.controls, &catalog.mappings)
                    .as_ref()
                    .err()
                    != Some(&error)
                {
                    return Err(format!("{} — {error}", after.name));
                }
            }
        }
        *catalog = proposed;
        Ok(())
    }
}

fn draft_mapping<'a>(
    catalog: &'a mut ConfigurationCatalog,
    id: &str,
) -> Result<&'a mut JoystickMapping, String> {
    catalog
        .mappings
        .iter_mut()
        .find(|mapping| mapping.id == id)
        .ok_or_else(|| "This joystick mapping is unavailable.".into())
}

pub fn finish_recording(editor: &mut ConfigurationEdit, ctx: &egui::Context) {
    editor.recording = None;
    with_inbox(ctx, |inbox| inbox.stop_recording());
    ctx.request_repaint();
}
