use super::{common::TestContext as _, running_owner, GENERATION};
use crate::progress::{
    validate_game_view, validate_running, validate_session, validate_speed, Display,
};
use exchange::commands::HostStatus;
use gui::ScreenScale;

#[test]
fn rejects_machine_replacement() {
    assert!(validate_session(Some(GENERATION), GENERATION).is_ok());
    assert_eq!(
        validate_session(Some(GENERATION), GENERATION + 1),
        Err("Machine generation changed during the benchmark".into())
    );
    assert!(validate_session(Some(GENERATION), GENERATION - 1).is_err());
}

#[test]
fn rejects_leaving_game_pausing_or_dropping_from_measurement_speed() {
    let status = running_owner().status;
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
    assert!(validate_running(HostStatus {
        continuous_run: false,
        ..status
    })
    .is_err());
    assert!(validate_running(HostStatus {
        pause_pending: true,
        ..status
    })
    .is_err());
    assert!(validate_running(HostStatus {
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
