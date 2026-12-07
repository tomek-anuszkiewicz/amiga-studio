use gui::ViewMode;

#[test]
fn view_mode_distinguishes_game_and_studio() {
    let mut mode = ViewMode::ScreenOnly;
    assert_eq!(mode, ViewMode::ScreenOnly);
    mode = ViewMode::Developer;
    assert_eq!(mode, ViewMode::Developer);
}
