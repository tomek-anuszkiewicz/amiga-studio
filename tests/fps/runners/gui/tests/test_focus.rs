use super::common::TestContext as _;
use super::focus::{self, native as native_focus};
use std::time::Duration;

#[test]
fn records_transient_focus_loss_between_gui_passes() {
    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    raw.viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .focused = Some(true);
    focus::watch_focus(&ctx);
    let _ = ctx.run_test_ui(raw.clone(), |_| assert!(focus::focused(&ctx)));
    native_focus::watch_native_input(&ctx);
    native_focus::observe_native_event(&ctx, &winit::event::WindowEvent::Focused(false), None);
    let interruption =
        native_focus::native_interruption(&ctx, native_focus::Phase::Warmup).unwrap();
    assert_eq!(
        serde_json::to_value(interruption).unwrap(),
        serde_json::json!({"event": "focus_lost", "stage": "warmup"}),
    );
    let _ = ctx.run_test_ui(raw.clone(), |_| assert!(!focus::focused(&ctx)));
    native_focus::stop_watching_native_input(&ctx);
    focus::stop_watching_focus(&ctx);
    let _ = ctx.run_test_ui(raw, |_| assert!(focus::focused(&ctx)));
}

#[test]
fn records_pointer_input_only_after_steady_focus_and_omits_button_details() {
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    raw.viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .focused = Some(true);
    let _ = ctx.run_test_ui(raw, |_| {});
    let event = WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Pressed,
        button: MouseButton::Left,
    };
    native_focus::observe_native_event(&ctx, &event, None);
    assert!(native_focus::native_interruption(&ctx, native_focus::Phase::GuestStartup).is_none());
    native_focus::watch_native_input(&ctx);
    native_focus::observe_native_event(&ctx, &event, None);
    let interruption =
        native_focus::native_interruption(&ctx, native_focus::Phase::GuestStartup).unwrap();
    assert_eq!(
        serde_json::to_value(interruption).unwrap(),
        serde_json::json!({"event": "pointer_button", "stage": "guest_startup"}),
    );
}

#[test]
fn native_focus_deadline_preserves_the_initial_stage_in_the_report() {
    let timeout = native_focus::Interruption::initial_focus_timeout;
    assert!(timeout(Duration::from_secs(30)).is_none());
    assert_eq!(
        serde_json::to_value(timeout(Duration::from_secs(60)).unwrap()).unwrap(),
        serde_json::json!({"event": "initial_focus_timeout", "stage": "initial_focus"}),
    );
}
