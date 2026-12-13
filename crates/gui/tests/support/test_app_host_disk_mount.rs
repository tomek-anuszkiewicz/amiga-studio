use crate::game_library::GameLibrary;
use crate::player::PlayerScreen;
use crate::{EmulatorApp, ViewMode};
use egui_kittest::{kittest::Queryable, Harness};
use std::fs;
use std::time::{Duration, Instant};

fn wait(harness: &mut Harness<'_, EmulatorApp>, ready: impl Fn(&EmulatorApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready(harness.state()) {
        assert!(Instant::now() < deadline, "GUI did not settle");
        harness.step();
        std::thread::sleep(super::HOST_RETRY_DELAY);
    }
    harness.step();
}

#[test]
fn replacement_looks_up_the_current_manifest_after_selection_and_ejection() {
    let library = tempfile::tempdir().unwrap();
    let directory = library.path().join("game");
    fs::create_dir_all(directory.join("disks")).unwrap();
    let mut rom = vec![0; 262_144];
    rom[..4].copy_from_slice(&0x70000_u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100_u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    fs::write(library.path().join("kick.rom"), rom).unwrap();
    let old = vec![0x11; 901_120];
    let new = vec![0x22; 901_120];
    let previous_path = directory.join("disks/Previous.adf");
    let proposed_path = directory.join("disks/Selected.adf");
    fs::write(&previous_path, &old).unwrap();
    fs::write(&proposed_path, &new).unwrap();
    let manifest = directory.join("game.json");
    fs::write(
        &manifest,
        serde_json::json!({
            "id": "test-game", "title": "Game", "configuration": "standard",
            "disks": [
                {"id": "previous", "filename": "Previous.adf", "allow_writing": false},
                {"id": "selected", "filename": "Selected.adf", "allow_writing": false}
            ],
            "mounted": ["previous", null, null, null]
        })
        .to_string(),
    )
    .unwrap();
    let game = GameLibrary::discover(library.path())
        .unwrap()
        .games
        .remove(0);
    let mut app = EmulatorApp::default();
    app.set_view_mode(ViewMode::ScreenOnly);
    app.player.native.library_root = Some(library.path().to_owned());
    app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
    app.start_library_game(game.clone(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    wait(&mut harness, |app| {
        app.player.screen == PlayerScreen::Session
            && app.player.mounted[0].as_deref() == Some("previous")
    });

    harness
        .state_mut()
        .mount_player_disk(0, Some("selected".into()));
    assert_eq!(
        harness.state().player.mounted[0].as_deref(),
        Some("previous")
    );
    // The disk still exists. Only the manifest has withdrawn its source
    // between queuing the selection and letting the owner handle it.
    let mut updated = game.manifest.clone();
    let selected = updated.disks.pop().unwrap();
    fs::write(&manifest, serde_json::to_vec(&updated).unwrap()).unwrap();
    wait(&mut harness, |app| app.file_error.is_some());
    assert_eq!(
        harness.state().file_error.as_deref(),
        Some("Could not open DF0 (Selected.adf): This disk is missing from the game's manifest")
    );
    assert!(harness.state().player.mounted[0].is_none());
    assert!(!harness.state().host.status.drives[0].inserted);
    assert!(harness.state().host.status.drives[0].read_only);
    assert!(harness.state().host.storage_reports.reports.is_empty());
    assert_eq!(fs::read(&previous_path).unwrap(), old);
    assert_eq!(fs::read(&proposed_path).unwrap(), new);
    harness.get_by_label("OK").click_accesskit();
    wait(&mut harness, |app| app.file_error.is_none());

    updated.disks.push(selected);
    fs::write(&manifest, serde_json::to_vec(&updated).unwrap()).unwrap();
    harness
        .state_mut()
        .mount_player_disk(0, Some("selected".into()));
    wait(&mut harness, |app| {
        app.player.mounted[0].as_deref() == Some("selected")
    });
    let mounted = harness.state().host.status.drives[0];
    assert!(mounted.inserted);
    let _ = updated.disks.pop();
    fs::write(&manifest, serde_json::to_vec(&updated).unwrap()).unwrap();
    harness
        .state_mut()
        .mount_player_disk(0, Some("selected".into()));
    wait(&mut harness, |app| !app.player.busy);
    assert!(harness.state().file_error.is_none());
    assert_eq!(
        harness.state().player.mounted[0].as_deref(),
        Some("selected")
    );
    assert_eq!(harness.state().host.status.drives[0], mounted);
}

#[test]
fn disk_clock_warning_is_shown_and_can_be_dismissed() {
    let mut host = super::AppHost::new(exchange::Startup::default(), || 0);
    let warning = "The disk was prepared for NTSC. This machine is running in PAL.";
    host.accept_disk_clock_warning(0, warning.into());

    let mut harness = Harness::builder().build_ui_state(
        |ui, host: &mut super::AppHost| {
            crate::layout::render_disk_clock_warning(ui.ctx(), &mut host.disk_clock_warnings);
        },
        host,
    );
    let message = format!("DF0: {warning}");
    assert!(harness.query_by_label("Disk timing warning").is_some());
    assert!(harness.query_by_label(&message).is_some());
    harness.get_by_label("OK").click_accesskit();
    harness.step();
    assert!(harness.state().disk_clock_warnings.is_empty());
    // The click frame still contains the modal it drew before handling dismissal.
    harness.step();
    assert!(harness.query_by_label(&message).is_none());
}
