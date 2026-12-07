#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
use eframe::{App, Storage};
use egui_kittest::{kittest::Queryable, Harness};
use gui::file_actions::{FileDialogMode, FileHistory, FilePicker};
use gui::player::PlayerScreen;
use gui::{EmulatorApp, ViewMode};
use std::{collections::HashMap, path::PathBuf};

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

fn with_file_history(history: &FileHistory) -> EmulatorApp {
    let mut storage = MemoryStorage::default();
    eframe::set_value(&mut storage, "file_history", history);
    let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
    context.storage = Some(&storage);
    EmulatorApp::new(&context)
}

fn fixture(name: &str, data: &[u8]) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.agent/tmp/recent-files")
        .join(std::process::id().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = std::path::absolute(directory.join(name)).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, data).unwrap();
    path
}

fn rom() -> Vec<u8> {
    let mut data = vec![0xff; 262144];
    data[..4].copy_from_slice(&0x0004_0000_u32.to_be_bytes());
    data[4..8].copy_from_slice(&0x00fc_0008_u32.to_be_bytes());
    data[8..10].copy_from_slice(&[0x60, 0xfe]);
    data
}

#[test]
fn rom_history_keeps_five_successful_files_and_persists_them() {
    let library = tempfile::tempdir().unwrap();
    let mut app = EmulatorApp::default();
    app.player.native.library_root = Some(library.path().to_owned());
    app.navigate_player(PlayerScreen::Configuration);
    let mut roms = Vec::new();
    for index in 0..6 {
        let firmware = fixture(&format!("firmware-{index}.rom"), &rom());
        app.import_kickstart(&firmware).unwrap();
        roms.push(firmware);
    }
    assert_eq!(
        app.file_history().roms,
        roms[1..].iter().rev().cloned().collect::<Vec<_>>()
    );

    let before_collision = app.file_history().clone();
    assert!(app
        .import_kickstart(&roms[3])
        .unwrap_err()
        .contains("already uses firmware-3.rom"));
    assert_eq!(app.file_history(), &before_collision);

    let second_library = tempfile::tempdir().unwrap();
    app.player.editor.as_mut().unwrap().transaction.library_root =
        Some(second_library.path().to_owned());
    app.save_configuration_edit();
    common::settle(&mut app, &egui::Context::default());
    assert_eq!(
        app.player.native.library_root.as_deref(),
        Some(second_library.path())
    );
    app.navigate_player(PlayerScreen::Configuration);
    app.import_kickstart(&roms[3]).unwrap();
    assert_eq!(
        app.file_history().roms,
        [3, 5, 4, 2, 1].map(|index| roms[index].clone())
    );

    let before = app.file_history().clone();
    let wrong_size = fixture("wrong-size.bin", &[0x4e, 0x71]);
    assert!(app
        .import_kickstart(&wrong_size)
        .unwrap_err()
        .contains("got 2 bytes"));
    assert!(app
        .import_kickstart(&wrong_size.with_extension("missing"))
        .unwrap_err()
        .contains("Could not read"));
    assert_eq!(
        app.file_history(),
        &before,
        "Failed imports must not change the picker history"
    );

    let mut storage = MemoryStorage::default();
    app.save(&mut storage);
    let restored: FileHistory = eframe::get_value(&storage, "file_history").unwrap();
    assert_eq!(restored, before);
    assert!(storage.get_string(eframe::APP_KEY).is_some());
    let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
    context.storage = Some(&storage);
    assert_eq!(EmulatorApp::new(&context).file_history(), &before);
    let empty_storage = MemoryStorage::default();
    context.storage = Some(&empty_storage);
    assert_eq!(
        EmulatorApp::new(&context).file_history(),
        &FileHistory::default()
    );
    for path in roms.into_iter().chain([wrong_size]) {
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn reopening_and_saving_history_discards_old_program_paths() {
    #[derive(serde::Serialize)]
    struct LegacyProgram {
        path: PathBuf,
        target: u32,
        auto_prime: bool,
    }

    #[derive(serde::Serialize)]
    struct LegacyHistory {
        binary_directory: Option<PathBuf>,
        rom_directory: Option<PathBuf>,
        disk_directory: Option<PathBuf>,
        binaries: Vec<LegacyProgram>,
        roms: Vec<PathBuf>,
    }

    let old = LegacyHistory {
        binary_directory: Some(PathBuf::from("programs")),
        rom_directory: Some(PathBuf::from("firmware")),
        disk_directory: Some(PathBuf::from("disks")),
        binaries: vec![LegacyProgram {
            path: PathBuf::from("programs/program.bin"),
            target: 0x1000,
            auto_prime: true,
        }],
        roms: vec![PathBuf::from("firmware/kickstart.rom")],
    };
    let mut storage = MemoryStorage::default();
    eframe::set_value(&mut storage, "file_history", &old);
    let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
    context.storage = Some(&storage);
    let mut reopened = EmulatorApp::new(&context);
    assert_eq!(reopened.file_history().roms, old.roms);
    assert_eq!(reopened.file_history().rom_directory, old.rom_directory);
    assert_eq!(reopened.file_history().disk_directory, old.disk_directory);
    reopened.save(&mut storage);
    let persisted = storage.get_string("file_history").unwrap();
    for retired in ["binary_directory", "binaries", "program.bin", "auto_prime"] {
        assert!(
            !persisted.contains(retired),
            "{retired} persisted after saving"
        );
    }
}

#[test]
fn managed_rom_boots_after_source_removal_and_keeps_picker_directories_separate() {
    let path = fixture("menu-firmware.bin", &rom());
    let disk_directory = tempfile::tempdir().unwrap();
    let library = tempfile::tempdir().unwrap();
    common::empty_library_game(library.path(), "Managed firmware");
    let mut app = with_file_history(&FileHistory {
        disk_directory: Some(disk_directory.path().to_owned()),
        ..FileHistory::default()
    });
    app.player.native.library_root = Some(library.path().to_owned());
    app.set_view_mode(ViewMode::ScreenOnly);
    app.navigate_player(PlayerScreen::Configuration);
    app.import_kickstart(&path).unwrap();
    common::settle(&mut app, &egui::Context::default());
    assert_eq!(
        app.file_history().disk_picker_directory(),
        Some(disk_directory.path())
    );
    assert_eq!(app.file_history().rom_directory.as_deref(), path.parent());
    let history = app.file_history().clone();
    std::fs::remove_file(&path).unwrap();
    let step = common::edit_fixture(
        &mut app,
        gui::host_commands::HostCommand::Studio(gui::host_commands::StudioCommand::StepCck),
    );
    assert!(step.value.is_ok());
    assert_eq!(step.status.cck, 1);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1024.0, 600.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut harness);
    assert!(harness.query_by_label("File").is_none());
    common::choose_profile_kickstart(&mut harness, "menu-firmware.bin");
    harness.get_by_label("Save").click_accesskit();
    common::settle_harness(&mut harness);
    let generation = harness.state().host.status.generation;
    assert_eq!(harness.state().host.status.cck, 1);
    common::launch_library_game(&mut harness, "Managed firmware");
    assert_eq!(harness.state().host.status.generation, generation + 1);
    harness.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut harness, |app| !app.host.status.running);
    assert_eq!(
        common::read_cpu(harness.state_mut()).instruction_pc(),
        0xfc0008
    );
    assert_eq!(
        common::snapshot(harness.state_mut())
            .physical_memory
            .kickstart_rom(),
        rom()
    );
    assert_eq!(harness.state().file_history(), &history);
    let before = common::snapshot(harness.state_mut());
    let error = harness.state_mut().import_kickstart(&path).unwrap_err();
    assert!(error.contains("Could not read"));
    assert_eq!(harness.state().file_error.as_deref(), Some(error.as_str()));
    assert_eq!(harness.state().file_history(), &history);
    assert_eq!(common::snapshot(harness.state_mut()), before);
}

