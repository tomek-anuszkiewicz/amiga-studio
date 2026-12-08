#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use eframe::{App, Storage};
use egui::accesskit::Role;
use egui_kittest::{
    kittest::{By, NodeT, Queryable},
    Harness,
};
use gui::file_actions::{FileDialogMode, FilePicker};
use gui::game_library::{GameLibrary, GameManifest};
use gui::host_commands::{HostCommand, StudioCommand};
use gui::player::PlayerScreen;
use gui::player_config::{ConfigurationCatalog, NamedConfiguration};
use gui::EmulatorApp;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SIZE: usize = 262_144;
const LEGACY: &str = "_shared/kickstart-1.3.rom";
const ADOPTED: &str = "kickstarts/kickstart-1.3.rom";

#[derive(Default)]
struct MemoryStorage(HashMap<String, String>);

impl Storage for MemoryStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }

    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }

    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }

    fn flush(&mut self) {}
}

fn reopen(storage: &MemoryStorage) -> EmulatorApp {
    let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
    context.storage = Some(storage);
    EmulatorApp::new(&context)
}

fn open(root: &Path) -> EmulatorApp {
    open_with_picker(root, None)
}

fn open_with_picker(root: &Path, selection: Option<(FileDialogMode, PathBuf)>) -> EmulatorApp {
    let mut storage = MemoryStorage::default();
    #[derive(serde::Serialize)]
    struct NativeSettings<'a> {
        root: Option<&'a Path>,
        selected: &'a str,
        migrated_legacy: bool,
    }
    eframe::set_value(
        &mut storage,
        "native_player_settings",
        &NativeSettings {
            root: Some(root),
            selected: "standard",
            migrated_legacy: true,
        },
    );
    if let Some((expected_mode, path)) = selection {
        let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
        context.storage = Some(&storage);
        let picker = FilePicker::new(move |_, mode| {
            assert_eq!(mode, expected_mode);
            Some(vec![path.clone()])
        });
        EmulatorApp::with_file_picker(&context, picker)
    } else {
        reopen(&storage)
    }
}

