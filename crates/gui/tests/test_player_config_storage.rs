#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
#[path = "common/preferences.rs"]
mod preferences;
#[path = "common/reopen_preferences.rs"]
mod reopen_preferences;

use eframe::Storage;
use egui_kittest::kittest::NodeT;
use gui::EmulatorApp;
use preferences::MemoryStorage;
use reopen_preferences::reopen;

fn legacy_settings(root: &std::path::Path, rom: &std::path::Path) -> MemoryStorage {
    use gui::player_config::{
        ConfigurationCatalog, JoystickMapping, NamedConfiguration, CONFIG_STORAGE_KEY,
    };
    #[derive(serde::Serialize)]
    struct Legacy<'a> {
        configurations: Vec<NamedConfiguration>,
        mappings: Vec<JoystickMapping>,
        selected: &'a str,
        library_root: &'a std::path::Path,
    }
    let mut catalog = ConfigurationCatalog::default();
    catalog.mappings.truncate(1);
    catalog.mappings[0].name = "Arrow keys and numpad fire".into();
    catalog.mappings[0].keys[4..].copy_from_slice(&[0x0f, 0x3c]);
    catalog.configurations[0].launch.rom = rom.to_str().unwrap().into();
    let mut profile = catalog.configurations[0].clone();
    profile.id = "played-profile".into();
    profile.name = "My A500".into();
    catalog.configurations.push(profile);
    catalog.mappings.push(JoystickMapping {
        id: "extra".into(),
        ..JoystickMapping::default()
    });
    let mut storage = MemoryStorage::new();
    eframe::set_value(
        &mut storage,
        CONFIG_STORAGE_KEY,
        &Legacy {
            configurations: catalog.configurations,
            mappings: catalog.mappings,
            selected: "played-profile",
            library_root: root,
        },
    );
    storage
}

#[test]
fn legacy_catalog_migrates_once_and_survives_restart_before_the_host_flush() {
    use eframe::App;
    use gui::player_config::CONFIG_STORAGE_KEY;
    let root = tempfile::tempdir().unwrap();
    let assets = root.path().join("_shared");
    std::fs::create_dir(&assets).unwrap();
    let rom = assets.join("firmware.rom");
    std::fs::write(&rom, [7; 262144]).unwrap();
    let mut storage = legacy_settings(root.path(), &rom);
    let original = storage.get_string(CONFIG_STORAGE_KEY).unwrap();
    let migrated = reopen(&storage);
    let catalog = migrated.player.catalog.clone();
    assert_eq!(catalog.selected, "played-profile");
    assert_eq!(
        catalog
            .configurations
            .iter()
            .map(|cfg| cfg.id.as_str())
            .collect::<Vec<_>>(),
        ["standard", "played-profile"]
    );
    assert!(catalog
        .configurations
        .iter()
        .all(|cfg| cfg.launch.rom == "_shared/firmware.rom"));
    assert_eq!(
        catalog
            .mappings
            .iter()
            .map(|mapping| mapping.id.as_str())
            .collect::<Vec<_>>(),
        ["arrows", "extra", "wasd"]
    );
    assert_eq!(catalog.mapping("arrows").unwrap().keys[4..], [0x31, 0x32]);
    let installed = root.path().join("configurations.json");
    let installed_bytes = std::fs::read(&installed).unwrap();
    assert_eq!(
        std::fs::read_dir(root.path()).unwrap().count(),
        2,
        "only the assets and portable catalog belong in the library"
    );
    assert_eq!(std::fs::read(&rom).unwrap(), [7; 262144]);

    // Simulate an exit before the first app writes its per-user migration marker.
    let mut restarted = reopen(&storage);
    assert_eq!(restarted.player.catalog, catalog);
    assert_eq!(std::fs::read(&installed).unwrap(), installed_bytes);
    restarted.save(&mut storage);
    assert_eq!(
        storage.get_string(CONFIG_STORAGE_KEY).as_deref(),
        Some(original.as_str())
    );

    let mut edited: serde_json::Value = serde_json::from_slice(&installed_bytes).unwrap();
    edited["configurations"][1]["name"] = "Edited after migration".into();
    std::fs::write(&installed, serde_json::to_vec(&edited).unwrap()).unwrap();
    assert_eq!(
        reopen(&storage).player.catalog.selected().unwrap().name,
        "Edited after migration"
    );
}

#[test]
fn failed_migration_preserves_the_exact_legacy_data_and_occupied_library() {
    use eframe::App;
    use gui::player_config::CONFIG_STORAGE_KEY;
    let root = tempfile::tempdir().unwrap();
    let rom = root.path().join("firmware.rom");
    std::fs::write(&rom, [0; 262144]).unwrap();
    let installed = root.path().join("configurations.json");
    let existing = br#"{"configurations":[],"mappings":[]}"#;
    std::fs::write(&installed, existing).unwrap();
    let mut storage = legacy_settings(root.path(), &rom);
    let original = storage.get_string(CONFIG_STORAGE_KEY).unwrap();
    let mut app = reopen(&storage);
    assert!(app.player.catalog.configurations.is_empty());
    app.save(&mut storage);
    assert_eq!(std::fs::read(&installed).unwrap(), existing);
    assert_eq!(storage.get_string(CONFIG_STORAGE_KEY).unwrap(), original);
    let mut h = egui_kittest::Harness::builder()
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    use egui_kittest::kittest::Queryable;
    common::settle_harness(&mut h);
    assert!(h
        .query_all_by(|node| node
            .value()
            .is_some_and(|value| value.contains("already exists in the previous library")))
        .next()
        .is_some());
    assert!(h.get_by_label("Add game").accesskit_node().is_disabled());
}

