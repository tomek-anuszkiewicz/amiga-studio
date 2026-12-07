mod common;
use common::TestContext as _;

#[test]
fn test_left_dock_registers_and_microcode_rendering() {
    let ctx = egui::Context::default();
    let mut app = gui::EmulatorApp::default();
    app.studio.show_microcode = true;

    // Run frame in Developer mode
    let output = ctx.run_test_ui(egui::RawInput::default(), |ui| app.update_ui(ui));
    assert!(
        !output.shapes.is_empty(),
        "Left dock with registers and microcode must render valid shapes"
    );
}

#[test]
fn test_temporal_bar_rendering() {
    let ctx = egui::Context::default();
    let mut app = gui::EmulatorApp::default();
    let output = ctx.run_test_ui(egui::RawInput::default(), |ui| app.update_ui(ui));
    assert!(!output.shapes.is_empty());
}