fn rom(marker: u8) -> Vec<u8> {
    let mut bytes = vec![0; SIZE];
    bytes[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    bytes[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    bytes[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    bytes[0x200] = marker;
    bytes
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    path.to_path_buf()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn inventory(root: &Path) -> Value {
    read_json(&root.join("kickstarts.json"))
}

fn digest_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

fn custom_record(reference: &str, source: &Path) -> Value {
    json!({
        "reference": reference,
        "recognition": "custom",
        "support": "unverified",
        "sha256": digest_hex(&Sha256::digest(fs::read(source).unwrap())),
    })
}

fn two_profiles(standard: &str, other: &str) -> ConfigurationCatalog {
    let mut catalog = ConfigurationCatalog::default();
    catalog.configurations[0].name = "First profile".into();
    catalog.configurations[0].launch.rom = standard.into();
    let mut second = NamedConfiguration {
        id: "other".into(),
        name: "Second profile".into(),
        ..Default::default()
    };
    second.launch.rom = other.into();
    catalog.configurations.push(second);
    catalog
}

fn persist(root: &Path, catalog: &ConfigurationCatalog) -> PathBuf {
    let mut data = serde_json::to_value(catalog).unwrap();
    data.as_object_mut().unwrap().remove("selected");
    write(&root.join("configurations.json"), data.to_string())
}

fn game(root: &Path, id: &str, profile: &str) -> PathBuf {
    game_fixture(root, id, profile, None)
}

fn game_fixture(root: &Path, id: &str, profile: &str, disk_marker: Option<u8>) -> PathBuf {
    let directory = root.join(id);
    let (disks, mounted) = if let Some(marker) = disk_marker {
        write(&directory.join("disks/Startup.adf"), vec![marker; 901_120]);
        (
            json!([{"id": "startup", "filename": "Startup.adf"}]),
            json!(["startup", null, null, null]),
        )
    } else {
        (json!([]), json!([null, null, null, null]))
    };
    let manifest: GameManifest = serde_json::from_value(json!({
        "id": id,
        "title": id,
        "configuration": profile,
        "disks": disks,
        "mounted": mounted,
    }))
    .unwrap();
    write(
        &directory.join("game.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
}

fn harness(app: EmulatorApp) -> Harness<'static, EmulatorApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1120.0, 900.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut harness);
    harness
}

fn click(harness: &mut Harness<'_, EmulatorApp>, label: &str) {
    harness
        .get_by_role_and_label(Role::Button, label)
        .click_accesskit();
    common::settle_harness(harness);
}

fn choose_profile(harness: &mut Harness<'_, EmulatorApp>, current: &str, next: &str) {
    harness
        .get(By::new().role(Role::ComboBox).value(current))
        .click_accesskit();
    common::settle_harness(harness);
    click(harness, next);
}

fn wait_for_dialog_button(harness: &mut Harness<'_, EmulatorApp>, label: &str) {
    // A new modal's sizing pass can follow host settlement.
    let deadline = Instant::now() + Duration::from_secs(10);
    while harness
        .query_by_role_and_label(Role::Button, label)
        .is_none_or(|button| button.accesskit_node().is_hidden())
    {
        assert!(
            Instant::now() < deadline,
            "Dialog button {label:?} did not appear"
        );
        harness.step();
    }
}

fn open_rom_choices(harness: &mut Harness<'_, EmulatorApp>) {
    harness
        .get_by_role_and_label(Role::ComboBox, "Kickstart")
        .click();
    common::settle_harness(harness);
}

fn choose_rom(harness: &mut Harness<'_, EmulatorApp>, name: &str) {
    open_rom_choices(harness);
    harness.get_by_role_and_label(Role::Button, name).click();
    common::settle_harness(harness);
}

fn add_kickstart(harness: &mut Harness<'_, EmulatorApp>, source: &Path) -> Result<(), String> {
    let add = harness.get_by_role_and_label(Role::Button, "Add Kickstart");
    assert!(!add.accesskit_node().is_disabled());
    // Deliver the prepared path returned by the native file picker.
    let result = harness.state_mut().import_kickstart(source);
    common::settle_harness(harness);
    result
}

fn try_delete_first_kickstart(harness: &mut Harness<'_, EmulatorApp>) {
    harness
        .query_all_by_label("Delete Kickstart")
        .next()
        .unwrap()
        .click_accesskit();
    common::settle_harness(harness);
}

fn assert_session(harness: &mut Harness<'_, EmulatorApp>, title: &str, disk: &str, marker: u8) {
    let app = harness.state_mut();
    assert_eq!(
        app.player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .manifest
            .title,
        title
    );
    assert_eq!(app.player.mounted[0].as_deref(), Some(disk));
    assert!(app.player.disks.iter().any(|entry| entry.id == disk));
    let state = common::snapshot(app);
    assert!(state.floppy.drives[0].disk_inserted);
    assert_eq!(
        save_state::disk_image::tracks_match_adf(&state.floppy.drives[0], &vec![marker; 901_120]),
        Some(true),
        "DF0 did not contain the selected library disk"
    );
}

fn stop_and_check(harness: &mut Harness<'_, EmulatorApp>, marker: u8) {
    common::wait_harness(harness, |app| app.host.status.running);
    click(harness, "Pause");
    common::wait_harness(harness, |app| !app.host.status.running);
    assert_eq!(
        common::read_memory(harness.state_mut(), 0xfc0200, 1),
        [marker]
    );
}

#[test]
fn add_and_select_kickstarts_for_two_relocated_profiles() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    persist(&root, &two_profiles("", ""));
    let source_a = write(&temp.path().join("first/same.rom"), rom(0x11));
    let source_b = write(&temp.path().join("second/other.rom"), rom(0x22));
    let first_manifest = game(&root, "First game", "standard");
    let second_manifest = game(&root, "Second game", "other");
    let original_manifests =
        [&first_manifest, &second_manifest].map(|path| fs::read(path).unwrap());
    let disk = write(&temp.path().join("disks/disk.adf"), vec![0; 901_120]);
    let mut app = open_with_picker(&root, Some((FileDialogMode::Multiple, disk.clone())));
    app.import_kickstart(&source_a).unwrap();
    app.import_kickstart(&source_b).unwrap();
    assert_eq!(
        fs::read(root.join("kickstarts/same.rom")).unwrap(),
        rom(0x11)
    );
    assert_eq!(
        fs::read(root.join("kickstarts/other.rom")).unwrap(),
        rom(0x22)
    );
    let mut h = harness(app);
    click(&mut h, "Add game");
    click(&mut h, "Add disks...");
    h.get_by_label("To copy: disk.adf");
    click(&mut h, "Cancel");
    let mut storage = MemoryStorage::default();
    h.state_mut().save(&mut storage);
    let mut app = reopen(&storage);
    assert_eq!(app.file_history().disk_picker_directory(), disk.parent());
    assert_eq!(app.file_history().rom_picker_directory(), source_b.parent());
    fs::remove_file(&source_a).unwrap();
    fs::remove_file(&source_b).unwrap();
    fs::remove_dir(source_b.parent().unwrap()).unwrap();
    assert_eq!(app.file_history().rom_picker_directory(), Some(temp.path()));
    app.navigate_player(PlayerScreen::Configuration);
    let mut h = harness(app);
    choose_rom(&mut h, "same.rom");
    h.get_by_label("Unrecognized / custom");
    h.get_by_label("Emulator support unverified");
    choose_profile(&mut h, "First profile", "Second profile");
    choose_rom(&mut h, "other.rom");
    click(&mut h, "Save");
    drop(h);

    let moved = temp.path().join("relocated");
    fs::rename(&root, &moved).unwrap();
    let isolated = temp.path().join("other library");
    persist(&isolated, &two_profiles("", ""));
    assert!(!isolated.join("kickstarts").exists());
    let mut other = open(&isolated);
    other.navigate_player(PlayerScreen::Configuration);
    let mut other = harness(other);
    open_rom_choices(&mut other);
    other.get_by_role_and_label(Role::Button, "None");
    assert!(other.query_by_label("same.rom").is_none());
    assert!(other.query_by_label("other.rom").is_none());
    for (path, original) in [first_manifest, second_manifest]
        .into_iter()
        .zip(original_manifests)
    {
        assert_eq!(
            fs::read(moved.join(path.strip_prefix(&root).unwrap())).unwrap(),
            original
        );
    }
    let library = GameLibrary::discover(&moved).unwrap();
    for (game, expected) in library.games.into_iter().zip([0x11, 0x22]) {
        let mut app = open(&moved);
        app.start_library_game(game, None);
        let mut h = harness(app);
        stop_and_check(&mut h, expected);
    }
}

#[test]
fn transfer_preserves_profiles_and_recovers_from_conflict_and_catalog_write_failure() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let image = rom(0x61);
    let mut baseline = two_profiles(LEGACY, LEGACY);
    let mut unrelated = NamedConfiguration {
        id: "unrelated".into(),
        name: "Unrelated profile".into(),
        ..Default::default()
    };
    unrelated.launch.rom = "existing.rom".into();
    baseline.configurations.push(unrelated);
    let catalog = persist(root, &baseline);
    let original = fs::read(&catalog).unwrap();
    let manifest = game(root, "Assigned game", "other");
    let original_manifest = fs::read(&manifest).unwrap();
    let conflict = write(&root.join(ADOPTED), rom(0x72));
    let missing = open(root);
    assert_eq!(
        missing.player.catalog.configurations,
        baseline.configurations
    );
    assert_eq!(fs::read(&catalog).unwrap(), original);
    let source = write(&root.join(LEGACY), [0u8; 17]);
    let invalid = open(root);
    assert_eq!(
        invalid.player.catalog.configurations,
        baseline.configurations
    );
    assert_eq!(fs::read(&catalog).unwrap(), original);
    write(&source, &image);
    let conflicting = open(root);
    assert_eq!(
        conflicting.player.catalog.configurations,
        baseline.configurations
    );
    assert_eq!(fs::read(&conflict).unwrap(), rom(0x72));
    assert_eq!(fs::read(&catalog).unwrap(), original);
    fs::remove_file(&conflict).unwrap();

    let permissions = fs::metadata(&catalog).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&catalog, readonly).unwrap();
    let interrupted = open(root);
    fs::set_permissions(&catalog, permissions).unwrap();
    assert_eq!(
        interrupted.player.catalog.configurations,
        baseline.configurations
    );
    assert_eq!(fs::read(&catalog).unwrap(), original);
    assert_eq!(fs::read(&conflict).unwrap(), image);

    let mut expected = interrupted.player.catalog.clone();
    for profile in &mut expected.configurations[..2] {
        profile.launch.rom = ADOPTED.into();
    }
    let app = open(root);
    assert_eq!(app.player.catalog, expected);
    assert!(!root.join(".kickstarts.lock").exists());
    assert_eq!(fs::read(&source).unwrap(), image);
    assert_eq!(fs::read(&manifest).unwrap(), original_manifest);
    let committed = fs::read(&catalog).unwrap();
    assert_eq!(open(root).player.catalog, expected);
    assert_eq!(fs::read(&catalog).unwrap(), committed);
    assert_eq!(fs::read_dir(root.join("kickstarts")).unwrap().count(), 1);
    let mut app = app;
    let game = GameLibrary::discover(root).unwrap().games.remove(0);
    app.start_library_game(game, None);
    stop_and_check(&mut harness(app), 0x61);

    for profile in &mut expected.configurations[..2] {
        profile.launch.rom.clear();
    }
    persist(root, &expected);
    fs::remove_file(&conflict).unwrap();
    assert_eq!(open(root).player.catalog, expected);
    assert!(!conflict.exists());
    assert_eq!(fs::read(source).unwrap(), image);
}

#[test]
fn managed_deletion_preserves_the_session_and_local_progress_can_use_a_renamed_source() {
    // Slow RAM remains visible while this synthetic ROM leaves the boot overlay active.
    const SLOW_RAM_ADDRESS: u32 = 0xc0_0000;
    const RAM_MARKER: [u8; 2] = [0x31, 0x32];
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let catalog = persist(&root, &two_profiles("kickstarts/A.rom", "kickstarts/A.rom"));
    game(&root, "Saved game", "standard");
    let saved_game = GameLibrary::discover(&root).unwrap().games.remove(0);
    let a = write(&temp.path().join("A.rom"), rom(0x31));
    let b = write(&temp.path().join("B.rom"), rom(0x64));
    let mut diagnostic = Box::new(debugger::DebuggerSession::new());
    save_state::launch::install_rom(
        &mut diagnostic.machine,
        &mut diagnostic.sources,
        save_state::SourceImage {
            name: Some("A.rom".into()),
            bytes: rom(0x31),
        },
    )
    .unwrap();
    let mut app = EmulatorApp::with_session(diagnostic);
    app.set_view_mode(gui::ViewMode::ScreenOnly);
    app.player.native.library_root = Some(root.clone());
    app.player.catalog = open(&root).player.catalog;
    app.import_kickstart(&a).unwrap();
    app.import_kickstart(&b).unwrap();
    let mut h = harness(app);
    assert!(h.query_by_label("Add Kickstart").is_none());
    click(&mut h, "Resume");
    stop_and_check(&mut h, 0x31);
    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: SLOW_RAM_ADDRESS,
            bytes: RAM_MARKER.to_vec(),
            restart_instruction: false,
        }),
    )
    .value
    .unwrap();
    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::SetRegister {
            register: gui::EditRegister::D(7),
            value: 0x3132_3334,
        }),
    )
    .value
    .unwrap();
    assert_eq!(
        common::read_memory(h.state_mut(), SLOW_RAM_ADDRESS, RAM_MARKER.len()),
        RAM_MARKER
    );
    let progress = common::snapshot(h.state_mut());
    let mut saved =
        save_state::SaveState::from_json(&common::snapshot_json(h.state_mut())).unwrap();
    saved.header.association.game_id = Some(saved_game.manifest.id.clone());
    let state = gui::game_library::persist_save(&saved_game, &saved.to_json().unwrap()).unwrap();
    let state_bytes = fs::read(&state).unwrap();
    click(&mut h, "Quick save");
    assert!(h.state().host.status.has_quicksave);

    common::open_configurations(&mut h);
    choose_rom(&mut h, "B.rom");
    click(&mut h, "Return to session");
    click(&mut h, "Discard");
    assert_eq!(common::snapshot(h.state_mut()), progress);
    click(&mut h, "Resume");
    stop_and_check(&mut h, 0x31);
    click(&mut h, "Reset");
    stop_and_check(&mut h, 0x31);
    common::open_configurations(&mut h);
    click(&mut h, "Return to session");
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x31]);

    click(&mut h, "Library");
    click(&mut h, "Configurations");
    click(&mut h, "Manage Kickstarts");
    h.query_all_by_label("Delete Kickstart")
        .next()
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_role(Role::Dialog).get_by_label("Kickstart is used by saved configurations: First profile, Second profile. Change their Kickstart choices and save first.");
    assert!(root.join("kickstarts/A.rom").exists());
    click(&mut h, "Done");
    choose_rom(&mut h, "B.rom");
    choose_profile(&mut h, "First profile", "Second profile");
    choose_rom(&mut h, "B.rom");
    click(&mut h, "Save");
    click(&mut h, "Configurations");
    let saved_catalog = fs::read(&catalog).unwrap();
    click(&mut h, "Manage Kickstarts");
    h.query_all_by_label("Delete Kickstart")
        .next()
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut h);
    wait_for_dialog_button(&mut h, "Confirm deletion");
    h.get_by_role(Role::Dialog).get_by_label(
        "Saved state files may still need these exact Kickstart bytes from another source.",
    );
    click(&mut h, "Cancel deletion");
    assert!(root.join("kickstarts/A.rom").exists());
    h.query_all_by_label("Delete Kickstart")
        .next()
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut h);
    wait_for_dialog_button(&mut h, "Confirm deletion");
    click(&mut h, "Confirm deletion");
    assert!(!root.join("kickstarts/A.rom").exists());
    assert_eq!(fs::read(root.join("kickstarts/B.rom")).unwrap(), rom(0x64));
    assert_eq!(fs::read(&a).unwrap(), rom(0x31));
    assert_eq!(fs::read(&catalog).unwrap(), saved_catalog);
    assert_eq!(fs::read(&state).unwrap(), state_bytes);
    click(&mut h, "Done");
    click(&mut h, "Return to session");
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x31]);
    assert_eq!(
        common::read_memory(h.state_mut(), SLOW_RAM_ADDRESS, RAM_MARKER.len()),
        [0, 0]
    );
    let generation = h.state().host.status.generation;
    click(&mut h, "Quick load");
    common::wait_harness(&mut h, |app| app.host.status.generation > generation);
    stop_and_check(&mut h, 0x31);
    assert_eq!(
        common::read_memory(h.state_mut(), SLOW_RAM_ADDRESS, RAM_MARKER.len()),
        RAM_MARKER
    );
    assert_eq!(common::snapshot(h.state_mut()).cpu.d_long(7), 0x3132_3334);

    let renamed = write(&temp.path().join("renamed.bin"), fs::read(&a).unwrap());
    let mut fresh = open_with_picker(&root, Some((FileDialogMode::Single, renamed)));
    let before = common::snapshot(&mut fresh);
    let status = fresh.host.status;
    let ctx = egui::Context::default();
    let managed_b = root.join("kickstarts/B.rom");
    let offline_b = temp.path().join("offline-B.rom");
    fs::rename(&managed_b, &offline_b).unwrap();
    for wanted in ["source is unavailable", "content does not match"] {
        fresh.start_library_game(saved_game.clone(), Some(state.clone()));
        common::settle(&mut fresh, &ctx);
        let error = fresh.file_error.take().unwrap();
        assert!(
            error.contains("Kickstart ROM") && error.contains(wanted),
            "{error}"
        );
        assert_eq!(fresh.host.status.generation, status.generation);
        assert_eq!(fresh.host.status.running, status.running);
        assert_eq!(fresh.player.mounted, [None, None, None, None]);
        assert_eq!(common::snapshot(&mut fresh), before);
        assert_eq!(fs::read(&state).unwrap(), state_bytes);
        if offline_b.exists() {
            fs::rename(&offline_b, &managed_b).unwrap();
        }
    }
    let mut h = harness(fresh);
    click(&mut h, "Configurations");
    click(&mut h, "Supply Kickstart for restore");
    common::wait_harness(&mut h, |app| app.player.native.restore_kickstart.is_some());
    click(&mut h, "Library");
    click(&mut h, "Saved game");
    click(&mut h, "Load state");
    stop_and_check(&mut h, 0x31);
    assert!(h.state().file_error.is_none(), "{:?}", h.state().file_error);
    assert_eq!(h.state().host.status.generation, status.generation + 1);
    assert_eq!(
        common::read_memory(h.state_mut(), SLOW_RAM_ADDRESS, RAM_MARKER.len()),
        RAM_MARKER
    );
    assert_eq!(common::snapshot(h.state_mut()).cpu.d_long(7), 0x3132_3334);
    assert_eq!(
        h.state().player.catalog.selected().unwrap().launch.rom,
        "kickstarts/B.rom"
    );
    assert_eq!(fs::read(&state).unwrap(), state_bytes);
    assert!(!root.join("kickstarts/A.rom").exists());
}