#[test]
fn legacy_migration_rejects_an_external_rom_without_creating_a_catalog() {
    use gui::player_config::CONFIG_STORAGE_KEY;
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let rom = external.path().join("firmware.rom");
    std::fs::write(&rom, [4; 262144]).unwrap();
    let storage = legacy_settings(root.path(), &rom);
    let original = storage.get_string(CONFIG_STORAGE_KEY).unwrap();
    let app = reopen(&storage);
    assert!(app.player.catalog.configurations.is_empty());
    assert!(!root.path().join("configurations.json").exists());
    assert_eq!(storage.get_string(CONFIG_STORAGE_KEY).unwrap(), original);
    assert_eq!(std::fs::read(&rom).unwrap(), [4; 262144]);
}

#[test]
fn existing_flat_user_configuration_remains_readable_without_migration() {
    let mut storage = MemoryStorage::new();
    storage.set_string("configuration", r#"(id:"standard",name:"My existing configuration",preset:Standard1Mb,video:Pal,rom:"kick.rom",drives:(true,false,false,false),ports:((device:Mouse,source:SystemMouse),(device:Joystick,source:Keyboard("arrows"))),mouse_sensitivity:1.5,keyboard:[(32,33)],frontend:(release:"",pause:"F5",save:"F6",load:"F9"),gamepad_shortcuts:[])"#.into());
    let configuration: gui::player_config::NamedConfiguration =
        eframe::get_value(&storage, "configuration").unwrap();
    assert_eq!(configuration.id, "standard");
    assert_eq!(configuration.name, "My existing configuration");
    assert_eq!(configuration.launch.rom, "kick.rom");
    assert_eq!(configuration.controls.host.keyboard, vec![(32.into(), 33)]);
    assert_eq!(configuration.controls.host.mouse_sensitivity, 1.5);
    eframe::set_value(&mut storage, "configuration", &configuration);
    assert!(storage
        .get_string("configuration")
        .unwrap()
        .contains("preset:Standard1Mb"));
    assert_eq!(
        eframe::get_value::<gui::player_config::NamedConfiguration>(&storage, "configuration")
            .unwrap(),
        configuration
    );
}

#[test]
fn configuration_creation_mapping_and_hardware_edits_persist_through_real_controls() {
    use eframe::App;
    use egui_kittest::{kittest::Queryable, Harness};
    let mut app = EmulatorApp::default();
    let library = tempfile::tempdir().unwrap();
    app.player.native.library_root = Some(library.path().to_path_buf());
    app.navigate_player(gui::player::PlayerScreen::Configuration);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 1800.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut h);
    h.get_by_label("Create configuration").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(
        h.state()
            .player
            .editor
            .as_ref()
            .unwrap()
            .catalog
            .configurations
            .len(),
        2
    );
    let selected = h
        .state()
        .player
        .editor
        .as_ref()
        .unwrap()
        .catalog
        .selected
        .clone();
    assert_ne!(selected, "standard");
    let name_editor = h
        .get_all_by_value("New configuration")
        .into_iter()
        .find(|node| node.accesskit_node().role() == egui::accesskit::Role::TextInput)
        .unwrap();
    name_editor.focus();
    name_editor.type_text(" edited");
    common::settle_harness(&mut h);
    assert!(h
        .state()
        .player
        .editor
        .as_ref()
        .unwrap()
        .catalog
        .selected()
        .unwrap()
        .name
        .contains("edited"));
    h.get_by_label("DF1: connected").click_accesskit();
    h.get_by_label("Create mapping").click_accesskit();
    common::settle_harness(&mut h);
    assert!(
        h.state()
            .player
            .editor
            .as_ref()
            .unwrap()
            .catalog
            .selected()
            .unwrap()
            .launch
            .drives[1]
    );
    assert_eq!(
        h.state()
            .player
            .editor
            .as_ref()
            .unwrap()
            .catalog
            .mappings
            .len(),
        3
    );
    assert_ne!(
        h.state().player.editor.as_ref().unwrap().catalog.mappings[0].id,
        h.state().player.editor.as_ref().unwrap().catalog.mappings[2].id
    );
    let committed_before = h.state().player.catalog.clone();
    let mut draft_storage = MemoryStorage::new();
    h.state_mut().save(&mut draft_storage);
    let stored_before = reopen(&draft_storage).player.catalog;
    assert_eq!(
        stored_before, committed_before,
        "shutdown persisted a draft"
    );
    h.get_by_label("Save").click_accesskit();
    common::settle_harness(&mut h);
    assert!(h.state().player.editor.is_none());
    let mut storage = MemoryStorage::new();
    h.state_mut().save(&mut storage);
    let restored = reopen(&storage).player.catalog;
    assert_eq!(restored, h.state().player.catalog);
    assert_eq!(restored.selected, selected);
    assert_eq!(
        restored.mappings[2].keys,
        [0x11, 0x21, 0x20, 0x22, 0x26, 0x27]
    );
    assert!(!restored.configurations[0].launch.drives[1]);
}

