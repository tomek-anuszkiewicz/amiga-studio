#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Automated Verification of UI Persistence via eframe::Storage
//!
//! Tests that user preferences (Theme, ViewMode, Microcode Visibility, Temporal Capacity)
//! roundtrip cleanly across application lifecycles, while emulation state (RAM, Registers,
//! Trace, Execution count) remains strictly clean and transient.

mod common;
#[path = "common/preferences.rs"]
mod preferences;
#[path = "common/reopen_preferences.rs"]
mod reopen_preferences;
use common::TestContext as _;
use eframe::Storage;
use egui_kittest::kittest::NodeT;
use exchange::host_commands::{HistoryCommand, HostCommand, StudioCommand};
use exchange::test_support::NativeFixture;
use gui::{AppTheme, EmulatorApp, ScreenScale, UserPreferences, ViewMode};
use preferences::MemoryStorage;
use reopen_preferences::reopen;

#[test]
fn game_splitter_width_round_trips_through_host_memory_and_clamps_on_resize() {
    use egui::accesskit::{Orientation, Role};
    use egui_kittest::{kittest::Queryable, Harness};

    let game_app = || {
        let mut app = EmulatorApp::default();
        app.set_view_mode(ViewMode::ScreenOnly);
        app
    };
    let panel_edge = |h: &Harness<'_, EmulatorApp>| {
        let splitter = h.get_by_role(Role::Splitter);
        assert_eq!(
            splitter.accesskit_node().orientation(),
            Some(Orientation::Vertical)
        );
        splitter.rect().center()
    };
    let check_display = |h: &Harness<'_, EmulatorApp>| {
        let info = h.state().host.presented.unwrap();
        let image = h
            .output()
            .shapes
            .iter()
            .find_map(|clipped| {
                if let egui::Shape::Mesh(mesh) = &clipped.shape {
                    let bounds = mesh.calc_bounds();
                    (bounds.width() > 50.0 && clipped.clip_rect.expand(0.01).contains_rect(bounds))
                        .then_some(bounds)
                } else {
                    None
                }
            })
            .unwrap();
        assert!(image.right() < panel_edge(h).x);
        assert!(
            (image.width() / image.height() - info.width as f32 / info.height as f32).abs() < 0.001
        );
    };
    let size = egui::vec2(1280.0, 800.0);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(common::show_full_viewport, game_app());
    common::settle_harness(&mut h);
    let machine = common::snapshot(h.state_mut());
    common::wait_harness(&mut h, |app| app.host.presented.is_some());
    let original = panel_edge(&h);
    assert!((size.x - original.x - 220.0).abs() <= 1.0);
    h.hover_at(original);
    h.step();
    h.drag_at(original);
    h.step();
    for offset in [-60.0, 17.0, -190.0] {
        let moved = original + egui::vec2(offset, 0.0);
        h.hover_at(moved);
        h.step();
        assert!((panel_edge(&h).x - moved.x).abs() <= 2.0);
        check_display(&h);
    }
    let moved = original - egui::vec2(207.0, 0.0);
    h.input_mut().events.extend([
        egui::Event::PointerMoved(moved),
        egui::Event::PointerButton {
            pos: moved,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.step();
    assert!((panel_edge(&h).x - moved.x).abs() <= 2.0);
    check_display(&h);
    h.remove_cursor();
    for _ in 0..15 {
        h.step();
        assert!((panel_edge(&h).x - moved.x).abs() <= 2.0);
        check_display(&h);
    }
    let saved_edge = panel_edge(&h);
    assert_eq!(common::snapshot(h.state_mut()), machine);

    // Round-trip through eframe's native storage key for persisted egui memory.
    let mut storage = MemoryStorage::new();
    h.ctx
        .memory(|memory| eframe::set_value(&mut storage, "egui", memory));
    let memory: egui::Memory = eframe::get_value(&storage, "egui").unwrap();
    let mut reopened = Harness::builder()
        .with_size(size)
        .with_context_setup(move |ctx| ctx.memory_mut(|target| *target = memory.clone()))
        .build_ui_state(common::show_full_viewport, game_app());
    common::settle_harness(&mut reopened);
    common::wait_harness(&mut reopened, |app| app.host.presented.is_some());
    assert!((panel_edge(&reopened).x - saved_edge.x).abs() <= 1.0);
    reopened.set_size(egui::vec2(900.0, size.y));
    common::settle_harness(&mut reopened);
    let bounded = panel_edge(&reopened);
    assert!((900.0 - bounded.x - 405.0).abs() <= 2.0);
    check_display(&reopened);
    assert!(reopened
        .ctx
        .content_rect()
        .contains_rect(reopened.get_by_label("Resume").rect()));
    reopened.set_size(egui::vec2(740.0, size.y));
    common::settle_harness(&mut reopened);
    assert!(reopened.query_by_role(Role::Splitter).is_none());
    reopened.get_by_label("Game controls").click_accesskit();
    common::settle_harness(&mut reopened);
    assert!(reopened
        .ctx
        .content_rect()
        .contains_rect(reopened.get_by_label("Resume").rect()));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn library_directory_cancel_discards_the_draft_and_save_reopens_the_committed_root() {
    use eframe::App;
    use egui_kittest::{kittest::Queryable, Harness};
    use gui::player::PlayerScreen;

    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let mut draft = gui::library_edit::GameDraft::new("standard".into());
    draft.name = "Second library game".into();
    draft.save(second.path(), [true; 4]).unwrap();
    let mut app = EmulatorApp::default();
    app.player.native.library_root = Some(first.path().to_path_buf());
    app.navigate_player(PlayerScreen::Library);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1024.0, 760.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut h);
    h.get_by_label("Configurations").click_accesskit();
    common::settle_harness(&mut h);
    assert!(h.query_by_label("Choose library directory...").is_some());
    assert!(h
        .get_all_by_value(first.path().to_str().unwrap())
        .next()
        .is_some());
    let second_path = second.path().to_string_lossy();
    h.state_mut()
        .player
        .editor
        .as_mut()
        .unwrap()
        .transaction
        .library_root = Some(second.path().to_path_buf());
    h.step();
    assert!(h.get_all_by_value(&second_path).next().is_some());
    h.get_by_label("Cancel").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(
        h.state().player.native.library_root.as_deref(),
        Some(first.path())
    );

    common::select_library(&mut h, second.path());
    let mut storage = MemoryStorage::new();
    h.state_mut().save(&mut storage);
    let mut creation = eframe::CreationContext::_new_kittest(egui::Context::default());
    creation.storage = Some(&storage);
    let mut restarted = EmulatorApp::new(&creation);
    common::wait(&mut restarted, &creation.egui_ctx, |app| {
        app.player.native.library.games.len() == 1
    });
    assert_eq!(
        restarted.player.native.library_root.as_deref(),
        Some(second.path())
    );
    assert_eq!(restarted.player.screen, PlayerScreen::Library);
    assert_eq!(
        restarted.player.native.library.games[0].manifest.title,
        "Second library game"
    );
}

#[test]
fn test_user_preferences_roundtrip_via_storage() {
    let mut storage = MemoryStorage::new();

    // 1. Create app with modified user preferences
    let mut app = common::app_with_fixture(
        NativeFixture::default()
            .program(0x001000, &[0x4E, 0x71])
            .data_register(0, 0x12345678)
            .retired_instructions(42),
    );
    common::command(
        &mut app,
        HostCommand::Studio(StudioCommand::History(HistoryCommand::Capacity(50_000))),
    )
    .value
    .unwrap();
    let original = common::inspect(&mut app);
    assert_eq!(original.temporal.capacity(), 50_000);
    assert_eq!(original.cpu.d_long(0), 0x12345678);
    assert_eq!(original.instructions_executed, 42);
    app.game_appearance.theme = AppTheme::ClassicWorkbench;
    app.set_view_mode(ViewMode::ScreenOnly);
    app.game_appearance.screen_scale = ScreenScale::Two;
    app.game_appearance.zoom_factor = 1.25;
    app.studio.appearance = gui::ViewAppearance {
        theme: AppTheme::Light,
        theme_selected: true,
        screen_scale: ScreenScale::Half,
        zoom_factor: 1.5,
    };
    app.studio.show_microcode = false;
    app.studio.temporal_capacity_selection = 50_000;
    app.studio.disasm_pane_width = 520.0;
    app.studio.crt_pane_height = 520.0;
    app.studio.right_dock_bottom_height = 310.0;
    // 2. Persist state via eframe::App::save
    use eframe::App;
    app.save(&mut storage);

    // Verify storage has been populated under APP_KEY
    assert!(storage.get_string(eframe::APP_KEY).is_some());

    // 3. Create a fresh session and simulate restart loading from storage
    let loaded_prefs: Option<UserPreferences> = eframe::get_value(&storage, eframe::APP_KEY);
    assert!(
        loaded_prefs.is_some(),
        "Expected saved UserPreferences in storage"
    );

    let prefs = loaded_prefs.unwrap();
    assert_eq!(prefs.game_appearance.theme, AppTheme::ClassicWorkbench);
    assert_eq!(prefs.view_mode, ViewMode::ScreenOnly);
    assert_eq!(prefs.game_appearance.screen_scale, ScreenScale::Two);
    assert_eq!(prefs.game_appearance.zoom_factor, 1.25);
    assert_eq!(prefs.studio_appearance, app.studio.appearance);
    assert_eq!(prefs.show_microcode, false);
    assert_eq!(prefs.temporal_capacity, 50_000);
    assert_eq!(prefs.disasm_pane_width, 520.0);
    assert_eq!(prefs.crt_pane_height, 520.0);
    assert_eq!(prefs.right_dock_bottom_height, 310.0);

    let mut new_app = EmulatorApp::default();
    new_app.apply_preferences(&prefs);

    // 4. Assert UI preferences are restored
    assert_eq!(new_app.game_appearance.theme, AppTheme::ClassicWorkbench);
    assert_eq!(new_app.view_mode, ViewMode::ScreenOnly);
    assert_eq!(new_app.game_appearance.screen_scale, ScreenScale::Two);
    assert_eq!(new_app.game_appearance.zoom_factor, 1.25);
    assert_eq!(new_app.studio.appearance, app.studio.appearance);
    assert_eq!(new_app.studio.show_microcode, false);
    assert_eq!(new_app.studio.temporal_capacity_selection, 50_000);
    assert_eq!(new_app.studio.disasm_pane_width, 520.0);
    assert_eq!(new_app.studio.crt_pane_height, 520.0);
    assert_eq!(new_app.studio.right_dock_bottom_height, 310.0);

    // 5. Assert Guest Emulation State is CLEAN & TRANSIENT (never persisted)
    let mut fresh_app = EmulatorApp::default();
    let fresh = common::inspect(&mut fresh_app);
    new_app.set_view_mode(ViewMode::Developer);
    let restored = common::inspect(&mut new_app);
    assert_eq!(restored.temporal.capacity(), 50_000);
    assert_eq!(
        restored.cpu.d_long(0),
        fresh.cpu.d_long(0),
        "Guest registers must not be persisted"
    );
    assert_eq!(
        restored.instructions_executed, 0,
        "Instruction count must start at 0"
    );
    assert_eq!(
        restored.cpu.pc(),
        fresh.cpu.pc(),
        "PC must remain fresh default on restart"
    );
    assert_ne!(
        restored.cpu.pc(),
        0x001000,
        "Loaded binary PC must not be persisted"
    );
}

#[test]
fn legacy_storage_initializes_both_views_from_the_common_appearance() {
    let mut storage = MemoryStorage::new();
    storage.set_string(
        eframe::APP_KEY,
        concat!(
            "(theme: ClassicWorkbench, view_mode: Developer, screen_scale: Four, ",
            "show_microcode: false, temporal_capacity: 20000, disasm_pane_width: 430.0, ",
            "crt_pane_height: 360.0, right_dock_bottom_height: 210.0)",
        )
        .to_owned(),
    );
    let context = egui::Context::default();
    // Older builds saved interface zoom through egui's native window settings.
    context.set_zoom_factor(1.5);
    let _ = context.run_test_ui(egui::RawInput::default(), |_| {});
    let mut creation = eframe::CreationContext::_new_kittest(context);
    creation.storage = Some(&storage);
    let mut app = EmulatorApp::new(&creation);
    let expected = gui::ViewAppearance {
        theme: AppTheme::ClassicWorkbench,
        theme_selected: true,
        screen_scale: ScreenScale::Four,
        zoom_factor: 1.5,
    };
    assert_eq!(app.game_appearance, expected);
    assert_eq!(app.studio.appearance, expected);
    assert!(!app.studio.show_microcode);
    assert_eq!(app.studio.temporal_capacity_selection, 20_000);
    assert_eq!(app.studio.disasm_pane_width, 430.0);
    assert_eq!(app.studio.crt_pane_height, 360.0);
    assert_eq!(app.studio.right_dock_bottom_height, 210.0);

    app.game_appearance.zoom_factor = 1.25;
    app.game_appearance.screen_scale = ScreenScale::Half;
    eframe::App::save(&mut app, &mut storage);
    let restarted = reopen(&storage);
    assert_eq!(restarted.game_appearance, app.game_appearance);
    assert_eq!(restarted.studio.appearance, expected);
}

#[test]
fn startup_host_style_yields_to_an_explicit_dark_palette_in_only_its_view() {
    use gui::player::PlayerScreen;

    let context = egui::Context::default();
    let creation = eframe::CreationContext::_new_kittest(context.clone());
    let mut app = EmulatorApp::new(&creation);
    app.navigate_player(PlayerScreen::Session);
    let draw = |app: &mut EmulatorApp| {
        context.run_test_ui(
            egui::RawInput {
                system_theme: Some(egui::Theme::Light),
                ..Default::default()
            },
            |ui| app.update_ui(ui),
        )
    };
    let switch_to = |app: &mut EmulatorApp, view| {
        app.set_view_mode(view);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let _ = draw(app);
            if app.host.is_idle() && app.host.status.view == view {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    switch_to(&mut app, ViewMode::ScreenOnly);
    let host_style = egui::Theme::Light.default_style();
    assert_eq!(context.global_style().visuals, host_style.visuals);
    assert_eq!(context.global_style().spacing, host_style.spacing);

    app.game_appearance.theme_selected = true;
    let _ = draw(&mut app);
    assert!(context.global_style().visuals.dark_mode);
    assert_eq!(
        context.global_style().visuals.panel_fill,
        AppTheme::Dark.tokens().panel_bg
    );

    switch_to(&mut app, ViewMode::Developer);
    assert_eq!(context.global_style().visuals, host_style.visuals);

    switch_to(&mut app, ViewMode::ScreenOnly);
    assert!(context.global_style().visuals.dark_mode);

    let mut storage = MemoryStorage::new();
    eframe::App::save(&mut app, &mut storage);
    let restarted = reopen(&storage);
    assert!(restarted.game_appearance.theme_selected);
    assert!(!restarted.studio.appearance.theme_selected);
}

#[test]
fn test_default_preferences_fallback_when_storage_empty() {
    let storage = MemoryStorage::new();
    let loaded_prefs: Option<UserPreferences> = eframe::get_value(&storage, eframe::APP_KEY);
    assert!(loaded_prefs.is_none());

    let default_prefs = UserPreferences::default();
    assert_eq!(default_prefs.game_appearance.theme, AppTheme::Dark);
    assert_eq!(
        default_prefs.studio_appearance,
        default_prefs.game_appearance
    );
    assert_eq!(default_prefs.view_mode, ViewMode::Developer);
    assert_eq!(default_prefs.show_microcode, true);
    assert_eq!(default_prefs.temporal_capacity, 25_000);
}

#[test]
fn test_persist_egui_memory_enabled() {
    use eframe::App;
    let app = EmulatorApp::default();
    assert!(
        app.persist_egui_memory(),
        "persist_egui_memory must be true so splitter positions and collapsing headers persist"
    );
}

#[test]
fn native_catalog_and_host_preferences_survive_separately_after_relocating_the_library() {
    use eframe::App;
    use gui::player::PlayerScreen;
    let original = tempfile::tempdir().unwrap();
    let root = original.path().join("Library");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("kick.rom"), [1; 262144]).unwrap();
    let mut app = EmulatorApp::default();
    app.player.native.library_root = Some(root.clone());
    app.game_appearance.theme = AppTheme::Light;
    app.navigate_player(PlayerScreen::Configuration);
    let ctx = egui::Context::default();
    common::settle(&mut app, &ctx);
    let draft = &mut app.player.editor.as_mut().unwrap().catalog;
    draft.configurations[0].name = "Renamed preset".into();
    draft.configurations[0].launch.rom = "kick.rom".into();
    draft.mappings[0].threshold = 0.7;
    app.supply_restore_kickstart(&root.join("kick.rom"))
        .unwrap();
    app.save_configuration_edit();
    common::settle(&mut app, &ctx);
    assert!(app.player.editor.is_none());
    let mut storage = MemoryStorage::new();
    app.save(&mut storage);
    assert!(storage
        .get_string(gui::player_config::CONFIG_STORAGE_KEY)
        .is_none());
    let host = storage.get_string("native_player_settings").unwrap();
    assert!(!host.contains("Renamed preset") && !host.contains("kick.rom"));
    let persisted = std::fs::read(root.join("configurations.json")).unwrap();
    let text = std::str::from_utf8(&persisted).unwrap();
    assert!(text.contains("\"kick.rom\""));
    assert!(!text.contains("library_root") && text.len() < 4096);
    let reopened = reopen(&storage);
    assert_eq!(
        reopened.player.native.library_root.as_deref(),
        Some(root.as_path())
    );
    assert_eq!(reopened.game_appearance.theme, AppTheme::Light);
    assert_eq!(reopened.player.catalog, app.player.catalog);
    assert_eq!(reopened.player.catalog.configurations[0].id, "standard");
    assert!(reopened.player.native.restore_kickstart.is_none());
    assert!(reopened.player.disks.is_empty());
    assert_eq!(reopened.player.mounted, [None, None, None, None]);

    let destination = tempfile::tempdir().unwrap();
    let moved = destination.path().join("Moved library");
    std::fs::rename(&root, &moved).unwrap();
    let mut different_user = EmulatorApp::default();
    different_user.navigate_player(PlayerScreen::Configuration);
    let mut h = egui_kittest::Harness::builder().build_ui_state(
        |ui, app: &mut EmulatorApp| app.update_ui(ui),
        different_user,
    );
    common::settle_harness(&mut h);
    common::select_library(&mut h, &moved);
    let reopened = h.state();
    assert_eq!(reopened.player.catalog, app.player.catalog);
    assert_eq!(
        reopened.player.catalog.selected().unwrap().name,
        "Renamed preset"
    );
    assert_eq!(
        reopened.game_appearance.theme,
        EmulatorApp::default().game_appearance.theme
    );
    assert_eq!(std::fs::read(moved.join("kick.rom")).unwrap(), [1; 262144]);
}

#[test]
fn studio_appearance_can_select_each_theme() {
    let mut app = EmulatorApp::default();
    common::settle(&mut app, &egui::Context::default());
    assert_eq!(app.studio.appearance.theme, AppTheme::Dark);
    app.studio.appearance.theme = AppTheme::Light;
    assert_eq!(app.studio.appearance.theme, AppTheme::Light);
    app.studio.appearance.theme = AppTheme::ClassicWorkbench;
    assert_eq!(app.studio.appearance.theme, AppTheme::ClassicWorkbench);
}