#[test]
fn deletion_rechecks_configurations_written_after_the_confirmation_opens() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    persist(&root, &two_profiles("", ""));
    let a = write(&temp.path().join("A.rom"), rom(0x63));
    let mut app = open(&root);
    app.import_kickstart(&a).unwrap();
    app.navigate_player(PlayerScreen::Configuration);
    let mut h = harness(app);
    click(&mut h, "Manage Kickstarts");
    click(&mut h, "Delete Kickstart");
    wait_for_dialog_button(&mut h, "Confirm deletion");
    let original_inventory = fs::read(root.join("kickstarts.json")).unwrap();
    let configurations = persist(&root, &two_profiles("", "kickstarts/A.rom"));
    let changed = fs::read(&configurations).unwrap();
    click(&mut h, "Confirm deletion");
    assert_eq!(fs::read(root.join("kickstarts/A.rom")).unwrap(), rom(0x63));
    assert_eq!(fs::read(configurations).unwrap(), changed);
    assert_eq!(
        fs::read(root.join("kickstarts.json")).unwrap(),
        original_inventory
    );
    wait_for_dialog_button(&mut h, "Done");
    h.get_by_role(Role::Dialog).get_by_label("Kickstart is used by saved configurations: Second profile. Change their Kickstart choices and save first.");
}

