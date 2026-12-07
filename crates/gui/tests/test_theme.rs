use gui::theme::AppTheme;

#[test]
fn test_theme_variants() {
    let ctx = egui::Context::default();
    let dark = AppTheme::Dark;
    let light = AppTheme::Light;
    let wb = AppTheme::ClassicWorkbench;

    assert_ne!(dark, light);
    assert_ne!(dark, wb);

    // Verify applying each theme executes without panic
    dark.apply(&ctx);
    light.apply(&ctx);
    wb.apply(&ctx);
}
