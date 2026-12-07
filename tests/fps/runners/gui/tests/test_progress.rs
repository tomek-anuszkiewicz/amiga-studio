use super::{common::TestContext as _, running_owner, GENERATION};
use crate::progress::{
    validate_game_view, validate_running, validate_session, validate_speed, Display,
};
use gui::{host_commands, ScreenScale};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn native_launch_waits_for_continuous_focus_after_a_startup_loss() {
    use crate::progress::StartupFocus;
    let mut focus = StartupFocus::default();
    let after_ms = Duration::from_millis;

    assert!(!focus.observe(false, after_ms(0)));
    assert!(!focus.observe(true, after_ms(20)));
    assert!(!focus.observe(true, after_ms(200)));
    assert!(!focus.observe(false, after_ms(210)));
    assert!(!focus.observe(true, after_ms(220)));
    assert!(!focus.observe(true, after_ms(519)));
    assert!(focus.observe(true, after_ms(520)));
}

#[test]
fn rejects_lost_focus_and_machine_replacement() {
    assert!(validate_session(Some(GENERATION), GENERATION, true).is_ok());
    assert_eq!(
        validate_session(Some(GENERATION), GENERATION, false),
        Err("The Game window lost focus".into())
    );
    assert_eq!(
        validate_session(Some(GENERATION), GENERATION + 1, true),
        Err("Machine generation changed during the benchmark".into())
    );
    assert!(validate_session(Some(GENERATION), GENERATION - 1, true).is_err());
}

#[test]
fn rejects_leaving_game_pausing_or_dropping_from_measurement_speed() {
    let status = running_owner().status();
    assert!(validate_game_view(true, false).is_ok());
    assert!(validate_running(status).is_ok());
    assert!(validate_speed(4.0, 4.0).is_ok());
    assert_eq!(
        validate_game_view(false, false),
        Err("The session left Game view".into())
    );
    assert_eq!(
        validate_game_view(true, true),
        Err("The Game session was paused".into())
    );
    assert!(validate_running(host_commands::HostStatus {
        continuous_run: false,
        ..status
    })
    .is_err());
    assert!(validate_running(host_commands::HostStatus {
        pause_pending: true,
        ..status
    })
    .is_err());
    assert!(validate_running(host_commands::HostStatus {
        halted: true,
        ..status
    })
    .is_err());
    assert_eq!(
        validate_speed(2.0, 4.0),
        Err("Expected Game speed 4×, observed 2×".into())
    );
}

#[test]
fn rejects_viewport_resize_dpi_change_and_game_image_scale_change() {
    let ctx = egui::Context::default();
    let display = |width, dpi, scale| {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 720.0),
            )),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(dpi);
        let _ = ctx.run_test_ui(raw, |_| {});
        Display::current(&ctx, scale)
    };
    let original = display(1280.0, 1.0, ScreenScale::Fit);
    assert!(original
        .validate(&display(1280.0, 1.0, ScreenScale::Fit))
        .is_ok());
    assert!(original
        .validate(&display(1200.0, 1.0, ScreenScale::Fit))
        .is_err());
    assert!(original
        .validate(&display(1280.0, 1.5, ScreenScale::Fit))
        .is_err());
    assert!(original
        .validate(&display(1280.0, 1.0, ScreenScale::One))
        .is_err());
    assert_eq!(
        serde_json::to_value(original).unwrap(),
        serde_json::json!({"pixels_per_point": 1.0, "screen_scale": "Fit"}),
    );
}