#[test]
fn exact_size_custom_kickstarts_keep_the_preceding_selection_and_history() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    persist(&root, &two_profiles(ADOPTED, ""));
    let good = write(&temp.path().join("kickstart-1.3.rom"), rom(0x41));
    let mut app = open(&root);
    app.import_kickstart(&good).unwrap();
    let prior_history = app.file_history().clone();
    let selection = app.player.catalog.selected().unwrap().clone();
    let unchanged = common::snapshot(&mut app);
    for size in [262_143, 262_145, 524_288] {
        let source = write(&temp.path().join("invalid/other.rom"), vec![0x99; size]);
        let error = app.import_kickstart(&source).unwrap_err();
        assert!(
            error.contains("expected 262144 bytes") && error.contains(&format!("got {size} bytes"))
        );
        assert_eq!(app.file_history(), &prior_history);
        assert_eq!(app.player.catalog.selected().unwrap(), &selection);
        assert_eq!(common::snapshot(&mut app), unchanged);
        assert_eq!(fs::read_dir(root.join("kickstarts")).unwrap().count(), 1);
    }
    game(&root, "Custom firmware", "standard");
    app.navigate_player(PlayerScreen::Configuration);
    let mut h = harness(app);
    h.get_by_label("Unrecognized / custom");
    h.get_by_label("Emulator support unverified");
    click(&mut h, "Library");
    common::launch_library_game(&mut h, "Custom firmware");
    stop_and_check(&mut h, 0x41);
}