#[test]
fn saved_catalog_introduces_presets_once_and_keeps_customized_controls() {
    use eframe::App;
    use gui::player::PlayerScreen;
    use gui::player_config::{ConfigurationCatalog, InputSource};

    for customized in [false, true] {
        let library = tempfile::tempdir().unwrap();
        let catalog_path = library.path().join("configurations.json");
        let mut storage = MemoryStorage::new();
        let mut older = ConfigurationCatalog::default();
        older.mappings.truncate(1);
        older.mappings[0].name = "Arrow keys and numpad fire".into();
        older.mappings[0].keys[4..].copy_from_slice(&[0x0f, 0x3c]);
        if customized {
            older.mappings[0].name = "My joystick".into();
            older.mappings[0].threshold = 0.7;
        }
        let mut custom_profile = older.configurations[0].clone();
        custom_profile.id = "custom".into();
        older.selected = custom_profile.id.clone();
        older.configurations.push(custom_profile);
        let original = serde_json::to_vec(&serde_json::json!({
            "configurations": older.configurations,
            "mappings": older.mappings,
        }))
        .unwrap();
        std::fs::write(&catalog_path, &original).unwrap();
        let mut previous = EmulatorApp::default();
        previous.player.native.library_root = Some(library.path().to_path_buf());
        previous.player.catalog.selected = older.selected.clone();
        previous.save(&mut storage);

        let mut app = reopen(&storage);
        let catalog = &app.player.catalog;
        assert_eq!(catalog.selected, "custom");
        assert_eq!(
            catalog.selected().unwrap().controls.ports[1].source,
            InputSource::Keyboard("arrows".into())
        );
        if customized {
            assert_eq!(catalog.mapping("arrows"), older.mapping("arrows"));
            assert_eq!(catalog.mappings.len(), 3);
        } else {
            assert_eq!(catalog.mapping("arrows").unwrap().keys[4..], [0x31, 0x32]);
            assert_eq!(catalog.mappings.len(), 2);
        }
        assert_eq!(
            catalog
                .mappings
                .iter()
                .filter(|mapping| mapping.name == "Arrow keys")
                .count(),
            1
        );
        assert_eq!(
            catalog
                .mappings
                .iter()
                .filter(|mapping| mapping.name == "WASD")
                .count(),
            1
        );
        app.save(&mut storage);
        assert_eq!(std::fs::read(&catalog_path).unwrap(), original);
        assert_eq!(reopen(&storage).player.catalog, app.player.catalog);

        app.navigate_player(PlayerScreen::Configuration);
        let ctx = egui::Context::default();
        common::settle(&mut app, &ctx);
        app.player.editor.as_mut().unwrap().catalog.configurations[1].name =
            "Updated configuration".into();
        app.save_configuration_edit();
        common::settle(&mut app, &ctx);
        assert!(app.player.editor.is_none());
        assert_ne!(std::fs::read(&catalog_path).unwrap(), original);
        app.save(&mut storage);
        assert_eq!(reopen(&storage).player.catalog, app.player.catalog);
    }
}

#[test]
fn editor_mapping_deletion_and_id_allocation_survive_storage_and_reopen() {
    use eframe::App;
    use egui_kittest::{kittest::Queryable, Harness};
    use gui::player::PlayerScreen;

    let mut app = EmulatorApp::default();
    let library = tempfile::tempdir().unwrap();
    app.player.native.library_root = Some(library.path().to_path_buf());
    app.navigate_player(PlayerScreen::Configuration);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut h);
    h.get_by_label("WASD").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Delete mapping").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Create mapping").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Delete mapping").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Save").click_accesskit();
    common::settle_harness(&mut h);
    assert!(h.state().player.editor.is_none());
    assert_eq!(h.state().player.catalog.mappings.len(), 1);

    let mut storage = MemoryStorage::new();
    h.state_mut().save(&mut storage);
    let mut creation = eframe::CreationContext::_new_kittest(egui::Context::default());
    creation.storage = Some(&storage);
    let mut reopened = EmulatorApp::new(&creation);
    assert!(reopened.player.catalog.mapping("wasd").is_none());
    assert!(reopened.player.catalog.mapping("mapping-1").is_none());
    assert_eq!(
        reopened.player.catalog.mapping("arrows"),
        h.state().player.catalog.mapping("arrows")
    );
    reopened.navigate_player(PlayerScreen::Configuration);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), reopened);
    common::settle_harness(&mut h);
    h.get_by_label("Create mapping").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(
        h.state().player.editor.as_ref().unwrap().catalog.mappings[1].id,
        "mapping-2"
    );
}
