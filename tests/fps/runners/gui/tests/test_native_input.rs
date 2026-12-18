use super::native_input::{self, Phase};
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

#[test]
fn records_pointer_input_when_armed_and_ignores_focus_events() {
    let ctx = egui::Context::default();
    let event = WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Pressed,
        button: MouseButton::Left,
    };
    native_input::observe_native_event(&ctx, &event, None);
    assert!(native_input::interruption(&ctx, Phase::GuestStartup).is_none());
    native_input::watch(&ctx);
    for focused in [true, false] {
        native_input::observe_native_event(&ctx, &WindowEvent::Focused(focused), None);
        assert!(native_input::interruption(&ctx, Phase::GuestStartup).is_none());
    }

    native_input::observe_native_event(&ctx, &event, None);
    let interruption = native_input::interruption(&ctx, Phase::GuestStartup).unwrap();
    assert_eq!(
        serde_json::to_value(interruption).unwrap(),
        serde_json::json!({"event": "pointer_button", "stage": "guest_startup"}),
    );
    native_input::stop_watching(&ctx);
    native_input::observe_native_event(&ctx, &event, None);
    assert!(native_input::interruption(&ctx, Phase::GuestStartup).is_none());
}