#[test]
fn library_cold_boot_uses_the_configured_firmware_and_leaves_the_legacy_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    persist(&root, &two_profiles("", ""));
    let a = write(&temp.path().join("A.rom"), rom(0x1a));
    let b = write(&temp.path().join("B.rom"), rom(0x2b));
    game(&root, "First profile game", "standard");
    game_fixture(&root, "Ordinary boot", "other", Some(0x2b));
    let manifest = game_fixture(&root, "Demo", "other", Some(0x39));
    let mut recorded = debugger::DebuggerSession::new();
    save_state::launch::install_rom(
        &mut recorded.machine,
        &mut recorded.sources,
        save_state::SourceImage {
            name: None,
            bytes: rom(0x1a),
        },
    )
    .unwrap();
    recorded.machine.cpu.state.set_d_long(7, 0xdef0_1234);
    let mut snapshot =
        save_state::SaveState::capture(&recorded.machine, &recorded.sources).unwrap();
    snapshot.header.association.game_id = Some("Demo".into());
    let legacy_bytes = snapshot.to_json().unwrap();
    let legacy = manifest.with_file_name("initial.json");
    write(&legacy, &legacy_bytes);
    let mut metadata = read_json(&manifest);
    metadata["initial_state"] = "initial.json".into();
    write(&manifest, serde_json::to_vec(&metadata).unwrap());
    let mut h = harness(open(&root));
    click(&mut h, "Configurations");
    add_kickstart(&mut h, &a).unwrap();
    add_kickstart(&mut h, &b).unwrap();
    choose_rom(&mut h, "A.rom");
    choose_profile(&mut h, "First profile", "Second profile");
    choose_rom(&mut h, "B.rom");
    click(&mut h, "Save");
    common::launch_library_game(&mut h, "First profile game");
    stop_and_check(&mut h, 0x1a);
    click(&mut h, "Library");
    let before = h.state().host.status.generation;
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x1a]);
    common::launch_library_game(&mut h, "Ordinary boot");
    stop_and_check(&mut h, 0x2b);
    assert_eq!(h.state().host.status.generation, before + 1);
    assert_session(&mut h, "Ordinary boot", "startup", 0x2b);
    click(&mut h, "Library");
    click(&mut h, "Demo");
    assert!(h
        .query_by_label("Boot normally without initial state")
        .is_none());
    click(&mut h, "Start game");
    stop_and_check(&mut h, 0x2b);
    assert_ne!(common::snapshot(h.state_mut()).cpu.d_long(7), 0xdef0_1234);
    assert_session(&mut h, "Demo", "startup", 0x39);
    assert_eq!(fs::read_to_string(&legacy).unwrap(), legacy_bytes);
}

#[test]
fn recognizes_authorized_kickstart_under_another_filename() {
    use sha1::Sha1;

    const ROM_PATH: &str = "tests/kickstarts/kickstart-1.3.rom";
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rom_path = checkout.join(ROM_PATH);
    let mut bytes = fs::read(&rom_path).unwrap_or_else(|error| {
        panic!(
            "The required Kickstart 1.3 ROM is missing or unreadable at {} ({error}). \
             Place an authorized image at {ROM_PATH} in this checkout.",
            rom_path.display()
        )
    });
    let manifest = read_json(&checkout.join("tests/kickstarts/manifest.json"));
    let fixture = &manifest[ROM_PATH];
    let expected_size = fixture["bytes"]
        .as_u64()
        .expect("The Kickstart fixture manifest must record the ROM size in bytes");
    let expected_sha256 = fixture["sha256"]
        .as_str()
        .expect("The Kickstart fixture manifest must record the ROM SHA-256");
    assert_eq!(bytes.len() as u64, expected_size, "Size of {ROM_PATH}");
    assert_eq!(
        digest_hex(&Sha1::digest(&bytes)),
        "891e9a547772fe0c6c19b610baf8bc4ea7fcb785"
    );
    assert_eq!(
        digest_hex(&Sha256::digest(&bytes)),
        expected_sha256,
        "SHA-256 of {ROM_PATH}"
    );
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    persist(&root, &two_profiles("kickstarts/renamed.bin", ""));
    let genuine = write(&temp.path().join("renamed.bin"), &bytes);
    bytes[0x200] ^= 1;
    let custom = write(&temp.path().join("kickstart-1.3.rom"), &bytes);
    game(&root, "Recognized Kickstart", "standard");
    let mut h = harness(open(&root));
    click(&mut h, "Configurations");
    add_kickstart(&mut h, &genuine).unwrap();
    add_kickstart(&mut h, &custom).unwrap();
    let expected_release = "Kickstart 1.3 rev 34.5 (A500/A1000/A2000)";
    let expected_choice = format!("{expected_release} (renamed.bin)");
    let genuine_record = json!({
        "reference": "kickstarts/renamed.bin",
        "recognition": {"official_release": expected_release},
        "support": "pal_a500_boot",
        "sha256": expected_sha256,
    });
    assert_eq!(
        inventory(&root)["entries"],
        json!([
            custom_record("kickstarts/kickstart-1.3.rom", &custom),
            genuine_record
        ])
    );
    h.get(
        By::new()
            .role(Role::ComboBox)
            .value(expected_choice.as_str()),
    );
    h.get_by_label("Recognized official release");
    h.get_by_label("Supported (PAL A500 boot)");
    choose_rom(&mut h, "kickstart-1.3.rom");
    h.get_by_label("Unrecognized / custom");
    h.get_by_label("Emulator support unverified");
    choose_rom(&mut h, &expected_choice);
    click(&mut h, "Save");
    common::launch_library_game(&mut h, "Recognized Kickstart");
    common::wait_harness(&mut h, |app| {
        app.host.status.running && app.host.status.cck > 0
    });
    click(&mut h, "Pause");
    assert_eq!(
        common::snapshot(h.state_mut())
            .physical_memory
            .kickstart_rom(),
        fs::read(genuine).unwrap()
    );
}

