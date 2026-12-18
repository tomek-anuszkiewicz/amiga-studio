#![allow(clippy::unwrap_used)]

use super::ordered_sample;
use crate::input_mapping::{GamepadCapture, GamepadInfo, GamepadInput, GamepadRecording};
use crate::player_config::{PAD_EAST, PAD_SOUTH};
use crate::shared::queues::{queues, Wake};

const IDENTITY: &str = "native-test-pad";
const NAME: &str = "Test controller";

#[test]
fn repeated_ordered_sample_preserves_values_and_storage() {
    let mut samples = Vec::new();
    let sample = ordered_sample(&mut samples, 0, IDENTITY, NAME);
    assert_eq!(sample.identity, IDENTITY);
    assert_eq!(sample.name, NAME);
    assert_eq!(sample.axes, [0.0; 4]);
    assert_eq!(sample.buttons, [false; 16]);

    sample.axes[1] = -0.5;
    sample.buttons[PAD_SOUTH] = true;
    let identity = sample.identity.as_ptr();
    let name = sample.name.as_ptr();
    let axes = sample.axes.as_ptr();
    let buttons = sample.buttons.as_ptr();
    let list = samples.as_ptr();

    let sample = ordered_sample(&mut samples, 0, IDENTITY, NAME);
    assert_eq!(sample.axes, [0.0, -0.5, 0.0, 0.0]);
    let mut expected_buttons = [false; 16];
    expected_buttons[PAD_SOUTH] = true;
    assert_eq!(sample.buttons, expected_buttons);
    assert_eq!(sample.identity.as_ptr(), identity);
    assert_eq!(sample.name.as_ptr(), name);
    assert_eq!(sample.axes.as_ptr(), axes);
    assert_eq!(sample.buttons.as_ptr(), buttons);
    assert_eq!(samples.as_ptr(), list);
    assert_eq!(samples.len(), 1);
}

#[test]
fn retained_native_sample_records_fresh_press_and_reuses_device_list() {
    let (frontend, _worker) = queues(Wake::new(|_| {}));
    let sender = frontend.input;
    let recording = GamepadRecording {
        identity: IDENTITY.into(),
        input: GamepadInput::Button,
        started: 1,
    };
    let device_storage = |devices: &[GamepadInfo]| {
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].identity, IDENTITY);
        assert_eq!(devices[0].name, NAME);
        (
            devices.as_ptr(),
            devices[0].identity.as_ptr(),
            devices[0].name.as_ptr(),
        )
    };
    let initial_device_storage = {
        let mut mailboxes = sender.shared.mailboxes.lock().unwrap();
        let sample = ordered_sample(&mut mailboxes.gamepad_samples, 0, IDENTITY, NAME);
        sample.buttons[PAD_SOUTH] = true;
        assert!(mailboxes.sample_gamepads(None, false, true));
        assert!(mailboxes.gamepad_samples[0].buttons[PAD_SOUTH]);
        device_storage(&mailboxes.mapping.available)
    };

    assert!(sender.apply_input_activation(false, false, false, None, None, Some(&recording)));
    assert!(sender.take_gamepad_recording(&recording).is_none());

    {
        let mut mailboxes = sender.shared.mailboxes.lock().unwrap();
        mailboxes.gamepad_samples[0].buttons[PAD_SOUTH] = false;
        for fresh in [false, true] {
            assert!(!mailboxes.sample_gamepads(None, false, fresh));
            assert_eq!(mailboxes.gamepad_samples[0].axes, [0.0; 4]);
            assert_eq!(mailboxes.gamepad_samples[0].buttons, [false; 16]);
            assert_eq!(
                device_storage(&mailboxes.mapping.available),
                initial_device_storage
            );
        }

        mailboxes.gamepad_samples[0].buttons[PAD_EAST] = true;
        assert!(mailboxes.sample_gamepads(None, false, true));
        let mut expected_buttons = [false; 16];
        expected_buttons[PAD_EAST] = true;
        assert_eq!(mailboxes.gamepad_samples[0].axes, [0.0; 4]);
        assert_eq!(mailboxes.gamepad_samples[0].buttons, expected_buttons);
        assert_eq!(
            device_storage(&mailboxes.mapping.available),
            initial_device_storage
        );
    }
    assert!(matches!(
        sender.take_gamepad_recording(&recording),
        Some(GamepadCapture::Input(PAD_EAST))
    ));
}