#[test]
fn rom_picker_uses_nearest_existing_parent_without_changing_the_disk_directory() {
    let path = fixture(
        "picker-directory/removed/nested/firmware.rom",
        &[0x4e, 0x71],
    );
    let directory = path.parent().unwrap();
    let parent = directory.parent().unwrap();
    let existing = parent.parent().unwrap();
    let mut history = FileHistory {
        rom_directory: Some(directory.to_owned()),
        disk_directory: Some(existing.to_owned()),
        ..FileHistory::default()
    };
    assert_eq!(history.rom_picker_directory(), Some(directory));
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(directory).unwrap();
    assert_eq!(history.rom_picker_directory(), Some(parent));
    std::fs::remove_dir(parent).unwrap();
    assert_eq!(history.rom_picker_directory(), Some(existing));
    assert_eq!(history.disk_picker_directory(), Some(existing));
    // An ancestor replaced by a file must also be skipped.
    std::fs::write(parent, []).unwrap();
    assert_eq!(history.rom_picker_directory(), Some(existing));
    std::fs::remove_file(parent).unwrap();
    history.rom_directory = None;
    assert_eq!(history.rom_picker_directory(), None);
    assert_eq!(history.disk_picker_directory(), Some(existing));
}

#[test]
fn confirmed_library_disk_directory_is_restored_and_falls_back_independently() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("import").join("selected");
    let rom_directory = root.path().join("ROM");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::create_dir(&rom_directory).unwrap();
    let disk = directory.join("Imported.adf");
    std::fs::write(&disk, vec![0x33; 880 * 1024]).unwrap();
    let library = root.path().join("Library");
    std::fs::create_dir(&library).unwrap();
    let mut storage = MemoryStorage::default();
    eframe::set_value(
        &mut storage,
        "file_history",
        &FileHistory {
            rom_directory: Some(rom_directory.clone()),
            ..FileHistory::default()
        },
    );
    let (picker_calls, calls) = async_channel::bounded(2);
    let mut selections = [None, Some(disk.clone())].into_iter();
    let mut creation = eframe::CreationContext::_new_kittest(egui::Context::default());
    creation.storage = Some(&storage);
    let picker = FilePicker::new(move |_, mode| {
        assert_eq!(mode, FileDialogMode::Multiple);
        picker_calls.try_send(()).unwrap();
        selections
            .next()
            .expect("Unexpected open-file dialog")
            .map(|path| vec![path])
    });
    let app = EmulatorApp::with_file_picker(&creation, picker);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1024.0, 800.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut h);
    common::select_library(&mut h, &library);
    common::wait_harness(&mut h, |app| app.player.native.library_root.is_some());
    h.get_by_label("Add game").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Add disks...").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(calls.len(), 1);
    assert!(h.state().file_history().disk_directory.is_none());
    assert!(h.state().file_error.is_none());

    h.get_by_label("Add disks...").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(calls.len(), 2);
    assert_eq!(
        h.state().file_history().disk_picker_directory(),
        Some(directory.as_path())
    );
    h.get_by_label("To copy: Imported.adf");
    h.state_mut()
        .player
        .native
        .library_editor
        .as_mut()
        .unwrap()
        .name = "Canceled import".into();
    h.get_by_label("Cancel").click_accesskit();
    common::settle_harness(&mut h);
    assert!(!library.join("Canceled import").exists());

    h.state_mut().save(&mut storage);
    let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
    context.storage = Some(&storage);
    let reopened = EmulatorApp::new(&context);
    assert_eq!(
        reopened.file_history().disk_picker_directory(),
        Some(directory.as_path())
    );
    assert_eq!(
        reopened.file_history().rom_picker_directory(),
        Some(rom_directory.as_path())
    );
    std::fs::remove_file(disk).unwrap();
    std::fs::remove_dir(&directory).unwrap();
    assert_eq!(
        reopened.file_history().disk_picker_directory(),
        directory.parent()
    );
    assert_eq!(reopened.file_history().disk_directory, Some(directory));
    assert_eq!(
        reopened.file_history().rom_picker_directory(),
        Some(rom_directory.as_path())
    );
}