fn add_game_with_disk(h: &mut Harness<'_, EmulatorApp>, title: &str, disk: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while h
        .get_by_role_and_label(Role::Button, "Add game")
        .accesskit_node()
        .is_disabled()
    {
        assert!(Instant::now() < deadline, "Library did not become writable");
        h.step();
    }
    click(h, "Add game");
    h.get_by_role_and_label(Role::TextInput, "Game name")
        .focus();
    common::settle_harness(h);
    h.get_by_role_and_label(Role::TextInput, "Game name")
        .type_text(title);
    common::settle_harness(h);
    assert_eq!(
        h.state()
            .player
            .native
            .library_editor
            .as_ref()
            .unwrap()
            .name,
        title
    );
    // The native picker returns this prepared disk to the open game form.
    let issues = h
        .state_mut()
        .player
        .native
        .library_editor
        .as_mut()
        .unwrap()
        .add_disks(&[disk.to_path_buf()]);
    assert!(issues.is_empty(), "{issues:?}");
    common::settle_harness(h);
    h.get_by_role_and_label(Role::ComboBox, "DF0").click();
    common::settle_harness(h);
    h.get_by_role_and_label(Role::Button, disk.file_name().unwrap().to_str().unwrap())
        .click();
    common::settle_harness(h);
    click(h, "Save game");
    assert!(h.state().file_error.is_none(), "{:?}", h.state().file_error);
    common::wait_harness(h, |app| {
        app.player
            .native
            .library
            .games
            .iter()
            .any(|entry| entry.manifest.title == title)
    });
}

#[test]
fn empty_saved_profile_guides_library_boot_and_preserves_the_running_game() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    fs::create_dir(&root).unwrap();
    let first_disk = write(&temp.path().join("First.adf"), vec![0x11; 901_120]);
    let second_disk = write(&temp.path().join("Second.adf"), vec![0x22; 901_120]);
    let a = write(&temp.path().join("A.rom"), rom(0x31));
    let mut settings = MemoryStorage::default();
    let mut selections = [None, Some(vec![root.clone()]), None, None].into_iter();
    let (requested, requests) = async_channel::bounded(4);
    let picker = FilePicker::new(move |_, mode| {
        assert_eq!(mode, FileDialogMode::Folder);
        requested.try_send(()).unwrap();
        selections
            .next()
            .expect("Unexpected folder chooser request")
    });
    let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
    context.storage = Some(&settings);
    let mut h = harness(EmulatorApp::with_file_picker(&context, picker));
    assert_eq!(h.state().player.screen, PlayerScreen::Library);
    assert!(h.state().player.native.library_root.is_none());
    h.get_by_label("Choose the library directory in Configurations.");
    click(&mut h, "Configurations");
    click(&mut h, "Choose library directory...");
    h.get_by_label("No library directory selected");
    assert!(h.state().player.native.library_root.is_none());
    click(&mut h, "Choose library directory...");
    let root_label = root.display().to_string();
    h.get_by_label(&root_label);
    assert!(h.state().player.native.library_root.is_none());
    click(&mut h, "Choose library directory...");
    h.get_by_label(&root_label);
    assert!(h.state().player.native.library_root.is_none());
    click(&mut h, "Save");
    assert_eq!(
        h.state().player.native.library_root.as_deref(),
        Some(root.as_path())
    );
    assert_eq!(
        h.state().player.catalog.selected().unwrap().name,
        "Standard A500"
    );
    add_game_with_disk(&mut h, "Needs firmware", &first_disk);
    let first = read_json(&root.join("Needs firmware/game.json"));
    assert_eq!(first["configuration"], "standard");
    assert!(first.get("initial_state").is_none());
    let first_disk_id = first["mounted"][0].as_str().unwrap();

    click(&mut h, "Needs firmware");
    let initial_machine = common::snapshot(h.state_mut());
    let initial_generation = h.state().host.status.generation;
    click(&mut h, "Start game");
    assert_eq!(h.state().host.status.generation, initial_generation);
    assert!(h.state().player.native.active_game.is_none());
    assert_eq!(common::snapshot(h.state_mut()), initial_machine);
    let guidance = concat!(
        "The saved configuration \"Standard A500\" needs a Kickstart. In Configurations, ",
        "use Add Kickstart if needed, select the Kickstart in this configuration, save and try again."
    );
    h.get_by_label(guidance);
    click(&mut h, "OK");

    click(&mut h, "Configurations");
    add_kickstart(&mut h, &a).unwrap();
    click(&mut h, "Create configuration");
    choose_rom(&mut h, "A.rom");
    click(&mut h, "Save");
    add_game_with_disk(&mut h, "Playing", &second_disk);
    let second = read_json(&root.join("Playing/game.json"));
    let second_disk_id = second["mounted"][0].as_str().unwrap();
    assert_ne!(second["configuration"], "standard");
    click(&mut h, "Playing");
    click(&mut h, "Start game");
    stop_and_check(&mut h, 0x31);
    assert_session(&mut h, "Playing", second_disk_id, 0x22);
    let progress = common::snapshot(h.state_mut());
    let generation = h.state().host.status.generation;
    let cck = h.state().host.status.cck;

    click(&mut h, "Library");
    click(&mut h, "Needs firmware");
    click(&mut h, "Configurations");
    click(&mut h, "Choose library directory...");
    h.get_by_label(&root_label);
    assert_eq!(
        h.state().player.native.library_root.as_deref(),
        Some(root.as_path())
    );
    assert_eq!(requests.len(), 4);
    choose_profile(&mut h, "Standard A500", "New configuration");
    click(&mut h, "Save");
    assert_eq!(
        h.state().player.catalog.selected().unwrap().name,
        "New configuration"
    );
    click(&mut h, "Start game");
    h.get_by_label(guidance);
    click(&mut h, "OK");
    click(&mut h, "Configurations");
    h.state_mut()
        .player
        .editor
        .as_mut()
        .unwrap()
        .catalog
        .configurations
        .iter_mut()
        .find(|profile| profile.id == "standard")
        .unwrap()
        .name = "Unsaved profile".into();
    click(&mut h, "Return to session");
    h.get_by_label("Unsaved configuration changes");
    click(&mut h, "Keep editing");
    assert_eq!(h.state().player.screen, PlayerScreen::Configuration);
    click(&mut h, "Return to session");
    click(&mut h, "Discard");
    assert_session(&mut h, "Playing", second_disk_id, 0x22);
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(h.state().host.status.cck, cck);
    assert_eq!(common::snapshot(h.state_mut()), progress);
    click(&mut h, "Resume");
    common::wait_harness(&mut h, |app| {
        app.host.status.running && app.host.status.cck > cck
    });
    stop_and_check(&mut h, 0x31);

    click(&mut h, "Library");
    click(&mut h, "Configurations");
    choose_profile(&mut h, "New configuration", "Standard A500");
    choose_rom(&mut h, "A.rom");
    click(&mut h, "Save");
    click(&mut h, "Library");
    click(&mut h, "Needs firmware");
    click(&mut h, "Start game");
    stop_and_check(&mut h, 0x31);
    assert_session(&mut h, "Needs firmware", first_disk_id, 0x11);
    assert_eq!(
        h.state().player.active_configuration.as_ref().unwrap().id,
        "standard"
    );
    let managed_disk = root.join("Needs firmware/disks/First.adf");
    let disk = h
        .state()
        .player
        .disks
        .iter()
        .find(|disk| disk.id == first_disk_id)
        .unwrap();
    assert_eq!(
        disk.file,
        Some(gui::host_commands::DiskFile::Native(managed_disk.clone()))
    );
    assert_eq!(fs::read(&managed_disk).unwrap(), vec![0x11; 901_120]);
    assert_eq!(fs::read(&first_disk).unwrap(), vec![0x11; 901_120]);
    assert_eq!(fs::read(&second_disk).unwrap(), vec![0x22; 901_120]);

    h.state_mut().save(&mut settings);
    drop(h);
    let mut reopened = harness(reopen(&settings));
    assert_eq!(
        reopened.state().player.native.library_root.as_deref(),
        Some(root.as_path())
    );
    let standard = reopened.state().player.catalog.selected().unwrap();
    assert_eq!(standard.id, "standard");
    assert_eq!(standard.launch.rom, "kickstarts/A.rom");
    common::wait_harness(&mut reopened, |app| {
        app.player.native.library.games.len() == 2
    });
    click(&mut reopened, "Needs firmware");
    click(&mut reopened, "Start game");
    stop_and_check(&mut reopened, 0x31);
    assert_session(&mut reopened, "Needs firmware", first_disk_id, 0x11);
}

#[test]
fn imports_preserve_original_names_and_refuse_duplicate_sources() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    fs::create_dir(&root).unwrap();
    let a = write(&temp.path().join("first/same.rom"), rom(0x11));
    let b = write(&temp.path().join("second/same.rom"), rom(0x22));
    let identical = write(&temp.path().join("third/same.rom"), rom(0x11));
    let renamed = write(&temp.path().join("second/other.rom"), rom(0x22));
    let same_record = custom_record("kickstarts/same.rom", &a);
    let other_record = custom_record("kickstarts/other.rom", &renamed);
    let mut h = harness(open(&root));
    click(&mut h, "Configurations");
    add_kickstart(&mut h, &a).unwrap();
    assert!(!root.join(".kickstarts.lock").exists());
    choose_rom(&mut h, "same.rom");
    click(&mut h, "Save");
    click(&mut h, "Configurations");
    let profile = h.state().player.catalog.selected().unwrap().clone();
    assert_eq!(profile.launch.rom, "kickstarts/same.rom");
    let inventory_path = root.join("kickstarts.json");
    let original = fs::read(&inventory_path).unwrap();
    assert_eq!(inventory(&root)["entries"], json!([same_record]));
    for source in [&b, &identical] {
        let error = add_kickstart(&mut h, source).unwrap_err();
        assert!(error.contains("same.rom") && error.contains("Rename the source file and retry."));
        assert!(h
            .query_all_by_label(&error)
            .any(|label| !label.accesskit_node().is_hidden()));
        click(&mut h, "OK");
        assert_eq!(fs::read(&inventory_path).unwrap(), original);
        assert_eq!(fs::read_dir(root.join("kickstarts")).unwrap().count(), 1);
        assert_eq!(
            fs::read(root.join("kickstarts/same.rom")).unwrap(),
            fs::read(&a).unwrap()
        );
        assert_eq!(h.state().player.catalog.selected(), Some(&profile));
        assert_eq!(h.state().file_history().rom_picker_directory(), a.parent());
    }
    add_kickstart(&mut h, &renamed).unwrap();
    assert_eq!(
        h.state().file_history().rom_picker_directory(),
        renamed.parent()
    );
    assert_eq!(
        inventory(&root)["entries"],
        json!([other_record, same_record])
    );
    assert_eq!(
        fs::read(root.join("kickstarts/other.rom")).unwrap(),
        fs::read(&renamed).unwrap()
    );
    assert_eq!(
        fs::read(root.join("kickstarts/same.rom")).unwrap(),
        fs::read(&a).unwrap()
    );
}

#[test]
fn reopening_a_library_restores_its_registered_choices_and_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let second = temp.path().join("another library");
    fs::create_dir(&second).unwrap();
    let a = write(&temp.path().join("A.bin"), rom(0x11));
    let b = write(&temp.path().join("B.rom"), rom(0x22));
    let game = game(&root, "Demo", "standard");
    let mut h = harness(open(&root));
    click(&mut h, "Configurations");
    add_kickstart(&mut h, &a).unwrap();
    add_kickstart(&mut h, &b).unwrap();
    choose_rom(&mut h, "B.rom");
    click(&mut h, "Save");

    common::select_library(&mut h, &second);
    click(&mut h, "Configurations");
    open_rom_choices(&mut h);
    h.get_by_role_and_label(Role::Button, "None").click();
    common::settle_harness(&mut h);
    assert!(h.query_by_label("Unrecognized / custom").is_none());
    assert!(h.query_by_label("Emulator support unverified").is_none());
    assert!(h.query_by_label("A.bin").is_none());
    assert!(h.query_by_label("B.rom").is_none());

    common::select_library(&mut h, &root);
    click(&mut h, "Configurations");
    h.get(By::new().role(Role::ComboBox).value("B.rom"));
    open_rom_choices(&mut h);
    h.get_by_role_and_label(Role::Button, "A.bin");
    h.get_by_role_and_label(Role::Button, "B.rom");
    assert_eq!(h.query_all_by_label("Unrecognized / custom").count(), 3);
    assert_eq!(
        h.query_all_by_label("Emulator support unverified").count(),
        3
    );
    h.get_by_role_and_label(Role::Button, "B.rom").click();
    common::settle_harness(&mut h);
    click(&mut h, "Library");
    common::launch_library_game(&mut h, "Demo");
    stop_and_check(&mut h, 0x22);
    assert_eq!(read_json(&game)["configuration"], "standard");
    assert_eq!(
        h.state().player.catalog.selected().unwrap().launch.rom,
        "kickstarts/B.rom"
    );
}

#[test]
fn deletion_removes_the_record_only_after_all_saved_choices_and_the_draft_release_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let catalog = persist(&root, &two_profiles("", ""));
    let a = write(&temp.path().join("A.rom"), rom(0x31));
    let b = write(&temp.path().join("B.rom"), rom(0x64));
    let manifest = game_fixture(&root, "Playing", "standard", Some(0x42));
    let original_manifest = fs::read(&manifest).unwrap();
    let mut h = harness(open(&root));
    click(&mut h, "Configurations");
    add_kickstart(&mut h, &a).unwrap();
    add_kickstart(&mut h, &b).unwrap();
    choose_rom(&mut h, "A.rom");
    choose_profile(&mut h, "First profile", "Second profile");
    choose_rom(&mut h, "A.rom");
    click(&mut h, "Save");
    let original_inventory = inventory(&root);
    let expect_unchanged = || {
        assert_eq!(inventory(&root), original_inventory);
        assert_eq!(
            fs::read(root.join("kickstarts/A.rom")).unwrap(),
            fs::read(&a).unwrap()
        );
    };
    click(&mut h, "Library");
    common::wait_harness(&mut h, |app| !app.player.native.library.games.is_empty());
    click(&mut h, "Playing");
    click(&mut h, "Start game");
    stop_and_check(&mut h, 0x31);
    let progress = common::snapshot(h.state_mut());
    let generation = h.state().host.status.generation;
    let cck = h.state().host.status.cck;
    assert_session(&mut h, "Playing", "startup", 0x42);

    click(&mut h, "Library");
    click(&mut h, "Configurations");
    h.get(By::new().role(Role::ComboBox).value("First profile"));
    click(&mut h, "Manage Kickstarts");
    try_delete_first_kickstart(&mut h);
    let saved_users = |names| {
        format!(
        "Kickstart is used by saved configurations: {names}. Change their Kickstart choices and save first."
    )
    };
    h.get_by_role(Role::Dialog)
        .get_by_label(&saved_users("First profile, Second profile"));
    expect_unchanged();
    click(&mut h, "Done");
    choose_rom(&mut h, "B.rom");
    click(&mut h, "Save");

    click(&mut h, "Configurations");
    click(&mut h, "Manage Kickstarts");
    try_delete_first_kickstart(&mut h);
    h.get_by_role(Role::Dialog)
        .get_by_label(&saved_users("Second profile"));
    expect_unchanged();
    click(&mut h, "Done");
    choose_profile(&mut h, "First profile", "Second profile");
    choose_rom(&mut h, "B.rom");
    click(&mut h, "Save");

    click(&mut h, "Configurations");
    choose_rom(&mut h, "A.rom");
    click(&mut h, "Manage Kickstarts");
    try_delete_first_kickstart(&mut h);
    h.get_by_role(Role::Dialog).get_by_label(
        "A configuration draft uses this Kickstart. Change its choice or discard the draft first.",
    );
    expect_unchanged();
    assert_eq!(
        h.state().player.catalog.selected().unwrap().launch.rom,
        "kickstarts/B.rom"
    );
    click(&mut h, "Done");
    click(&mut h, "Cancel");

    click(&mut h, "Configurations");
    click(&mut h, "Manage Kickstarts");
    try_delete_first_kickstart(&mut h);
    wait_for_dialog_button(&mut h, "Confirm deletion");
    click(&mut h, "Cancel deletion");
    expect_unchanged();
    try_delete_first_kickstart(&mut h);
    wait_for_dialog_button(&mut h, "Confirm deletion");
    click(&mut h, "Confirm deletion");
    assert!(!root.join("kickstarts/A.rom").exists());
    assert_eq!(
        inventory(&root)["entries"],
        json!([original_inventory["entries"][1]])
    );
    assert!(!root.join(".kickstarts.lock").exists());
    assert_eq!(
        fs::read(root.join("kickstarts/B.rom")).unwrap(),
        fs::read(&b).unwrap()
    );
    assert_eq!(fs::read(&a).unwrap(), rom(0x31));
    let saved = read_json(&catalog);
    assert_eq!(saved["configurations"][0]["id"], "standard");
    assert_eq!(saved["configurations"][0]["rom"], "kickstarts/B.rom");
    assert_eq!(saved["configurations"][1]["id"], "other");
    assert_eq!(saved["configurations"][1]["rom"], "kickstarts/B.rom");
    assert_eq!(fs::read(manifest).unwrap(), original_manifest);
    click(&mut h, "Done");
    click(&mut h, "Return to session");
    assert_session(&mut h, "Playing", "startup", 0x42);
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(h.state().host.status.cck, cck);
    assert_eq!(common::snapshot(h.state_mut()), progress);
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x31]);
    click(&mut h, "Resume");
    common::wait_harness(&mut h, |app| {
        app.host.status.running && app.host.status.cck > cck
    });
}
