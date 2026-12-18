#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]
mod common;
#[path = "common/disk_dma.rs"]
mod disk_dma;
#[path = "common/library_save.rs"]
mod library_save;
use egui_kittest::kittest::NodeT;
use exchange::commands::{HostCommand, StudioCommand};
use exchange::inspection::CpuInspection;
use exchange::machine_config::{A500Preset, DeviceKind, MachineConfig, VideoStandard};
use exchange::media::{MachineSetup, SourceImage};
use exchange::save_metadata::SaveAssociation;
use exchange::test_support::{NativeFixture, TestMediaSources, TestSave};
use gui::disk_storage::{disk_file, disk_image, prepare_disk};
use gui::game_library::{GameDisk, GameLibrary, GameManifest, LibraryGame};
use gui::player::PlayerScreen;
use gui::{EmulatorApp, ViewMode};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(".agent")
        .join("tmp")
        .join("player-workflow")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}
fn rom() -> Vec<u8> {
    let mut rom = vec![0; 262144];
    rom[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    rom
}
fn library() -> (PathBuf, GameLibrary) {
    let root = root();
    std::fs::write(root.join("kick.rom"), rom()).unwrap();
    for id in ["one", "two"] {
        let directory = root.join(id);
        std::fs::create_dir_all(directory.join("disks")).unwrap();
        std::fs::write(
            directory.join("disks/Disk 1.adf"),
            vec![if id == "one" { 0x11 } else { 0x22 }; 901120],
        )
        .unwrap();
        let manifest = GameManifest {
            id: id.into(),
            title: id.into(),
            configuration: "standard".into(),
            disks: vec![GameDisk {
                allow_writing: false,
                id: "disk-one".into(),
                filename: "Disk 1.adf".into(),
            }],
            mounted: [Some("disk-one".into()), None, None, None],
            start_states: Vec::new(),
            artwork: Some("missing-cover.png".into()),
            description: None,
        };
        std::fs::write(
            directory.join("game.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    }
    let library = GameLibrary::discover(&root).unwrap();
    assert!(library.errors.is_empty());
    assert_eq!(library.games.len(), 2);
    (root, library)
}

fn write_game_manifest(game: &LibraryGame) {
    std::fs::write(
        game.directory.join("game.json"),
        serde_json::to_vec(&game.manifest).unwrap(),
    )
    .unwrap();
}

#[test]
fn launch_save_reopen_relocate_and_restore_current_media() {
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    let mut app = EmulatorApp::default();
    app.set_view_mode(ViewMode::ScreenOnly);
    app.player.native.library_root = Some(root.clone());
    app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
    app.player.catalog.configurations[0].launch.drives[1] = true;
    app.start_library_game(library.games[0].clone(), None);
    let ctx = egui::Context::default();
    common::settle(&mut app, &ctx);
    assert!(app.host.status.running);
    assert!(app.host.status.drives[0].inserted);
    assert_eq!(app.player.screen, PlayerScreen::Session);
    common::command(&mut app, HostCommand::Pause);
    common::wait(&mut app, &ctx, |app| !app.host.status.running);
    let json = common::snapshot_json(&mut app);
    let state = TestSave::from_json(&json).unwrap();
    assert!(state.header.timestamp > 0);
    assert!(!state.header.screenshot_png.is_empty());
    assert_eq!(state.header.association.game_id.as_deref(), Some("one"));
    let first = common::persist_quicksave(&library.games[0], &json).unwrap();
    let second = common::persist_save(&library.games[0], &json).unwrap();
    assert_ne!(first, second);
    assert_eq!(
        gui::game_library::saves(&library.games[0])
            .unwrap()
            .entries
            .len(),
        2
    );
    assert!(gui::game_library::saves(&library.games[1])
        .unwrap()
        .entries
        .is_empty());
    let catalog = app.player.catalog.clone();
    drop(app);
    // Relocate the library and media and keep the stable game/disk locators.
    let moved_root = root.join("relocated");
    std::fs::create_dir(&moved_root).unwrap();
    let moved = moved_root.join("one");
    std::fs::rename(&library.games[0].directory, &moved).unwrap();
    std::fs::rename(&library.games[1].directory, moved_root.join("two")).unwrap();
    let old_copy = root.join("Renamed disk.adf");
    std::fs::rename(moved.join("disks/Disk 1.adf"), &old_copy).unwrap();
    let old_disk = std::fs::read(&old_copy).unwrap();
    std::fs::remove_file(root.join("kick.rom")).unwrap();
    let library = GameLibrary::discover(&moved_root).unwrap();
    let mut game = library
        .games
        .iter()
        .find(|g| g.manifest.id == "one")
        .unwrap()
        .clone();
    game.manifest.disks[0].filename = "Renamed disk.adf".into();
    // This unmounted disk has no source during restore.
    game.manifest.disks.push(GameDisk {
        allow_writing: false,
        id: "optional".into(),
        filename: "Unneeded.adf".into(),
    });
    game.manifest.mounted = [None, Some("disk-one".into()), None, None];
    std::fs::write(
        moved.join("game.json"),
        serde_json::to_vec(&game.manifest).unwrap(),
    )
    .unwrap();
    let saves = gui::game_library::saves(&game).unwrap().entries;
    assert_eq!(saves.len(), 2);
    assert_eq!(
        saves[0].path,
        moved
            .join("saves")
            .join("slots")
            .join(first.file_name().unwrap())
    );
    assert_eq!(
        saves[1].path,
        moved.join("saves").join(second.file_name().unwrap())
    );
    assert!(saves[0].quicksave());
    assert!(!saves[1].quicksave());
    for save in &saves {
        assert_eq!(
            save.header.as_ref().unwrap().screenshot_png,
            state.header.screenshot_png
        );
    }
    let snapshot: serde_json::Value = serde_json::from_str(&state.to_json().unwrap()).unwrap();
    let mut old_memory = snapshot.clone();
    old_memory["state"]["physical_memory"]["chip_ram"] = serde_json::json!([1, 2]);
    let mut track_overrides = snapshot.clone();
    track_overrides["state"]["floppy"]["drives"][0]["track_data"]["modified_tracks"] =
        serde_json::json!({});
    let mut old_disk_reference = snapshot.clone();
    old_disk_reference["state"]["floppy"]["drives"][0]["track_data"] =
        serde_json::json!({"name":"missing.adf","sha256":"bad digest"});
    let mut corrupt = snapshot;
    corrupt["header"]["screenshot_png"] = serde_json::json!("%%%");
    let invalid_machine = [
        (
            "catalog-old-memory.json",
            old_memory.to_string(),
            "expected a canonical Base64 string",
        ),
        (
            "catalog-track-overrides.json",
            track_overrides.to_string(),
            "unknown field `modified_tracks`",
        ),
        (
            "catalog-old-disk.json",
            old_disk_reference.to_string(),
            "unknown field `name`",
        ),
    ];
    let invalid_preview = ("catalog-corrupt.json", corrupt.to_string(), "offset 0");
    let original_files: Vec<_> = saves
        .iter()
        .map(|save| std::fs::read(&save.path).unwrap())
        .collect();
    for (name, contents, _) in invalid_machine.iter().chain([&invalid_preview]) {
        std::fs::write(moved.join("saves").join(name), contents).unwrap();
    }
    {
        let mut app = game_app(&moved_root);
        app.navigate_player(PlayerScreen::Library);
        let mut catalog = session_harness(app);
        common::settle_harness(&mut catalog);
        catalog.get_by_label("one").click_accesskit();
        common::wait_harness(&mut catalog, |app| {
            app.player.native.selected_saves.len() == saves.len() + invalid_machine.len() + 1
        });
        let listing = &catalog.state().player.native.selected_saves;
        for expected in &saves {
            let actual = listing
                .iter()
                .find(|entry| entry.path == expected.path)
                .unwrap();
            assert_eq!(actual.header, expected.header);
        }
        for (name, contents, _) in &invalid_machine {
            let path = moved.join("saves").join(name);
            let entry = listing.iter().find(|entry| entry.path == path).unwrap();
            assert_eq!(entry.header.as_ref(), Some(&state.header));
            assert!(entry.problem.is_none());
            assert_eq!(std::fs::read(&path).unwrap(), contents.as_bytes());
        }
        let (name, contents, expected) = &invalid_preview;
        let path = moved.join("saves").join(name);
        let entry = listing.iter().find(|entry| entry.path == path).unwrap();
        assert!(entry.header.is_none());
        assert!(entry.problem.as_deref().unwrap().contains(expected));
        catalog.get_by_label(name);
        catalog.get_by_label_contains(expected);
        assert_eq!(std::fs::read(&path).unwrap(), contents.as_bytes());
        let available = saves.len() + invalid_machine.len();
        assert_eq!(catalog.get_all_by_label("Load state").count(), available);
        assert_eq!(
            catalog.get_all_by_label("Edit description").count(),
            available
        );
        assert!(catalog.state().file_error.is_none());
    }
    for (save, bytes) in saves.iter().zip(&original_files) {
        assert_eq!(&std::fs::read(&save.path).unwrap(), bytes);
    }
    std::fs::remove_file(moved.join("saves").join(invalid_preview.0)).unwrap();
    let save_path = saves[0].path.clone();
    let save_bytes = std::fs::read(&save_path).unwrap();
    let mut reopened = EmulatorApp::default();
    reopened.set_view_mode(ViewMode::Developer);
    reopened.player.native.library_root = Some(moved_root.clone());
    reopened.player.catalog = catalog;
    reopened.player.catalog.configurations[0].name = "Renamed configuration".into();
    reopened.player.catalog.configurations[0].launch.rom = "Renamed Kickstart.rom".into();
    reopened.player.catalog.configurations[0].launch.preset = A500Preset::ExpandedPowerUser;
    reopened.player.catalog.configurations[0]
        .controls
        .ports
        .swap(0, 1);

    let unchanged = common::snapshot(&mut reopened);
    let status = reopened.host.status;
    assert_eq!(status.view, ViewMode::Developer);
    let renamed_rom = moved_root.join("Renamed Kickstart.rom");
    let renamed_disk = moved.join("disks/Renamed disk.adf");
    for (rom_bytes, disk_bytes, expected_error) in [
        (None, Some(old_disk.as_slice()), "Kickstart ROM"),
        (
            Some(vec![0x55; 262144]),
            Some(old_disk.as_slice()),
            "content does not match",
        ),
        (Some(rom()), None, "DF0 is unavailable"),
        (
            Some(rom()),
            Some([0x22; 17].as_slice()),
            "Unsupported ADF length: 17 bytes",
        ),
    ] {
        if let Some(bytes) = rom_bytes {
            std::fs::write(&renamed_rom, bytes).unwrap();
        }
        if let Some(bytes) = disk_bytes {
            std::fs::write(&renamed_disk, bytes).unwrap();
        } else {
            std::fs::remove_file(&renamed_disk).unwrap();
        }
        reopened.start_library_game(game.clone(), Some(save_path.clone()));
        common::wait(&mut reopened, &ctx, |app| !app.player.busy);
        let error = reopened.file_error.take().unwrap();
        assert!(error.contains(expected_error), "{error}");
        assert_eq!(reopened.host.status.generation, status.generation);
        assert_eq!(reopened.host.status.view, status.view);
        assert_eq!(reopened.host.status.running, status.running);
        assert_eq!(reopened.host.status.drives, status.drives);
        assert_eq!(common::snapshot(&mut reopened), unchanged);
        assert_eq!(std::fs::read(&save_path).unwrap(), save_bytes);
    }
    let disk = vec![0x22; ADF_BYTES];
    std::fs::write(&renamed_disk, &disk).unwrap();
    for (name, contents, expected_error) in invalid_machine {
        let path = moved.join("saves").join(name);
        reopened.start_library_game(game.clone(), Some(path.clone()));
        common::wait(&mut reopened, &ctx, |app| !app.player.busy);
        let error = reopened.file_error.take().unwrap();
        assert!(error.contains(expected_error), "{error}");
        assert_eq!(reopened.host.status.generation, status.generation);
        assert_eq!(reopened.host.status.view, status.view);
        assert_eq!(reopened.host.status.running, status.running);
        assert_eq!(reopened.host.status.drives, status.drives);
        assert_eq!(common::snapshot(&mut reopened), unchanged);
        assert_eq!(std::fs::read(&path).unwrap(), contents.as_bytes());
        std::fs::remove_file(path).unwrap();
    }
    reopened.start_library_game(game, Some(save_path.clone()));
    common::wait(&mut reopened, &ctx, |app| !app.player.busy);
    assert_eq!(reopened.host.status.view, ViewMode::ScreenOnly);
    assert!(reopened.host.status.running && reopened.host.status.continuous_run);
    assert!(reopened.file_error.is_none());
    common::command(&mut reopened, HostCommand::Pause);
    common::wait(&mut reopened, &ctx, |app| !app.host.status.running);
    let restored = common::snapshot(&mut reopened);
    assert_eq!(restored.active_preset(), A500Preset::Standard1Mb);
    assert!(restored.drive(0).inserted());
    let video = reopened
        .player
        .active_configuration
        .as_ref()
        .unwrap()
        .launch
        .video;
    assert!(common::drive_matches_adf(&restored, 0, &disk, video));
    assert!(!common::drive_matches_adf(&restored, 0, &old_disk, video));
    assert_eq!(std::fs::read(&old_copy).unwrap(), old_disk);
    assert_eq!(
        reopened.host.status.ports,
        [DeviceKind::Joystick, DeviceKind::Mouse]
    );
    assert_eq!(reopened.player.mounted[0].as_deref(), Some("disk-one"));
    assert_eq!(std::fs::read(&save_path).unwrap(), save_bytes);
    assert_eq!(std::fs::read(&renamed_disk).unwrap(), disk);
    assert!(reopened
        .host
        .status
        .drives
        .iter()
        .all(|drive| drive.read_only));
    // A save from the other game fails before replacing the healthy paused machine.
    let other = library
        .games
        .iter()
        .find(|g| g.manifest.id == "two")
        .unwrap()
        .clone();
    reopened.start_library_game(other, Some(saves[0].path.clone()));
    common::wait(&mut reopened, &ctx, |app| !app.player.busy);
    assert!(reopened.file_error.is_some());
    assert_eq!(common::snapshot(&mut reopened), restored);

    reopened.file_error = None;
    let mut h = session_harness(reopened);
    common::settle_harness(&mut h);
    let before_reset = h.state().host.status;
    std::fs::remove_file(&renamed_disk).unwrap();
    h.get_by_label("Reset").click_accesskit();
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    let error = h.state().file_error.as_deref().unwrap();
    assert!(
        error.contains("DF1") && error.contains("unavailable"),
        "{error}"
    );
    let rejected = h.state().host.status;
    assert!(!rejected.running);
    assert_eq!(rejected.generation, before_reset.generation);
    assert_eq!(
        rejected.drive_reset_sequence,
        before_reset.drive_reset_sequence
    );
    assert_eq!(rejected.drives, before_reset.drives);
    assert_eq!(h.state().player.mounted, state.header.association.mounted);
    assert_eq!(common::snapshot(h.state_mut()), restored);
    for (save, bytes) in saves.iter().zip(&original_files) {
        assert_eq!(&std::fs::read(&save.path).unwrap(), bytes);
    }
    h.get_by_label("OK").click_accesskit();
    common::settle_harness(&mut h);

    std::fs::write(&renamed_disk, &disk).unwrap();
    // Saving validates the current disk source, so check the saved association after restoring it.
    let unchanged = common::observe_save(h.state_mut());
    assert_eq!(unchanged.header.association, state.header.association);
    assert_eq!(*unchanged.state, restored);
    h.get_by_label("Reset").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.host.status.generation > before_reset.generation
    });
    assert!(h.state().host.status.running);
    assert_eq!(
        h.state().player.mounted,
        [None, Some("disk-one".into()), None, None]
    );
    let reset = common::snapshot(h.state_mut());
    assert!(!reset.drive(0).inserted());
    assert!(reset.drive(1).inserted());
    assert!(reset.same_configuration(&restored));
    assert_eq!(reset.kickstart_rom(), restored.kickstart_rom());
    assert!(reset.drive(1).same_tracks(&restored.drive(0)));
}
#[test]
fn invalid_launch_and_mount_keep_previous_machine_and_confirmed_labels() {
    let mut app = EmulatorApp::default();
    let ctx = egui::Context::default();
    common::settle(&mut app, &ctx);
    let before = common::snapshot(&mut app);
    let setup = MachineSetup {
        config: MachineConfig::default(),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true; 4],
        rom: vec![0; 12],
        disks: std::array::from_fn(|_| None),
    };
    assert!(common::command(
        &mut app,
        HostCommand::Launch {
            read_only: [true; 4],
            disk_files: Default::default(),
            rom_name: None,
            disk_names: [None, None, None, None],
            setup,
            association: SaveAssociation::default()
        }
    )
    .value
    .is_err());
    assert_eq!(common::snapshot(&mut app), before);
    assert!(common::command(
        &mut app,
        HostCommand::MountDisk {
            read_only: true,
            file: Some(disk_image(vec![0; 10], None)),
            name: None,
            drive: 0,
            prepared: None,
            disk_id: Some("bad".into())
        }
    )
    .value
    .is_err());
    assert_eq!(common::snapshot(&mut app), before);
    assert_eq!(app.player.mounted, [None, None, None, None]);
}
#[test]
fn library_draft_startup_disks_do_not_change_the_paused_session() {
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    let mut app = game_app(&root);
    app.player.catalog.configurations[0].launch.drives = [true; 4];
    app.start_library_game(library.games[0].clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.state_mut().player.captured = true;
    common::settle_harness(&mut h);
    h.get_by_label("Library").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    assert!(!h.state().player.captured);
    let layout = [Some(("disk-one", "Disk 1.adf", 0x11)), None, None, None];
    let machine = common::observe_save(h.state_mut());
    let generation = h.state().host.status.generation;

    h.get_by_label("two").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Edit game").click_accesskit();
    common::settle_harness(&mut h);
    h.state_mut()
        .player
        .native
        .library_editor
        .as_mut()
        .unwrap()
        .select_startup_disk(0, None);
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-one"));
    h.get_by_label("Cancel").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Return to session").click_accesskit();
    common::settle_harness(&mut h);
    assert!(!h.state().host.status.running);
    assert_eq!(h.state().host.status.generation, generation);
    let returned = assert_player_disk_layout(&mut h, layout);
    assert_eq!(returned.header.association, machine.header.association);
    assert_eq!(returned.header.read_only, machine.header.read_only);
    assert_eq!(returned.state, machine.state);
}

#[test]
fn library_load_state_uses_manual_pause_for_same_and_different_entries() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    const SAVED_D7: u32 = 0x1234_5678;
    let (root, library) = library();
    let selected = &library.games[0];
    let mut app = game_app(&root);
    app.start_library_game(selected.clone(), None);
    common::command(&mut app, HostCommand::Pause);
    common::edit_fixture(
        &mut app,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: exchange::commands::EditRegister::D(7),
            value: SAVED_D7,
        }),
    );
    assert!(app.host.status.manually_paused);
    let saved_path = common::persist_save(selected, &common::snapshot_json(&mut app)).unwrap();
    let mut h = session_harness(app);

    for outgoing in &library.games {
        for manually_paused in [false, true] {
            h.state_mut().start_library_game(outgoing.clone(), None);
            common::wait_harness(&mut h, |app| app.host.status.running);
            assert_eq!(
                h.state()
                    .player
                    .native
                    .active_game
                    .as_ref()
                    .unwrap()
                    .manifest
                    .id,
                outgoing.manifest.id
            );
            assert!(!h.state().host.status.manually_paused);
            if manually_paused {
                h.get_by_label("Pause").click_accesskit();
                common::wait_harness(&mut h, |app| !app.host.status.running);
            }
            h.get_by_label("Library").click_accesskit();
            common::wait_harness(&mut h, |app| !app.host.status.running);
            assert_eq!(h.state().host.status.manually_paused, manually_paused);
            let before = common::snapshot(h.state_mut());
            assert_eq!(common::read_cpu(h.state_mut()).d_long(7), 0);

            h.get_by_role_and_label(Role::Button, "one")
                .click_accesskit();
            common::wait_harness(&mut h, |app| {
                app.player
                    .native
                    .selected_saves
                    .iter()
                    .any(|save| save.path == saved_path)
            });
            assert_eq!(h.state().player.native.selected_saves.len(), 1);
            assert_eq!(common::snapshot(h.state_mut()), before);
            let generation = h.state().host.status.generation;
            h.get_by_label("Load state").click_accesskit();
            common::wait_harness(&mut h, |app| {
                app.host.status.generation > generation
                    && app.player.screen == PlayerScreen::Session
            });
            let app = h.state();
            assert_eq!(app.host.status.generation, generation + 1);
            assert_eq!(
                app.host.status.running, !manually_paused,
                "ordinary load from {}, manually paused: {manually_paused}",
                outgoing.manifest.id
            );
            assert_eq!(app.host.status.manually_paused, manually_paused);
            assert_eq!(
                app.player.native.active_game.as_ref().unwrap().manifest.id,
                "one"
            );
            assert!(h.query_by_label("Replace session").is_none());
            if !manually_paused {
                common::command(h.state_mut(), HostCommand::Pause);
            }
            let restored = TestSave::from_json(&common::snapshot_json(h.state_mut())).unwrap();
            assert_eq!(restored.cpu().d_long(7), SAVED_D7);
            assert_eq!(restored.header.association.game_id.as_deref(), Some("one"));
            assert_eq!(
                restored.header.association.mounted[0].as_deref(),
                Some("disk-one")
            );
        }
    }
}

#[test]
fn library_load_state_uses_the_selected_configuration_when_two_roots_reuse_a_game_id() {
    use egui_kittest::kittest::Queryable;
    use gui::library_edit::GameDraft;

    let (first_root, first_library) = library();
    let (second_root, second_library) = library();
    let first = &first_library.games[0];
    let mut draft = GameDraft::edit(second_library.games[0].clone());
    draft.configuration = "swapped".into();
    let second = draft.save(&second_root, [true; 4]).unwrap().game;
    assert_eq!(first.manifest.id, second.manifest.id);

    let mut other_app = game_app(&second_root);
    let mut configuration = other_app.player.catalog.configurations[0].clone();
    configuration.id = "swapped".into();
    configuration.name = "Swapped ports".into();
    configuration.controls.ports.swap(0, 1);
    other_app.navigate_player(PlayerScreen::Configuration);
    common::settle(&mut other_app, &egui::Context::default());
    other_app
        .player
        .editor
        .as_mut()
        .unwrap()
        .catalog
        .configurations
        .push(configuration);
    other_app.save_configuration_edit();
    common::settle(&mut other_app, &egui::Context::default());
    assert!(other_app.player.editor.is_none());
    other_app.start_library_game(second.clone(), None);
    common::command(&mut other_app, HostCommand::Pause);
    let json = common::snapshot_json(&mut other_app);
    let path = common::persist_save(&second, &json).unwrap();
    let active_save = common::persist_save(first, &json).unwrap();

    let mut app = game_app(&first_root);
    app.start_library_game(first.clone(), None);
    let mut h = session_harness(app);
    common::settle_harness(&mut h);
    assert_eq!(
        h.state().host.status.ports,
        [DeviceKind::Mouse, DeviceKind::Joystick]
    );
    h.get_by_label("Library").click_accesskit();
    common::settle_harness(&mut h);
    common::select_library(&mut h, &second_root);
    common::wait_harness(&mut h, |app| app.player.native.library.games.len() == 2);

    let active_disk = first.directory.join("disks/Disk 1.adf");
    let selected_disk = second.directory.join("disks/Disk 1.adf");
    let old = std::fs::read(&active_disk).unwrap();
    assert_eq!(std::fs::read(&selected_disk).unwrap(), old);
    std::fs::remove_file(&active_disk).unwrap();
    common::command(h.state_mut(), HostCommand::Pause);
    common::wait_harness(&mut h, |app| !app.host.status.running);
    let before = common::snapshot(h.state_mut());
    let generation = h.state().host.status.generation;
    let original_save = std::fs::read(&path).unwrap();
    h.get_by_label("Return to session").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.player.screen == PlayerScreen::Session && app.player.native.saves.len() == 1
    });
    h.get_by_label("Load state").click_accesskit();
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    let message = h.state().file_error.as_deref().unwrap();
    assert!(
        message.contains("DF0") && message.contains("unavailable"),
        "{message}"
    );
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(common::snapshot(h.state_mut()), before);
    assert_eq!(std::fs::read(&selected_disk).unwrap(), old);
    assert_eq!(std::fs::read(&path).unwrap(), original_save);
    assert_eq!(std::fs::read(&active_save).unwrap(), original_save);
    h.get_by_label("OK").click_accesskit();
    common::settle_harness(&mut h);

    h.get_by_label("Library").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("one").click_accesskit();
    common::wait_harness(&mut h, |app| app.player.native.selected_saves.len() == 1);
    let generation = h.state().host.status.generation;
    h.get_by_label("Load state").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.generation > generation);
    assert!(!h.state().host.status.running);
    assert!(h.state().host.status.manually_paused);
    assert!(h.query_by_label("Replace session").is_none());

    let app = h.state();
    assert!(app.file_error.is_none());
    assert_eq!(app.player.screen, PlayerScreen::Session);
    assert_eq!(
        app.player.active_configuration.as_ref().unwrap().id,
        "swapped"
    );
    assert_eq!(
        app.host.status.ports,
        [DeviceKind::Joystick, DeviceKind::Mouse]
    );
}

fn player_drive_dropdown<'a>(
    h: &'a egui_kittest::Harness<'_, EmulatorApp>,
    drive_label: &str,
) -> egui_kittest::Node<'a> {
    use egui_kittest::kittest::Queryable;
    let row = h
        .get_all_by_value(drive_label)
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Label)
        .unwrap()
        .accesskit_node()
        .bounding_box()
        .unwrap();
    h.get_all_by_role(egui::accesskit::Role::ComboBox)
        .find(|n| {
            n.accesskit_node()
                .bounding_box()
                .is_some_and(|b| b.x0 >= row.x1 && b.y0 < row.y1 && b.y1 > row.y0)
        })
        .unwrap()
}

fn assert_player_drive_text(
    h: &egui_kittest::Harness<'_, EmulatorApp>,
    drive_label: &str,
    expected: &str,
) {
    let dropdown = player_drive_dropdown(h, drive_label).rect();
    // egui paints the current choice without exposing it on the ComboBox node.
    assert!(
        h.output().shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Text(text)
                if text.galley.text() == expected
                    && dropdown.contains(text.pos)
                    && shape.clip_rect.contains(text.pos)
        )),
        "{drive_label} dropdown should display {expected:?}"
    );
}

fn open_player_drive(h: &mut egui_kittest::Harness<'_, EmulatorApp>, drive_label: &str) {
    use egui_kittest::kittest::Queryable;
    player_drive_dropdown(h, drive_label).click();
    h.step();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.query_by_label("Eject / Empty").is_none() {
        h.step();
        assert!(
            std::time::Instant::now() < deadline,
            "{drive_label} menu did not open"
        );
    }
}

fn eject_first_game_disk(h: &mut egui_kittest::Harness<'_, EmulatorApp>) {
    use egui_kittest::kittest::Queryable;

    open_player_drive(h, "DF0:");
    h.get_by_label("Eject / Empty").click();
    common::wait_harness(h, |app| app.player.mounted[0].is_none());
}

#[test]
fn plain_eject_leaves_the_drive_empty_before_a_recording_reaches_storage() {
    use egui_kittest::kittest::Queryable;
    use exchange::host_runtime::RecordingDelivery;
    use exchange::test_support::indexed_sector_write;

    let (root, mut library) = library();
    let profile = tempfile::tempdir().unwrap();
    let game = &mut library.games[0];
    game.manifest.disks[0].allow_writing = true;
    write_game_manifest(game);
    let disk = game.directory.join("disks/Disk 1.adf");
    let original = std::fs::read(&disk).unwrap();
    let payload = [0x93; 512];
    assert_ne!(&original[..512], &payload);

    let (sector, write) = indexed_sector_write(0, &payload, 0);
    let mut guest = vec![0x46, 0xfc, 0x27, 0x00]; // Mask interrupts while polling.
    for (address, value) in [
        (0xbfe001_u32, 0x00fe_u16),
        (0xbfe201, 1), // Map Chip RAM to the low addresses used by DMA.
        (0xbfd100, 0xff),
        (0xbfd300, 0xff),
        (0xbfd100, 0x7f),
    ] {
        guest.extend([0x13, 0xfc]);
        guest.extend(value.to_be_bytes());
        guest.extend(address.to_be_bytes());
    }
    for (index, word) in sector.chunks_exact(2).enumerate() {
        guest.extend([0x33, 0xfc, word[0], word[1]]);
        guest.extend((0x2000_u32 + index as u32 * 2).to_be_bytes());
    }
    guest.extend(write);
    let mut kickstart = rom();
    kickstart[0x100..0x100 + guest.len()].copy_from_slice(&guest);
    std::fs::write(root.join("kick.rom"), kickstart).unwrap();

    let delivery = RecordingDelivery::default();
    let mut startup = exchange::Startup::default();
    startup.view = ViewMode::ScreenOnly;
    startup.floppy_log_directory = Some(Some(profile.path().to_owned()));
    startup.recording_delivery = Some(delivery.clone());
    let mut app = EmulatorApp::with_startup(startup);
    app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
    app.player.native.library_root = Some(root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.host.status.running && delivery.held() == 1
    });
    let before = h.state().host.status;
    assert!(before.drives[0].inserted && before.drives[0].write_access);
    assert_eq!(std::fs::read(&disk).unwrap(), original);
    assert!(!profile.path().join("floppy-errors.log").exists());

    eject_first_game_disk(&mut h);
    let ejected = h.state().host.status;
    assert!(!ejected.drives[0].inserted && ejected.drives[0].read_only);
    assert!(!ejected.drives[0].write_access && ejected.running);
    assert_eq!(ejected.generation, before.generation);
    assert_player_drive_text(&h, "DF0:", "Empty");
    common::wait_harness(&mut h, |app| app.host.status.cck > ejected.cck);
    assert_eq!(delivery.held(), 1);
    assert!(h.state().file_error.is_none());
    assert!(h.query_by_label("Storage errors").is_none());

    delivery.release();
    let cause = "The original disk mount is no longer authorized";
    let log_path = profile.path().join("floppy-errors.log");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        h.step();
        let advanced = h.state().host.status.cck > ejected.cck;
        let logged = std::fs::read_to_string(&log_path).is_ok_and(|log| log.contains(cause));
        let displayed =
            h.query_by_label("Storage errors").is_some() && h.query_by_label(cause).is_some();
        assert!(
            std::time::Instant::now() < deadline,
            "Recording refusal did not settle with guest progress, a log entry and a GUI report (progress {advanced}, log {logged}, GUI {displayed})"
        );
        if advanced && logged && displayed {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(delivery.held(), 0);
    assert_eq!(std::fs::read(&disk).unwrap(), original);
    assert!(h.state().file_error.is_none());
    assert!(h.query_by_label("OK").is_none());
    assert_eq!(
        std::fs::read_to_string(&log_path)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["Write disk recording | DF0 | Disk 1.adf | The original disk mount is no longer authorized | The update did not reach storage."]
    );
}

#[test]
fn native_player_queues_complete_adfs_and_reports_read_and_format_failures() {
    use egui_kittest::kittest::Queryable;
    use exchange::host_runtime::{AdfObservation, AdfTrace};
    use exchange::test_support::indexed_sector_write;

    let (root, mut library) = library();
    let game = &mut library.games[0];
    let ordinary_path = game.directory.join("disks/Disk 1.adf");
    let extended_path = game.directory.join("disks/Extended.adf");
    let mut ordinary = vec![0x11; ADF_BYTES];
    let ordinary_sector = [0x73; 512];
    ordinary[..512].copy_from_slice(&ordinary_sector);
    ordinary[ADF_BYTES - 512..].fill(0xa6);
    std::fs::write(&ordinary_path, &ordinary).unwrap();

    let extended_sector = [0x4a; 512];
    let (mut track, _) = indexed_sector_write(0, &extended_sector, 0);
    const RAW_BYTES: u32 = 12_500;
    track.resize(RAW_BYTES as usize, 0xaa);
    let mut extended = b"UAE-1ADF".to_vec();
    extended.extend([0, 0, 0, 160]);
    for surface in 0..160 {
        let allocation = if surface == 0 { RAW_BYTES } else { 0 };
        extended.extend([0, 0, 0, 1]);
        extended.extend(allocation.to_be_bytes());
        extended.extend((allocation * 8).to_be_bytes());
    }
    extended.extend(track);
    std::fs::write(&extended_path, &extended).unwrap();
    game.manifest.disks.push(GameDisk {
        allow_writing: false,
        id: "extended".into(),
        filename: "Extended.adf".into(),
    });
    write_game_manifest(game);

    let trace = AdfTrace::default();
    let mut startup = exchange::Startup::default();
    startup.view = ViewMode::ScreenOnly;
    startup.adf_trace = Some(trace.clone());
    let mut app = EmulatorApp::with_startup(startup);
    app.player.native.library_root = Some(root);
    app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.player.mounted[0].as_deref() == Some("disk-one")
    });
    let generation = h.state().host.status.generation;
    let expect_image = |observations: &[AdfObservation],
                        expected: &[u8],
                        expected_disk: &str,
                        success| {
        let images = observations
            .iter()
            .filter_map(|observation| match observation {
                AdfObservation::Image {
                    request,
                    generation,
                    drive,
                    disk,
                    bytes,
                } => Some((request, generation, drive, disk, bytes)),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [(request, generation, drive, disk, bytes)] = images.as_slice() else {
            panic!(
                "Expected one complete ADF at host preparation, got {}",
                images.len()
            );
        };
        assert_eq!(**drive, 0);
        assert_eq!(disk.as_deref(), Some(expected_disk));
        assert_eq!(bytes.len(), expected.len());
        assert!(
            bytes.as_slice() == expected,
            "DF0 received different ADF bytes"
        );
        assert!(observations.iter().any(|entry| matches!(entry, AdfObservation::BeforeRead { request: read_id, generation: read_generation } if read_id == *request && read_generation == *generation)));
        assert!(observations.iter().any(|entry| matches!(entry, AdfObservation::Reply { request: reply_id, accepted } if reply_id == *request && *accepted == success)));
    };
    expect_image(&trace.take(), &ordinary, "disk-one", true);
    common::command(h.state_mut(), HostCommand::Pause)
        .value
        .unwrap();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    assert_eq!(disk_dma::read_sector(h.state_mut(), 0, 0), ordinary_sector);
    common::settle_harness(&mut h);

    let select = |h: &mut egui_kittest::Harness<'_, EmulatorApp>, label: &str| {
        open_player_drive(h, "DF0:");
        h.get_by_label(label).click();
        h.step();
    };
    let assert_failed_mount = |h: &egui_kittest::Harness<'_, EmulatorApp>| {
        assert_eq!(h.state().host.status.generation, generation);
        let drive = h.state().host.status.drives[0];
        assert!(!drive.inserted && drive.read_only && !drive.write_access);
        assert_player_drive_text(h, "DF0:", "Empty");
        assert!(h.query_by_label("Storage errors").is_none());
    };
    let dismiss = |h: &mut egui_kittest::Harness<'_, EmulatorApp>| {
        h.get_by_label("OK").click_accesskit();
        common::wait_harness(h, |app| app.file_error.is_none());
    };

    trace.hold_next_read();
    select(&mut h, "2 - Extended.adf");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !trace.read_is_held() || h.state().host.status.drives[0].inserted {
        h.step();
        assert!(
            std::time::Instant::now() < deadline,
            "Host read did not wait after ejection"
        );
        std::thread::sleep(exchange::host_runtime::HOST_RETRY_DELAY);
    }
    assert_failed_mount(&h);
    assert!(h.state().file_error.is_none());
    let observations = trace.take();
    let [AdfObservation::ReplacementReady {
        request,
        generation: ejected_generation,
        drive,
        status,
    }, AdfObservation::BeforeRead {
        request: read_id,
        generation: read_generation,
    }] = observations.as_slice()
    else {
        panic!("The replacement was not acknowledged before the host read");
    };
    assert_eq!(
        (*drive, *ejected_generation, *read_generation),
        (0, generation, generation)
    );
    assert_eq!(request, read_id);
    assert!(!status.inserted && status.read_only);
    std::fs::remove_file(&extended_path).unwrap();
    trace.release_read();
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    let error = h.state().file_error.as_deref().unwrap();
    let missing = std::fs::File::open(&extended_path).unwrap_err().to_string();
    assert!(
        error.starts_with("Could not open DF0 (Extended.adf): ") && error.contains(&missing),
        "{error}"
    );
    let rejected = trace.take();
    assert!(
        matches!(rejected.as_slice(), [AdfObservation::Reply { request: rejected_id, accepted: false }] if rejected_id == request),
        "Expected only a rejected reply for DF0 request {request}, got {rejected:?}"
    );
    assert_failed_mount(&h);
    dismiss(&mut h);

    select(&mut h, "1 - Disk 1.adf");
    common::wait_harness(&mut h, |app| {
        app.player.mounted[0].as_deref() == Some("disk-one")
    });
    expect_image(&trace.take(), &ordinary, "disk-one", true);
    let invalid = b"Unsupported ADF length";
    std::fs::write(&extended_path, invalid).unwrap();
    select(&mut h, "2 - Extended.adf");
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    assert_eq!(
        h.state().file_error.as_deref(),
        Some("Could not open DF0 (Extended.adf): Unsupported ADF length: 22 bytes")
    );
    assert_failed_mount(&h);
    expect_image(&trace.take(), invalid, "extended", false);
    assert_eq!(std::fs::read(&extended_path).unwrap(), invalid);
    dismiss(&mut h);

    std::fs::write(&extended_path, &extended).unwrap();
    select(&mut h, "2 - Extended.adf");
    common::wait_harness(&mut h, |app| {
        app.player.mounted[0].as_deref() == Some("extended")
    });
    expect_image(&trace.take(), &extended, "extended", true);
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(disk_dma::read_sector(h.state_mut(), 0, 0), extended_sector);
    assert_eq!(std::fs::read(&ordinary_path).unwrap(), ordinary);
    assert_eq!(std::fs::read(&extended_path).unwrap(), extended);
}

const ADF_BYTES: usize = 901_120;
type DiskLayout<'a> = [Option<(&'a str, &'a str, u8)>; 4];

fn assert_player_disk_labels(h: &egui_kittest::Harness<'_, EmulatorApp>, layout: DiskLayout<'_>) {
    assert_eq!(
        h.state().player.mounted,
        layout.map(|disk| disk.map(|(id, _, _)| id.to_owned()))
    );
    for (drive, disk) in layout.into_iter().enumerate() {
        let status = h.state().host.status.drives[drive];
        assert!(status.connected, "DF{drive} should be attached");
        assert_eq!(status.inserted, disk.is_some(), "DF{drive} owner status");
        assert_player_drive_text(
            h,
            &format!("DF{drive}:"),
            disk.map_or("Empty", |(_, label, _)| label),
        );
    }
}

fn assert_player_disk_layout(
    h: &mut egui_kittest::Harness<'_, EmulatorApp>,
    layout: DiskLayout<'_>,
) -> common::ObservedSave {
    assert_player_disk_labels(h, layout);
    let snapshot = common::observe_save(h.state_mut());
    assert_eq!(
        snapshot.header.association.mounted,
        h.state().player.mounted
    );
    for (index, expected) in layout.into_iter().enumerate() {
        let drive = snapshot.state.drive(index);
        assert!(drive.connected());
        assert_eq!(drive.inserted(), expected.is_some());
        if let Some((id, _, fill)) = expected {
            let video = h
                .state()
                .player
                .active_configuration
                .as_ref()
                .unwrap()
                .launch
                .video;
            assert!(
                common::drive_matches_adf(&snapshot.state, index, &vec![fill; ADF_BYTES], video),
                "Full tracks for {id}"
            );
        }
    }
    snapshot
}

#[test]
fn unassigned_imports_stay_empty_on_boot_and_reset_and_remain_available() {
    use egui_kittest::kittest::Queryable;
    use gui::library_edit::GameDraft;

    let root = root();
    std::fs::write(root.join("kick.rom"), rom()).unwrap();
    let mut draft = GameDraft::new("standard".into());
    draft.name = "Unassigned imports".into();
    let imports = [("first.adf", 0x12), ("second.adf", 0x34)];
    for (name, fill) in imports {
        let source = root.join(name);
        std::fs::write(&source, vec![fill; ADF_BYTES]).unwrap();
        assert!(draft.add_disks(&[source]).is_empty());
    }
    assert_eq!(
        std::array::from_fn(|drive| draft.startup_disk(drive)),
        [const { None }; 4]
    );
    let game = draft.save(&root, [true; 4]).unwrap().game;
    assert_eq!(game.manifest.mounted, [const { None }; 4]);

    for (name, _) in imports {
        std::fs::remove_file(root.join(name)).unwrap();
    }
    let reopened = GameLibrary::discover(&root).unwrap().games.remove(0);
    let edit = GameDraft::edit(reopened.clone());
    assert_eq!(
        std::array::from_fn(|drive| edit.startup_disk(drive)),
        [const { None }; 4]
    );
    assert_eq!(reopened.manifest.disks.len(), imports.len());
    for (disk, (name, fill)) in reopened.manifest.disks.iter().zip(imports) {
        assert_eq!(disk.filename, name);
        let relative = Path::new("disks").join(name);
        assert_eq!(
            std::fs::read(reopened.directory.join(relative)).unwrap(),
            vec![fill; ADF_BYTES]
        );
    }

    let mut app = game_app(&root);
    app.player.catalog.configurations[0].launch.drives = [true; 4];
    app.start_library_game(reopened.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    assert_player_disk_layout(&mut h, [None; 4]);

    open_player_drive(&mut h, "DF2:");
    h.get_by_label("2 - second.adf").click();
    common::settle_harness(&mut h);
    assert_player_disk_layout(
        &mut h,
        [None, None, Some(("disk-2", "second.adf", 0x34)), None],
    );

    let generation = h.state().host.status.generation;
    h.get_by_label("Reset").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.generation > generation);
    assert_player_disk_layout(&mut h, [None; 4]);
    assert_eq!(
        std::fs::read(
            reopened
                .directory
                .join("disks")
                .join(&reopened.manifest.disks[1].filename)
        )
        .unwrap(),
        vec![0x34; ADF_BYTES]
    );
}

#[test]
fn player_disk_selection_and_ejection_publish_only_acknowledged_mounts() {
    use egui_kittest::{kittest::Queryable, Harness};

    let (root, mut library) = library();
    let game = &mut library.games[0];
    let second_adf = vec![0x33; ADF_BYTES];
    std::fs::write(game.directory.join("disks/Disk 2.adf"), &second_adf).unwrap();
    game.manifest.disks.push(GameDisk {
        allow_writing: false,
        id: "disk-two".into(),
        filename: "Disk 2.adf".into(),
    });
    write_game_manifest(game);
    let mut app = EmulatorApp::default();
    app.set_view_mode(ViewMode::ScreenOnly);
    app.player.native.library_root = Some(root.clone());
    app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
    app.start_library_game(game.clone(), None);
    common::command(&mut app, HostCommand::Pause);
    common::persist_quicksave(game, &common::snapshot_json(&mut app)).unwrap();
    app.navigate_player(PlayerScreen::Session);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut h);
    open_player_drive(&mut h, "DF0:");
    h.get_by_label("2 - Disk 2.adf").click();
    h.step();
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-one"));
    common::settle_harness(&mut h);
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-two"));
    assert!(h.state().host.status.drives[0].inserted);
    assert_eq!(
        observe_drive(h.state_mut(), 0, Some(second_adf.clone())),
        (true, Some(true)),
        "DF0 did not receive the selected disk's complete tracks"
    );
    let mut different_adf = second_adf.clone();
    different_adf[ADF_BYTES - 1] ^= 1;
    assert_eq!(
        observe_drive(h.state_mut(), 0, Some(different_adf)),
        (true, Some(false)),
        "DF0 matched an ADF with a different byte on the final track"
    );
    assert_eq!(
        prepare_disk(&second_adf[..ADF_BYTES - 1], VideoStandard::Pal, None).unwrap_err(),
        format!("Unsupported ADF length: {} bytes", ADF_BYTES - 1)
    );
    common::settle_harness(&mut h);
    open_player_drive(&mut h, "DF0:");
    h.get_by_label("Eject / Empty").click();
    h.step();
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-two"));
    common::settle_harness(&mut h);
    assert!(h.state().player.mounted[0].is_none());
    assert!(!h.state().host.status.drives[0].inserted);
    assert_eq!(observe_drive(h.state_mut(), 0, None), (false, None));

    let source = game.directory.join("disks/Disk 2.adf");
    assert_eq!(std::fs::read(&source).unwrap(), second_adf);
    std::fs::remove_file(&source).unwrap();
    let generation = h.state().host.status.generation;
    h.get_by_label("Quick load").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.host.status.generation > generation && !app.host.status.running
    });
    assert!(h.query_by_label("Replace session").is_none());
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-one"));
    let offline_disk = &h.state().player.disks[1];
    assert_eq!(offline_disk.id, "disk-two");
    assert_eq!(offline_disk.file, Some(disk_file(source.clone())));
    assert!(!source.try_exists().unwrap());
    open_player_drive(&mut h, "DF0:");
    h.get_by_label("2 - Disk 2.adf").click();
    common::settle_harness(&mut h);
    assert!(h.state().player.mounted[0].is_none());
    assert!(!h.state().host.status.drives[0].inserted);
    assert!(h.state().host.status.drives[0].read_only);
    let error = h.state().file_error.as_deref().unwrap();
    assert!(error.contains("Could not open DF0 (Disk 2.adf)"), "{error}");
    h.get_by_label("OK");
    assert!(h.query_by_label("Storage errors").is_none());
    assert_eq!(observe_drive(h.state_mut(), 0, None), (false, None));
    h.get_by_label("OK").click_accesskit();
    common::settle_harness(&mut h);

    let invalid_adf = b"readable but invalid ADF";
    std::fs::write(&source, invalid_adf).unwrap();
    h.state_mut().start_library_game(game.clone(), None);
    common::wait_harness(&mut h, |app| {
        app.player.mounted[0].as_deref() == Some("disk-one")
    });
    open_player_drive(&mut h, "DF0:");
    h.get_by_label("2 - Disk 2.adf").click();
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    let error = h.state().file_error.as_deref().unwrap();
    assert!(error.contains("Could not open DF0 (Disk 2.adf)"), "{error}");
    assert!(error.contains("Unsupported ADF length"), "{error}");
    assert!(h.state().host.status.drives[0].read_only);
    assert_eq!(observe_drive(h.state_mut(), 0, None), (false, None));
    assert_eq!(std::fs::read(&source).unwrap(), invalid_adf);
    assert!(h.query_by_label("Storage errors").is_none());
    h.get_by_label("OK").click_accesskit();
    common::settle_harness(&mut h);

    let replacement_adf = vec![0x44; ADF_BYTES];
    std::fs::write(source, &replacement_adf).unwrap();
    h.state_mut().start_library_game(game.clone(), None);
    common::settle_harness(&mut h);
    open_player_drive(&mut h, "DF0:");
    h.get_by_label("2 - Disk 2.adf").click();
    common::settle_harness(&mut h);
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-two"));
    assert_eq!(
        observe_drive(h.state_mut(), 0, Some(replacement_adf)),
        (true, Some(true)),
        "DF0 opened the current file when reinserting the disk"
    );
}

fn game_with_save_browsing_another_library() -> (
    egui_kittest::Harness<'static, EmulatorApp>,
    LibraryGame,
    PathBuf,
) {
    use egui_kittest::kittest::Queryable;

    let (root, mut first_library) = library();
    let (other_root, _) = library();
    let game = first_library.games.remove(0);
    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    h.get_by_label("Quick save").click_accesskit();
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 1);
    let path = h.state().player.native.saves[0].path.clone();

    select_library_with_current_profiles(&mut h, &other_root);
    common::wait_harness(&mut h, |app| {
        app.player.native.library.games.iter().any(|entry| {
            entry.manifest.id == game.manifest.id
                && entry.directory.parent() == Some(other_root.as_path())
        })
    });
    assert!(!h.state().host.status.running);
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .directory,
        game.directory
    );
    assert_eq!(h.state().player.native.saves[0].path, path);
    (h, game, path)
}

#[test]
fn game_disk_choice_and_catalog_load_follow_the_retained_entry_within_its_original_library() {
    use egui_kittest::kittest::Queryable;

    let (mut h, original, save) = game_with_save_browsing_another_library();
    let root = original.directory.parent().unwrap();
    let saved_bytes = std::fs::read(&save).unwrap();
    let moved = root.join("Moved game");
    if cfg!(windows) {
        eject_first_game_disk(&mut h);
    }
    std::fs::rename(&original.directory, &moved).unwrap();
    let mut current = original.clone();
    current.directory.clone_from(&moved);
    current.manifest.title = "Moved game".into();
    let disk = moved.join("disks/Disk 1.adf");
    let current_bytes = vec![0x42; ADF_BYTES];
    std::fs::write(&disk, &current_bytes).unwrap();
    write_game_manifest(&current);

    // Reselect the disk while Game still holds the old entry and the same game
    // ID in the browsed library points to another directory.
    if !cfg!(windows) {
        eject_first_game_disk(&mut h);
    }
    open_player_drive(&mut h, "DF0:");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.query_by_label("1 - Disk 1.adf").is_none() {
        h.step();
        assert!(
            std::time::Instant::now() < deadline,
            "Disk choice did not appear"
        );
    }
    h.get_by_label("1 - Disk 1.adf").click();
    common::wait_harness(&mut h, |app| {
        app.player.mounted[0].as_deref() == Some("disk-one")
    });
    assert_eq!(
        observe_drive(h.state_mut(), 0, Some(current_bytes.clone())),
        (true, Some(true))
    );
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .directory,
        original.directory
    );
    assert_eq!(h.state().player.native.saves[0].path, save);
    assert!(!save.exists());

    let generation = h.state().host.status.generation;
    h.get_by_label("Load state").click_accesskit();
    assert_eq!(
        collect_caption_commands(&mut h, |h| h.state().host.status.generation > generation),
        ["Moved game"]
    );
    assert!(h.state().file_error.is_none());
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .directory,
        moved
    );
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 1);
    assert_eq!(
        h.state().player.native.saves[0].path,
        moved.join("saves/slots").join(save.file_name().unwrap())
    );
    assert_eq!(
        observe_drive(h.state_mut(), 0, Some(current_bytes)),
        (true, Some(true))
    );
    assert!(!h.state().host.status.running);
    assert_eq!(disk_dma::read_sector(h.state_mut(), 0, 0), [0x42; 512]);

    assert_eq!(
        std::fs::read(&h.state().player.native.saves[0].path).unwrap(),
        saved_bytes
    );
}

#[test]
fn catalog_save_follows_a_retained_entry_without_an_active_game() {
    use egui_kittest::kittest::Queryable;

    const SAVED_D7: u32 = 0x1234_5678;

    let (root, library) = library();
    let original = &library.games[0];
    let mut app = game_app(&root);
    assert!(app.player.native.active_game.is_none());
    assert_eq!(
        app.player.native.library.games[0].directory,
        original.directory
    );
    let save = library_save::prepared_save(&original.manifest.id, rom(), SAVED_D7);
    let json = save.to_json().unwrap();
    let save_path = common::persist_save(original, &json).unwrap();

    let moved = root.join("Moved game");
    std::fs::rename(&original.directory, &moved).unwrap();
    let mut current = original.clone();
    current.directory.clone_from(&moved);
    current.manifest.title = "Moved game".into();
    write_game_manifest(&current);

    app.start_library_game(original.clone(), Some(save_path.clone()));
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.player.native.active_game.is_some() || app.file_error.is_some()
    });
    assert!(h.state().file_error.is_none(), "{:?}", h.state().file_error);
    let active = h.state().player.native.active_game.as_ref().unwrap();
    assert_eq!(active.directory, moved);
    assert_eq!(active.manifest.id, original.manifest.id);
    assert!(h.state().host.status.running);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    assert_eq!(common::read_cpu(h.state_mut()).d_long(7), SAVED_D7);
    let relocated_save = moved.join("saves").join(save_path.file_name().unwrap());
    assert_eq!(std::fs::read_to_string(relocated_save).unwrap(), json);
}

#[test]
fn watched_rename_relinks_the_active_game_disk_and_updates_the_caption() {
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    let original = &library.games[0];
    let mut app = game_app(&root);
    app.player.native.library = GameLibrary::default();
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.player.native.library.games.len() == 2);
    h.state_mut().player.catalog.configurations[0].launch.rom = "kick.rom".into();
    h.state_mut().start_library_game(original.clone(), None);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    let before = h.state().host.status;
    assert!(before.drives[0].inserted);
    assert!(before.drives[0].read_only);

    let moved = root.join("Moved game");
    if cfg!(windows) {
        eject_first_game_disk(&mut h);
    }
    std::fs::rename(&original.directory, &moved).unwrap();
    let mut current = original.clone();
    current.directory.clone_from(&moved);
    current.manifest.title = "Moved game".into();
    write_game_manifest(&current);

    assert_eq!(
        collect_caption_commands(&mut h, |h| h
            .state()
            .player
            .native
            .active_game
            .as_ref()
            .is_some_and(
                |game| game.directory == moved && game.manifest.title == "Moved game"
            )),
        ["Moved game"]
    );
    assert!(h.state().file_error.is_none(), "{:?}", h.state().file_error);
    assert_eq!(h.state().host.status.generation, before.generation);
    assert_eq!(h.state().host.status.cck, before.cck);
    if cfg!(windows) {
        assert!(h.state().player.mounted[0].is_none());
        open_player_drive(&mut h, "DF0:");
        h.get_by_label("1 - Disk 1.adf").click();
        common::wait_harness(&mut h, |app| app.player.mounted[0].is_some());
    }
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-one"));
    let disk = moved.join("disks/Disk 1.adf");
    assert_eq!(h.state().player.disks[0].file, Some(disk_file(disk)));

    // Enabling writes validates the mounted path and would fail at the old location.
    common::command(
        h.state_mut(),
        HostCommand::SetDiskReadOnly {
            drive: 0,
            read_only: false,
        },
    )
    .value
    .unwrap();
    assert!(!h.state().host.status.drives[0].read_only);
    // Allow time for cold spindle acceleration and the full-track read under coverage.
    let timeout = std::time::Duration::from_secs(30);
    assert_eq!(
        disk_dma::read_sector_with_timeout(h.state_mut(), 0, 0, timeout),
        [0x11; 512]
    );
}

#[test]
fn game_catalog_load_rejects_an_ambiguous_move_and_a_different_id_at_the_old_path() {
    use egui_kittest::kittest::Queryable;

    let (mut h, original, save) = game_with_save_browsing_another_library();
    let generation = h.state().host.status.generation;
    let root = original.directory.parent().unwrap();
    let moved = root.join("Moved game");
    if cfg!(windows) {
        eject_first_game_disk(&mut h);
    }
    std::fs::rename(&original.directory, &moved).unwrap();
    let moved_save = moved.join("saves/slots").join(save.file_name().unwrap());
    let saved_bytes = std::fs::read(&moved_save).unwrap();
    let disk = moved.join("disks/Disk 1.adf");
    let disk_bytes = std::fs::read(&disk).unwrap();
    if cfg!(windows) {
        open_player_drive(&mut h, "DF0:");
        h.get_by_label("1 - Disk 1.adf").click();
        common::wait_harness(&mut h, |app| app.player.mounted[0].is_some());
    }
    let before = common::snapshot(h.state_mut());
    let mut replacement = original.clone();
    replacement.directory = root.join("Duplicate");
    std::fs::create_dir(&replacement.directory).unwrap();
    write_game_manifest(&replacement);

    for reason in [
        "The game's current library entry is ambiguous",
        "The game's entry changed on disk",
    ] {
        h.get_by_label("Load state").click_accesskit();
        assert!(collect_caption_commands(&mut h, |h| h.state().file_error.is_some()).is_empty());
        assert_eq!(h.state().file_error.as_deref(), Some(reason));
        assert_eq!(h.state().host.status.generation, generation);
        assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-one"));
        let active = h.state().player.native.active_game.as_ref().unwrap();
        assert_eq!(active.directory, original.directory);
        assert_eq!(active.manifest, original.manifest);
        assert_eq!(common::snapshot(h.state_mut()), before);
        assert_eq!(
            observe_drive(h.state_mut(), 0, Some(disk_bytes.clone())),
            (true, Some(true))
        );
        assert_eq!(std::fs::read(&disk).unwrap(), disk_bytes);
        assert_eq!(std::fs::read(&moved_save).unwrap(), saved_bytes);

        if replacement.manifest.id == original.manifest.id {
            h.get_by_label("OK").click_accesskit();
            common::settle_harness(&mut h);
            std::fs::rename(&replacement.directory, &original.directory).unwrap();
            replacement.directory.clone_from(&original.directory);
            replacement.manifest.id = "different".into();
            write_game_manifest(&replacement);
        }
    }
}

fn observe_drive(
    app: &mut EmulatorApp,
    drive: usize,
    expected_adf: Option<Vec<u8>>,
) -> (bool, Option<bool>) {
    use exchange::commands::{HostObservation, HostValue};

    let video = app.player.active_configuration.as_ref().map_or_else(
        || MachineConfig::default().video,
        |configuration| configuration.launch.video,
    );
    let expected = expected_adf.map(|bytes| prepare_disk(&bytes, video, None).unwrap());
    let reply = common::idle_command(
        app,
        HostCommand::Observe(HostObservation::Drive { drive, expected }),
    );
    let Ok(HostValue::Drive {
        inserted,
        tracks_match,
    }) = reply.value
    else {
        panic!("Missing DF{drive} observation: {:?}", reply.value);
    };
    (inserted, tracks_match)
}

#[test]
fn library_launch_rejects_a_disconnected_startup_drive_and_unavailable_controller() {
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    let active = library.games[0].clone();
    let mut next = library.games[1].clone();
    next.manifest.mounted = [None, Some("disk-one".into()), None, None];
    write_game_manifest(&next);
    let mut app = game_app(&root);
    app.player.catalog.configurations[0].launch.drives = [true; 4];
    app.start_library_game(active, None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Library").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    h.get_by_label("two").click_accesskit();
    common::settle_harness(&mut h);
    let initial = common::snapshot(h.state_mut());
    let generation = h.state().host.status.generation;
    h.state_mut().player.catalog.configurations[0].launch.drives[1] = false;

    for expected in ["disconnected", "controller is unavailable"] {
        h.get_by_label("Start game").click_accesskit();
        common::wait_harness(&mut h, |app| app.file_error.is_some());
        assert!(
            h.state().file_error.as_deref().unwrap().contains(expected),
            "{:?}",
            h.state().file_error
        );
        assert_eq!(h.state().host.status.generation, generation);
        assert_eq!(common::snapshot(h.state_mut()), initial);
        assert!(!h.state().host.status.running);
        h.get_by_label("OK").click_accesskit();
        common::settle_harness(&mut h);

        let config = &mut h.state_mut().player.catalog.configurations[0];
        config.launch.drives[1] = true;
        config.controls.ports[1].source = gui::player_config::InputSource::Gamepad {
            identity: "missing".into(),
            mapping: "arrows".into(),
        };
    }

    h.state_mut().player.catalog.configurations[0]
        .controls
        .ports[1] = gui::player_config::NamedConfiguration::default()
        .controls
        .ports[1]
        .clone();
    h.get_by_label("Start game").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.running);
    assert_eq!(h.state().host.status.generation, generation + 1);
    let layout = [None, Some(("disk-one", "Disk 1.adf", 0x22)), None, None];
    assert_player_disk_layout(&mut h, layout);
}

fn game_app(root: &Path) -> EmulatorApp {
    let mut app = EmulatorApp::default();
    app.set_view_mode(ViewMode::ScreenOnly);
    app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
    app.player.native.library_root = Some(root.to_path_buf());
    app.player.native.library = GameLibrary::discover(root).unwrap();
    app
}

fn start_diagnostic_fixture(app: &mut EmulatorApp, disks: DiskLayout<'_>) {
    app.player.active_configuration = app.player.catalog.selected().cloned();
    app.player.active_mappings = app.player.catalog.mappings.clone();
    let configuration = app.player.active_configuration.as_ref().unwrap();
    let setup = MachineSetup {
        config: MachineConfig {
            preset: configuration.launch.preset,
            video: configuration.launch.video,
        },
        ports: configuration
            .controls
            .ports
            .each_ref()
            .map(|port| port.device),
        drives: configuration.launch.drives,
        rom: rom(),
        disks: [None, None, None, None],
    };
    let files = disks.map(|disk| {
        disk.map(|(id, _, fill)| {
            let path = app
                .player
                .native
                .library_root
                .as_ref()
                .unwrap()
                .join(format!("{id}.adf"));
            std::fs::write(&path, vec![fill; ADF_BYTES]).unwrap();
            disk_file(path)
        })
    });
    let mounted = disks.map(|disk| disk.map(|(id, _, _)| id.into()));
    let disk_names = disks.map(|disk| disk.map(|(_, label, _)| label.into()));
    let result = common::command(
        app,
        HostCommand::Launch {
            read_only: [true; 4],
            setup,
            association: SaveAssociation {
                game_id: None,
                mounted: mounted.clone(),
            },
            rom_name: Some("kick.rom".into()),
            disk_names,
            disk_files: files,
        },
    );
    result.value.unwrap();
    app.player.mounted = mounted;
    app.player.disks = disks
        .into_iter()
        .zip(files)
        .filter_map(|(disk, file)| {
            let (id, label, _) = disk?;
            Some(gui::player::SessionDisk {
                read_only: true,
                id: id.into(),
                label: label.into(),
                file,
                bytes: None,
            })
        })
        .collect();
    app.player.screen = PlayerScreen::Session;
}

fn select_library_with_current_profiles(
    h: &mut egui_kittest::Harness<'_, EmulatorApp>,
    root: &Path,
) {
    use egui_kittest::kittest::Queryable;

    let catalog = &h.state().player.catalog;
    std::fs::write(
        root.join("configurations.json"),
        serde_json::json!({
            "configurations": catalog.configurations,
            "mappings": catalog.mappings,
        })
        .to_string(),
    )
    .unwrap();
    h.get_by_label("Library").click_accesskit();
    common::settle_harness(h);
    common::select_library(h, root);
    h.get_by_label("Return to session").click_accesskit();
    common::settle_harness(h);
}

fn session_harness_builder() -> egui_kittest::HarnessBuilder<EmulatorApp> {
    egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 900.0))
}

fn session_harness(app: EmulatorApp) -> egui_kittest::Harness<'static, EmulatorApp> {
    session_harness_builder().build_ui_state(|ui, app| app.update_ui(ui), app)
}

fn caption_commands(output: &egui::FullOutput) -> impl Iterator<Item = &str> {
    output.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .iter()
        .filter_map(|command| match command {
            egui::ViewportCommand::Title(title) => Some(title.as_str()),
            _ => None,
        })
}

#[track_caller]
fn settle_caption(h: &mut egui_kittest::Harness<'_, EmulatorApp>, expected: &[&str]) {
    let commands = collect_caption_commands(h, |_| true);
    assert_eq!(commands, expected, "GUI error: {:?}", h.state().file_error);
}

#[track_caller]
fn collect_caption_commands(
    h: &mut egui_kittest::Harness<'_, EmulatorApp>,
    ready: impl Fn(&egui_kittest::Harness<'_, EmulatorApp>) -> bool,
) -> Vec<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut commands = Vec::new();
    let mut settled = false;
    loop {
        h.step();
        commands.extend(caption_commands(h.output()).map(str::to_owned));
        let app = h.state();
        let idle = app.host.is_idle() && !app.player.busy && ready(h);
        if idle && settled {
            break;
        }
        settled = idle;
        assert!(
            std::time::Instant::now() < deadline,
            "Caption did not settle. GUI error: {:?}",
            app.file_error
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    commands
}

#[test]
fn native_startup_requests_the_default_root_viewport_caption() {
    let context = egui::Context::default();
    let creation = eframe::CreationContext::_new_kittest(context.clone());
    let mut app = EmulatorApp::new(&creation);
    let output = common::settle(&mut app, &context);
    assert_eq!(
        caption_commands(&output).collect::<Vec<_>>(),
        ["Amiga 500 Developer Studio"]
    );
}

#[test]
fn caption_identifies_the_acknowledged_session_across_browse_rename_and_replacement() {
    use egui_kittest::kittest::Queryable;

    const FIRST: &str = "Arctic Trading Expedition";
    const RENAMED: &str = "Arctic Trading Expedition Deluxe";
    const SECOND: &str = "Workbench Tools Collection";
    const SECOND_EDIT: &str = "Workbench Tools Collection Updated";

    let (root, mut library) = library();
    for (game, title) in library.games.iter_mut().zip([FIRST, SECOND]) {
        game.manifest.title = title.into();
        std::fs::write(
            game.directory.join("game.json"),
            serde_json::to_vec(&game.manifest).unwrap(),
        )
        .unwrap();
    }
    let mut app = game_app(&root);
    app.player.native.library_root = None;
    let mut h = session_harness(app);
    common::settle_harness(&mut h);
    select_library_with_current_profiles(&mut h, &root);
    h.get_by_label("Library").click_accesskit();
    let commands = collect_caption_commands(&mut h, |h| {
        h.query_by_role_and_label(egui::accesskit::Role::Button, FIRST)
            .is_some()
    });
    assert!(
        commands.is_empty(),
        "Unexpected caption commands while opening the library: {commands:?}"
    );

    let choose_game = |h: &mut egui_kittest::Harness<'_, EmulatorApp>, name| {
        h.get_by_role_and_label(egui::accesskit::Role::Button, name)
            .click_accesskit();
        settle_caption(h, &[]);
    };
    let rename = |h: &mut egui_kittest::Harness<'_, EmulatorApp>, name, expected: &[&str]| {
        h.get_by_label("Edit game").click_accesskit();
        settle_caption(h, &[]);
        h.state_mut()
            .player
            .native
            .library_editor
            .as_mut()
            .unwrap()
            .name = name;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            h.step();
            let save = h.get_by_label("Save game");
            if !save.accesskit_node().is_disabled()
                && h.ctx.content_rect().contains_rect(save.rect())
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Save game did not become usable"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.get_by_label("Save game").click_accesskit();
        let commands = collect_caption_commands(h, |h| {
            let app = h.state();
            app.player.native.library_editor.is_none() || app.file_error.is_some()
        });
        assert!(
            h.state().file_error.is_none(),
            "Rename failed: {:?}",
            h.state().file_error
        );
        assert!(
            h.state().player.native.library_editor.is_none(),
            "The rename did not commit"
        );
        assert_eq!(commands, expected);
    };

    choose_game(&mut h, FIRST);
    h.get_by_label("Start game").click_accesskit();
    settle_caption(&mut h, &[FIRST]);
    assert!(h.state().host.status.running);
    h.get_by_label("Pause").click_accesskit();
    settle_caption(&mut h, &[]);
    assert!(!h.state().host.status.running);
    let first_generation = h.state().host.status.generation;
    let first_snapshot = common::snapshot(h.state_mut());

    h.get_by_label("Library").click_accesskit();
    settle_caption(&mut h, &[]);
    choose_game(&mut h, SECOND);
    h.get_by_label("Return to session").click_accesskit();
    settle_caption(&mut h, &[]);
    assert_eq!(h.state().host.status.generation, first_generation);
    assert_eq!(common::snapshot(h.state_mut()), first_snapshot);

    let first_snapshot = if cfg!(windows) {
        eject_first_game_disk(&mut h);
        assert_eq!(h.state().host.status.generation, first_generation);
        common::snapshot(h.state_mut())
    } else {
        first_snapshot
    };
    h.get_by_label("Library").click_accesskit();
    settle_caption(&mut h, &[]);
    rename(&mut h, SECOND_EDIT.into(), &[]);
    choose_game(&mut h, FIRST);
    rename(&mut h, RENAMED.into(), &[RENAMED]);

    h.get_by_label("Return to session").click_accesskit();
    settle_caption(&mut h, &[]);
    assert_eq!(h.state().host.status.generation, first_generation);
    assert!(!h.state().host.status.running);
    assert_eq!(common::snapshot(h.state_mut()), first_snapshot);
    h.get_by_label("Quick save").click_accesskit();
    assert!(
        collect_caption_commands(&mut h, |h| h.state().player.native.saves.len() == 1).is_empty()
    );
    assert_eq!(h.state().player.native.saves.len(), 1);
    let save_path = &h.state().player.native.saves[0].path;
    let saved = TestSave::from_json(&std::fs::read_to_string(save_path).unwrap()).unwrap();
    assert_eq!(saved.header.association.game_id.as_deref(), Some("one"));
    let sources = TestMediaSources {
        rom: Some(SourceImage {
            name: None,
            bytes: std::fs::read(root.join("kick.rom")).unwrap(),
        }),
        disks: [
            Some(
                prepare_disk(
                    &std::fs::read(root.join(RENAMED).join("disks/Disk 1.adf")).unwrap(),
                    MachineConfig::default().video,
                    None,
                )
                .unwrap(),
            ),
            None,
            None,
            None,
        ],
    };
    assert_eq!(saved.restore(sources).unwrap(), first_snapshot);

    h.get_by_label("Library").click_accesskit();
    settle_caption(&mut h, &[]);
    choose_game(&mut h, SECOND_EDIT);

    let disk = root.join(SECOND_EDIT).join("disks/Disk 1.adf");
    std::fs::write(&disk, [0; 1]).unwrap();
    h.get_by_label("Start game").click_accesskit();
    settle_caption(&mut h, &[]);
    assert_eq!(
        h.state().file_error.as_deref(),
        Some("Startup disk Disk 1.adf for DF0 is unavailable: Unsupported ADF length: 1 bytes")
    );
    assert_eq!(h.state().host.status.generation, first_generation);
    assert_eq!(common::snapshot(h.state_mut()), first_snapshot);
    h.get_by_label("OK").click_accesskit();
    settle_caption(&mut h, &[]);

    std::fs::write(&disk, vec![0x22; ADF_BYTES]).unwrap();
    // Observe the submitted command before another pass can consume the reply.
    let passes = h.ctx.options(|options| options.max_passes);
    h.ctx
        .options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    h.get_by_label("Start game").click_accesskit();
    h.step();
    h.ctx.options_mut(|options| options.max_passes = passes);
    assert!(h.state().player.busy);
    assert_eq!(h.state().host.status.generation, first_generation);
    assert!(h.query_by_label("Replace current session?").is_none());
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .manifest
            .title,
        RENAMED
    );
    assert!(caption_commands(h.output()).next().is_none());
    settle_caption(&mut h, &[SECOND_EDIT]);
    assert_eq!(h.state().host.status.generation, first_generation + 1);
    assert!(h.state().host.status.running);
    h.get_by_label("Pause").click_accesskit();
    settle_caption(&mut h, &[]);
    assert_eq!(
        observe_drive(h.state_mut(), 0, Some(vec![0x22; ADF_BYTES])),
        (true, Some(true))
    );

    h.get_by_label("Library").click_accesskit();
    settle_caption(&mut h, &[]);
    choose_game(&mut h, RENAMED);
    assert!(
        collect_caption_commands(&mut h, |h| h.state().player.native.selected_saves.len()
            == 1)
        .is_empty()
    );
    h.get_by_label("Load state").click_accesskit();
    settle_caption(&mut h, &[RENAMED]);
    assert!(h.query_by_label("Replace session").is_none());
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .manifest
            .id,
        "one"
    );

    const THIRD: &str = "Managed replacement";
    let mut replacement_rom = rom();
    replacement_rom[0x200] = 0x95;
    let rom_path = root.join("replacement.rom");
    std::fs::write(&rom_path, replacement_rom).unwrap();
    let mut replacement = game_without_disk(&root, THIRD);
    std::fs::create_dir(replacement.directory.join("disks")).unwrap();
    let managed = add_library_disk(&mut replacement, "replacement", "Replacement.adf", 0x22);
    replacement.manifest.mounted[0] = Some("replacement".into());
    write_game_manifest(&replacement);

    common::open_configurations(&mut h);
    h.state_mut().import_kickstart(&rom_path).unwrap();
    common::choose_profile_kickstart(&mut h, "replacement.rom");
    h.get_by_label("Save").click_accesskit();
    settle_caption(&mut h, &[]);
    common::wait_harness(&mut h, |app| {
        app.player
            .native
            .library
            .games
            .iter()
            .any(|game| game.manifest.title == THIRD)
    });
    choose_game(&mut h, THIRD);
    let generation = h.state().host.status.generation;
    h.get_by_label("Start game").click_accesskit();
    settle_caption(&mut h, &[THIRD]);
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert!(h.state().host.status.running);
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .manifest
            .id,
        replacement.manifest.id
    );
    assert_eq!(h.state().player.screen, PlayerScreen::Session);
    h.get_by_label("Pause").click_accesskit();
    settle_caption(&mut h, &[]);
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x95]);
    assert_eq!(std::fs::read(&managed).unwrap(), vec![0x22; ADF_BYTES]);
    assert_eq!(
        observe_drive(h.state_mut(), 0, Some(vec![0x22; ADF_BYTES])),
        (true, Some(true))
    );
}

fn press_frontend_shortcut(h: &egui_kittest::Harness<'_, EmulatorApp>, key: &str) {
    let generation = h.state().host.status.generation;
    for pressed in [true, false] {
        assert!(gui::keyboard_input::receive_key(
            &h.ctx,
            common::keyboard::key(key, pressed),
            Some(generation),
        ));
    }
}

fn add_library_disk(game: &mut LibraryGame, id: &str, label: &str, fill: u8) -> PathBuf {
    let source = game.directory.join("disks").join(label);
    std::fs::write(&source, vec![fill; ADF_BYTES]).unwrap();
    game.manifest.disks.push(GameDisk {
        allow_writing: false,
        id: id.into(),
        filename: label.into(),
    });
    source
}

#[test]
fn side_panel_stretches_short_long_and_empty_disk_selectors_equally() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let (root, mut library) = library();
    let game = &mut library.games[0];
    let long = "The very long name of the alternate first disk from the Amiga collection.adf";
    add_library_disk(game, "long-disk", long, 0x41);
    game.manifest.mounted = [
        Some("long-disk".into()),
        Some("disk-one".into()),
        None,
        None,
    ];
    write_game_manifest(game);
    let mut app = game_app(&root);
    app.player.catalog.configurations[0].launch.drives = [true, true, true, false];
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::settle_harness(&mut h);
    h.get_by_label("Pause").click_accesskit();
    common::settle_harness(&mut h);
    let before = common::snapshot(h.state_mut());

    let selectors = |h: &egui_kittest::Harness<'_, EmulatorApp>| {
        let controls = ["DF0:", "DF1:", "DF2:"].map(|drive| player_drive_dropdown(h, drive).rect());
        let first = controls[0];
        for rect in controls {
            assert!((rect.left() - first.left()).abs() <= 1.0);
            assert!((rect.right() - first.right()).abs() <= 1.0);
            assert!(h.ctx.content_rect().contains_rect(rect));
        }
        assert!((h.get_by_label("Disconnected").rect().left() - first.left()).abs() <= 1.0);
        assert_player_drive_text(h, "DF2:", "Empty");
        first.width()
    };
    let before_width = selectors(&h);
    let edge = h.get_by_role(Role::Splitter).rect().center();
    let target = edge - egui::vec2(175.0, 0.0);
    h.hover_at(edge);
    h.step();
    h.drag_at(edge);
    h.step();
    h.hover_at(target);
    h.step();
    h.drop_at(target);
    common::settle_harness(&mut h);
    assert!(selectors(&h) >= before_width + 160.0);
    h.ctx
        .global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    player_drive_dropdown(&h, "DF0:").hover();
    common::settle_harness(&mut h);
    h.get_by_label(long);
    assert_eq!(common::snapshot(h.state_mut()), before);
}

fn game_without_disk(root: &Path, title: &str) -> LibraryGame {
    let mut draft = gui::library_edit::GameDraft::new("standard".into());
    draft.name = title.into();
    draft.save(root, [true, false, false, false]).unwrap().game
}

#[test]
fn start_game_cold_boot_ignores_a_corrupt_legacy_snapshot() {
    use egui_kittest::kittest::Queryable;

    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("kick.rom"), rom()).unwrap();
    let game = game_without_disk(root.path(), "Legacy game");
    let legacy = game.directory.join("initial.json");
    std::fs::write(&legacy, b"invalid initial state").unwrap();
    let mut manifest = serde_json::to_value(&game.manifest).unwrap();
    manifest["initial_state"] = "initial.json".into();
    std::fs::write(
        game.directory.join("game.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let mut app = game_app(root.path());
    app.navigate_player(PlayerScreen::Library);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.player.native.library.games.len() == 1);
    h.get_by_label("Legacy game").click_accesskit();
    common::settle_harness(&mut h);
    let generation = h.state().host.status.generation;
    h.get_by_label("Start game").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.running);
    assert_eq!(h.state().player.screen, PlayerScreen::Session);
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .manifest
            .id,
        game.manifest.id
    );
    assert!(h.state().file_error.is_none());
    assert_eq!(std::fs::read(&legacy).unwrap(), b"invalid initial state");
}

#[test]
fn player_reset_runs_after_running_paused_and_loaded_sessions() {
    use egui_kittest::kittest::Queryable;
    use exchange::commands::{HostObservation, HostValue};

    // Slow RAM remains visible when Reset enables the Kickstart overlay.
    const SLOW_RAM_ADDRESS: u32 = 0xc0_0000;
    const RAM_SENTINEL: u16 = 0xa55a;

    let read_slow_ram = |app: &mut EmulatorApp| {
        let reply = common::idle_command(
            app,
            HostCommand::Observe(HostObservation::Execution {
                data_register: 0,
                word_address: Some(SLOW_RAM_ADDRESS),
            }),
        );
        let Ok(HostValue::Execution { memory_word, .. }) = reply.value else {
            panic!("Missing Slow RAM observation: {:?}", reply.value);
        };
        memory_word
    };

    let (root, library) = library();
    let game = &library.games[0];
    let mut observations = Vec::new();
    let diagnostic_disks = [
        None,
        Some(("disk-two", "Disk 2.adf", 0x22)),
        None,
        Some(("disk-three", "Disk 3.adf", 0x33)),
    ];
    let assert_diagnostic_media = |h: &mut egui_kittest::Harness<'_, EmulatorApp>| {
        assert_player_disk_labels(h, diagnostic_disks);
        for (drive, disk) in diagnostic_disks.into_iter().enumerate() {
            assert_eq!(
                observe_drive(
                    h.state_mut(),
                    drive,
                    disk.map(|(_, _, fill)| vec![fill; ADF_BYTES])
                ),
                (disk.is_some(), disk.map(|_| true)),
                "Diagnostic Reset must preserve the full tracks or empty state of DF{drive}"
            );
        }
    };
    for library_game in [true, false] {
        let mut app = game_app(&root);
        app.player.catalog.configurations[0].launch.preset = A500Preset::Standard1Mb;
        if library_game {
            app.start_library_game(game.clone(), None);
        } else {
            app.player.catalog.configurations[0].launch.drives = [true; 4];
            let mut disks = diagnostic_disks;
            disks[0] = Some(("disk-one", "Disk 1.adf", 0x11));
            start_diagnostic_fixture(&mut app, disks);
        }
        let mut h = session_harness(app);
        common::wait_harness(&mut h, |app| app.host.status.running);
        let progress = common::snapshot_json(h.state_mut());
        if !library_game {
            h.get_by_label("Quick save").click_accesskit();
            common::wait_harness(&mut h, |app| app.host.status.has_quicksave);
        }
        for (paused, loaded) in [(false, false), (true, false), (false, true), (true, true)] {
            if loaded {
                let generation = h.state().host.status.generation;
                if library_game {
                    let save = common::persist_quicksave(game, &progress).unwrap();
                    h.state_mut().start_library_game(game.clone(), Some(save));
                } else {
                    h.get_by_label("Quick load").click_accesskit();
                }
                common::wait_harness(&mut h, |app| app.host.status.generation > generation);
                assert!(h.state().host.status.drives[0].inserted);
                assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-one"));
            }
            if !h.state().host.status.running {
                h.get_by_label("Resume").click_accesskit();
                common::wait_harness(&mut h, |app| app.host.status.running);
            }
            if h.state().player.mounted[0].is_some() {
                open_player_drive(&mut h, "DF0:");
                h.get_by_label("Eject / Empty").click();
                common::settle_harness(&mut h);
            }
            if paused {
                h.get_by_label("Pause").click_accesskit();
                common::wait_harness(&mut h, |app| !app.host.status.running);
            }
            h.get_by_label(if paused { "Resume" } else { "Pause" });
            let before = h.state().host.status;
            assert_eq!(before.running, !paused);
            assert!(!before.drives[0].inserted);
            let diagnostic_disk = (!library_game).then(|| "disk-two".into());
            let third_diagnostic_disk = (!library_game).then(|| "disk-three".into());
            assert_eq!(
                h.state().player.mounted,
                [None, diagnostic_disk, None, third_diagnostic_disk]
            );
            if !library_game {
                assert_diagnostic_media(&mut h);
            }
            if paused {
                common::edit_fixture(
                    h.state_mut(),
                    HostCommand::Studio(StudioCommand::WriteMemory {
                        address: SLOW_RAM_ADDRESS,
                        bytes: RAM_SENTINEL.to_be_bytes().to_vec(),
                        restart_instruction: false,
                    }),
                )
                .value
                .unwrap();
                assert_eq!(
                    read_slow_ram(h.state_mut()),
                    Some(RAM_SENTINEL),
                    "Slow RAM must contain the test word before Player Reset"
                );
            }
            h.get_by_label("Reset").click_accesskit();
            common::wait_harness(&mut h, |app| app.host.status.generation > before.generation);
            let reset = h.state().host.status;
            if paused {
                assert_eq!(
                    read_slow_ram(h.state_mut()),
                    Some(0),
                    "Player Reset must clear Slow RAM (library game {library_game}, loaded {loaded})"
                );
            }
            if reset.running {
                common::wait_harness(&mut h, |app| {
                    app.host.status.generation == reset.generation
                        && app.host.status.cck > reset.cck
                });
            } else {
                std::thread::sleep(std::time::Duration::from_millis(100));
                common::settle_harness(&mut h);
            }
            let status = h.state().host.status;
            let associations = &h.state().player.mounted;
            let pause_visible = h.query_by_label("Pause").is_some();
            let inserted = status.drives.map(|drive| drive.inserted);
            observations.push((
                library_game,
                paused,
                loaded,
                before.cck,
                reset.running,
                reset.cck,
                status.cck,
                inserted,
                associations.clone(),
                pause_visible,
            ));
            if !library_game {
                assert_diagnostic_media(&mut h);
            }
        }
    }
    eprintln!("Reset observations (game, paused, loaded, prior CCK, running after Reset, Reset CCK, later CCK, inserted, IDs, Pause visible): {observations:#?}");
    for (library_game, _, _, _, running, reset_cck, later_cck, inserted, ids, pause_visible) in
        observations
    {
        assert!(
            running && pause_visible && later_cck > reset_cck,
            "Reset must run and advance without Resume"
        );
        assert_eq!(
            inserted,
            [library_game, !library_game, false, !library_game]
        );
        assert_eq!(
            ids,
            [
                library_game.then(|| "disk-one".into()),
                (!library_game).then(|| "disk-two".into()),
                None,
                (!library_game).then(|| "disk-three".into()),
            ]
        );
    }
}

#[test]
fn unavailable_invalid_or_disconnected_startup_disk_rejects_player_reset_without_changes() {
    use egui_kittest::kittest::{by, Queryable};
    let (root, library) = library();
    let mut game = library.games[0].clone();
    let source = add_library_disk(&mut game, "disk-two", "Disk 2.adf", 0x22);
    add_library_disk(&mut game, "disk-three", "Disk 3.adf", 0x44);
    write_game_manifest(&game);
    let mut app = game_app(&root);
    app.player.catalog.configurations[0].launch.drives = [true, true, true, false];
    app.start_library_game(game.clone(), None);
    let progress = common::snapshot_json(&mut app);
    let save = common::persist_save(&game, &progress).unwrap();
    drop(app);
    std::fs::remove_file(&source).unwrap();

    let invalid_adf = b"readable but invalid ADF";
    for (drive, earlier_disk, invalid, expected_error) in [
        (2, "disk-one", false, "unavailable"),
        (3, "disk-one", false, "disconnected"),
        // DF1 requires a valid, previously unused ADF before preparing the invalid DF2.
        (2, "disk-three", true, "Unsupported ADF length"),
    ] {
        if invalid {
            std::fs::write(&source, invalid_adf).unwrap();
        }
        game.manifest.mounted = [None, Some(earlier_disk.into()), None, None];
        game.manifest.mounted[drive] = Some("disk-two".into());
        write_game_manifest(&game);
        let mut app = game_app(&root);
        app.player.catalog.configurations[0].launch.drives = [true, true, true, false];
        app.start_library_game(game.clone(), Some(save.clone()));
        let mut h = session_harness(app);
        common::wait_harness(&mut h, |app| app.host.status.running);
        let startup_disk = &h.state().player.disks[1];
        assert_eq!(startup_disk.id, "disk-two");
        assert_eq!(startup_disk.file, Some(disk_file(source.clone())));
        if invalid {
            assert_eq!(std::fs::read(&source).unwrap(), invalid_adf);
        } else {
            assert!(!source.try_exists().unwrap());
        }
        let mounted = [Some("disk-one".into()), None, None, None];
        let before = common::snapshot(h.state_mut());
        assert!(before.drive(0).inserted());
        assert!(!before.drive(3).connected());
        for running in [true, false] {
            if !running {
                h.get_by_label("Pause").click_accesskit();
                common::wait_harness(&mut h, |app| !app.host.status.running);
            }
            let prior = h.state().host.status;
            assert_eq!(prior.running, running);
            assert_player_drive_text(&h, "DF0:", "Disk 1.adf");
            h.get_by_label("Reset").click_accesskit();
            common::wait_harness(&mut h, |app| app.file_error.is_some());
            let error = h.state().file_error.as_deref().unwrap();
            assert!(error.contains(expected_error), "{error}");
            assert!(error.contains(&format!("DF{drive}")), "{error}");
            assert!(error.contains("Disk 2.adf"), "{error}");
            h.get(
                by().role(egui::accesskit::Role::Label)
                    .value(error)
                    .predicate(|node| !node.is_hidden()),
            );
            h.get_by_label(if running { "Pause" } else { "Resume" });
            let rejected = h.state().host.status;
            assert_eq!(rejected.running, running);
            assert_eq!(rejected.generation, prior.generation);
            assert_eq!(rejected.drive_reset_sequence, prior.drive_reset_sequence);
            assert_eq!(rejected.drives, prior.drives);
            assert_eq!(h.state().player.mounted, mounted);
            if running {
                assert!(rejected.cck >= prior.cck);
            } else {
                assert_eq!(rejected.cck, prior.cck);
            }
            h.get_by_label("OK").click_accesskit();
            common::settle_harness(&mut h);
            assert_player_drive_text(&h, "DF0:", "Disk 1.adf");
            let snapshot = common::observe_save(h.state_mut());
            assert_eq!(snapshot.header.association.mounted, mounted);
            assert!(snapshot.state.same_drives(&before));
        }
    }
}

#[test]
fn normal_boot_with_a_missing_or_invalid_required_adf_keeps_the_current_machine() {
    use egui_kittest::kittest::{by, Queryable};

    let (root, library) = library();
    let mut next = library.games[1].clone();
    let required = add_library_disk(&mut next, "required", "Required disk.adf", 0x33);
    next.manifest.mounted[2] = Some("required".into());
    write_game_manifest(&next);
    std::fs::remove_file(&required).unwrap();

    let mut app = game_app(&root);
    app.player.catalog.configurations[0].launch.drives = [true; 4];
    app.start_library_game(library.games[0].clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    let layout = [Some(("disk-one", "Disk 1.adf", 0x11)), None, None, None];
    let before = assert_player_disk_layout(&mut h, layout);
    let prior = h.state().host.status;

    for (bytes, expected_error) in [
        (None, "unavailable"),
        (
            Some(b"readable but invalid ADF".as_slice()),
            "Unsupported ADF length: 24 bytes",
        ),
    ] {
        if let Some(bytes) = bytes {
            std::fs::write(&required, bytes).unwrap();
        }
        h.state_mut().start_library_game(next.clone(), None);
        common::wait_harness(&mut h, |app| app.file_error.is_some());
        let error = h.state().file_error.as_deref().unwrap();
        assert!(error.contains("Required disk.adf for DF2"), "{error}");
        assert!(error.contains(expected_error), "{error}");
        h.get(
            by().role(egui::accesskit::Role::Label)
                .value(error)
                .predicate(|node| !node.is_hidden()),
        );
        assert_eq!(h.state().host.status.generation, prior.generation);
        assert_eq!(
            h.state().host.status.drive_reset_sequence,
            prior.drive_reset_sequence
        );
        assert!(!h.state().host.status.running);
        assert_eq!(
            h.state()
                .player
                .native
                .active_game
                .as_ref()
                .unwrap()
                .manifest
                .id,
            library.games[0].manifest.id
        );
        h.get_by_label("OK").click_accesskit();
        common::settle_harness(&mut h);
        h.get_by_label("Resume");
        let after = assert_player_disk_layout(&mut h, layout);
        assert_eq!(after.header.association, before.header.association);
        assert_eq!(after.state, before.state);
    }
}

#[test]
fn library_quick_load_restores_the_slot_and_resumes_after_navigation_pause() {
    use egui_kittest::kittest::Queryable;

    const SAVED_D7: u32 = 0x1234_5678;
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("kick.rom"), rom()).unwrap();
    let game = game_without_disk(root.path(), "Quick Load game");
    let mut quick = library_save::prepared_save(&game.manifest.id, rom(), SAVED_D7);
    quick.header.timestamp = 10;
    common::persist_quicksave(&game, &quick.to_json().unwrap()).unwrap();
    let mut ordinary = library_save::prepared_save(&game.manifest.id, rom(), 0x1111_2222);
    ordinary.header.timestamp = 20;
    common::persist_save(&game, &ordinary.to_json().unwrap()).unwrap();

    let mut app = game_app(root.path());
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Library").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    h.get_by_label("Return to session").click_accesskit();
    common::settle_harness(&mut h);
    assert!(!h.state().host.status.running);
    assert_eq!(common::read_cpu(h.state_mut()).d_long(7), 0);
    let generation = h.state().host.status.generation;

    h.get_by_label("Quick load").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.host.status.running
            && app.host.status.generation > generation
            && app.host.status.cck > quick.cck()
    });
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert_eq!(h.state().player.screen, PlayerScreen::Session);
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .manifest
            .id,
        game.manifest.id
    );
    assert!(h.state().file_error.is_none());
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    assert_eq!(common::read_cpu(h.state_mut()).d_long(7), SAVED_D7);
}

#[test]
fn library_quick_save_replaces_the_slot_and_quick_load_restores_it_after_swapping_disks() {
    use egui_kittest::kittest::Queryable;

    let (root, mut library) = library();
    let game = &mut library.games[0];
    let first_disk = game.directory.join("disks/Disk 1.adf");
    let second_disk = add_library_disk(game, "disk-two", "Disk 2.adf", 0x22);
    write_game_manifest(game);

    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);

    h.get_by_label("Save").click_accesskit();
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 1);
    let old = h.state().player.native.saves[0].path.clone();
    let old_bytes = std::fs::read(&old).unwrap();
    let saves = old.parent().unwrap();
    let legacy = saves.join("quicksave.txt");
    std::fs::write(&legacy, old.file_name().unwrap().to_str().unwrap()).unwrap();

    let first_save = {
        h.get_by_label("Quick save").click_accesskit();
        common::wait_harness(&mut h, |app| app.player.native.saves.len() == 2);
        let save = &h.state().player.native.saves[0];
        assert!(save.quicksave());
        save.path.clone()
    };
    let first_bytes = std::fs::read(&first_save).unwrap();
    let first_state = TestSave::from_bytes(&first_bytes).unwrap();
    assert_eq!(first_state.cpu().d_long(7), 0);
    assert_eq!(
        first_state.header.association.game_id.as_deref(),
        Some("one")
    );
    assert_eq!(
        first_state.header.association.mounted,
        [Some("disk-one".into()), None, None, None]
    );

    open_player_drive(&mut h, "DF0:");
    h.get_by_label("2 - Disk 2.adf").click();
    common::settle_harness(&mut h);
    assert_eq!(
        observe_drive(h.state_mut(), 0, Some(vec![0x22; ADF_BYTES])),
        (true, Some(true))
    );
    const NEW_D7: u32 = 0x1234_5678;
    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::SetRegister {
            register: exchange::commands::EditRegister::D(7),
            value: NEW_D7,
        }),
    );
    h.get_by_label("Quick save").click_accesskit();
    common::settle_harness(&mut h);
    let entries = &h.state().player.native.saves;
    let designated = entries.iter().find(|entry| entry.quicksave()).unwrap();
    assert_eq!(designated.path, first_save);
    assert_eq!(entries.iter().filter(|entry| entry.quicksave()).count(), 1);
    assert_eq!(std::fs::read(&old).unwrap(), old_bytes);
    assert_eq!(
        std::fs::read_to_string(&legacy).unwrap(),
        old.file_name().unwrap().to_str().unwrap()
    );
    let second_state = TestSave::from_bytes(&std::fs::read(&designated.path).unwrap()).unwrap();
    assert_eq!(second_state.cpu().d_long(7), NEW_D7);
    assert_eq!(
        second_state.header.association.game_id.as_deref(),
        Some("one")
    );
    assert_eq!(
        second_state.header.association.mounted,
        [Some("disk-two".into()), None, None, None]
    );
    assert!(second_state
        .inserted_disks()
        .into_iter()
        .skip(1)
        .all(|inserted| !inserted));
    assert!(!second_state.header.screenshot_png.is_empty());
    let committed = std::fs::read(&first_save).unwrap();
    assert_ne!(committed, first_bytes);

    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(saves.join(".progress.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::SetRegister {
            register: exchange::commands::EditRegister::D(7),
            value: 0xfedc_ba98,
        }),
    );
    h.get_by_label("Quick save").click_accesskit();
    common::settle_harness(&mut h);
    assert!(h.query_by_label("Storage errors").is_some());
    assert!(h
        .query_by_label_contains("Another operation is writing this game's progress")
        .is_some());
    assert_eq!(std::fs::read(&first_save).unwrap(), committed);
    drop(lock);

    let generation = h.state().host.status.generation;
    h.get_by_label("Quick load").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.generation > generation);
    assert!(!h.state().host.status.running);
    assert_eq!(common::read_cpu(h.state_mut()).d_long(7), NEW_D7);
    assert_eq!(h.state().player.native.saves.len(), 2);
    assert_eq!(std::fs::read(first_disk).unwrap(), vec![0x11; ADF_BYTES]);
    assert_eq!(std::fs::read(second_disk).unwrap(), vec![0x22; ADF_BYTES]);
}

#[test]
fn library_quicksave_keeps_the_capture_and_restores_current_media() {
    quicksave_restores_studio_edits(true, exchange::commands::EditRegister::D(7), |cpu| {
        cpu.d_long(7)
    });
}

#[test]
fn diagnostic_quicksave_restores_register_edit_committed_by_game_view_accesskit() {
    quicksave_restores_studio_edits(false, exchange::commands::EditRegister::A(6), |cpu| {
        cpu.a_long(6)
    });
}

fn quicksave_restores_studio_edits(
    library: bool,
    register: exchange::commands::EditRegister,
    read_register: impl Fn(&CpuInspection) -> u32,
) {
    use egui_kittest::kittest::Queryable;

    const INITIAL_REGISTER: u32 = 0x1234_5678;
    const SAVED_REGISTER: u32 = 0x89ab_cdef;
    const LATER_REGISTER: u32 = 0x7654_3210;
    const RAM: u32 = 0xc00000;
    const SAVED_BYTE: u8 = 0xbe;
    const LATER_BYTE: u8 = 0x42;
    const LATER_PROGRAM: u32 = 0xc02000;
    let root = tempfile::tempdir().unwrap();
    let mut firmware = rom();
    // Set COLOR00, then loop without touching the register and RAM restored by Quick load.
    firmware[0x100..0x10a]
        .copy_from_slice(&[0x33, 0xfc, 0x01, 0xa3, 0x00, 0xdf, 0xf1, 0x80, 0x60, 0xfe]);
    std::fs::write(root.path().join("kick.rom"), &firmware).unwrap();
    let game = library.then(|| {
        let mut game = game_without_disk(root.path(), "Register persistence");
        std::fs::create_dir(game.directory.join("disks")).unwrap();
        add_library_disk(&mut game, "disk-one", "Disk 1.adf", 0x11);
        add_library_disk(&mut game, "disk-two", "Disk 2.adf", 0x22);
        game.manifest.mounted[0] = Some("disk-one".into());
        write_game_manifest(&game);
        game
    });
    let mut app = game_app(root.path());
    if let Some(game) = &game {
        app.start_library_game(game.clone(), None);
    } else {
        start_diagnostic_fixture(&mut app, [None; 4]);
    }
    // Fixture commands can draw outside the harness. Consume its uploads as
    // they arrive so those draws cannot overlap two pending Studio images.
    let quicksave_harness = |app| {
        session_harness_builder()
            .renderer(common::ScreenCaptureRenderer::new([720, 568]))
            .build_ui_state(|ui, app| app.update_ui(ui), app)
    };
    let mut h = quicksave_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    let tap_f12 = |h: &mut egui_kittest::Harness<'_, EmulatorApp>| {
        let generation = h.state().host.status.generation;
        for pressed in [true, false] {
            assert!(gui::keyboard_input::receive_key(
                &h.ctx,
                common::keyboard::key("F12", pressed),
                Some(generation)
            ));
        }
        common::settle_harness(h);
    };
    tap_f12(&mut h);
    assert_eq!(h.state().host.status.view, ViewMode::Developer);
    if library {
        disk_dma::pause_during_sector_read(h.state_mut(), 0);
    }

    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: RAM,
            bytes: vec![SAVED_BYTE],
            restart_instruction: false,
        }),
    );
    assert_eq!(common::read_memory(h.state_mut(), RAM, 1), [SAVED_BYTE]);

    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::SetRegister {
            register,
            value: INITIAL_REGISTER,
        }),
    );
    common::settle_harness(&mut h);
    h.get_by_label_contains("12345678").click();
    common::settle_harness(&mut h);
    let editor = h.ctx.memory(|memory| memory.focused()).unwrap();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("89ABCDEF".into()));
    common::settle_harness(&mut h);
    assert_eq!(
        h.state().studio.active_reg_edit,
        Some((register, "89ABCDEF".into()))
    );
    assert_eq!(
        read_register(&common::read_cpu(h.state_mut())),
        INITIAL_REGISTER
    );

    assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(editor));
    h.get_by_label("🎮 Game View").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(h.state().host.status.view, ViewMode::ScreenOnly);
    assert!(!h.state().host.status.running);
    assert_eq!(
        read_register(&common::read_cpu(h.state_mut())),
        SAVED_REGISTER,
        "The click must apply the draft before switching away from Studio"
    );
    assert!(h.state().studio.active_reg_edit.is_none());

    let captured = library.then(|| common::snapshot(h.state_mut()));
    h.get_by_label("Quick save").click_accesskit();
    common::wait_harness(&mut h, |app| {
        !app.player.busy
            && (app.host.status.has_quicksave
                || app
                    .player
                    .native
                    .saves
                    .iter()
                    .any(|entry| entry.quicksave()))
    });
    let saved = if let (Some(game), Some(captured)) = (&game, &captured) {
        assert!(captured.disk_dma().active);
        assert!(captured.disk_dma().pointer > u32::from(disk_dma::BUFFER_ADDRESS));
        let catalog = gui::game_library::saves(game).unwrap();
        let quicksave = catalog
            .entries
            .iter()
            .find(|entry| entry.quicksave())
            .unwrap();
        let bytes = std::fs::read(&quicksave.path).unwrap();
        let save = TestSave::from_bytes(&bytes).unwrap();
        assert_eq!(read_register(&save.cpu()), SAVED_REGISTER);
        assert_eq!(save.cck(), captured.cck());
        assert!(save.rom_matches(&firmware));
        assert_eq!(
            save.header.association.game_id.as_deref(),
            Some(game.manifest.id.as_str())
        );
        assert_eq!(
            save.header.association.mounted,
            [Some("disk-one".into()), None, None, None]
        );
        assert_eq!(save.header.read_only, [true; 4]);
        assert_eq!(save.inserted_disks(), [true, false, false, false]);
        let frame = captured.picture();
        let preview = image::load_from_memory_with_format(
            &save.header.screenshot_png,
            image::ImageFormat::Png,
        )
        .unwrap()
        .into_rgba8();
        assert_eq!(preview.dimensions(), (frame.width, frame.height));
        assert!(preview.pixels().any(|pixel| pixel.0[..3] != [0; 3]));
        let frame_pixels = &frame.pixels;
        for (x, y, pixel) in preview.enumerate_pixels() {
            let argb = frame_pixels[y as usize * frame.stride + x as usize];
            assert_eq!(
                pixel.0,
                argb.rotate_left(8).to_be_bytes(),
                "pixel ({x}, {y})"
            );
        }
        let sources = TestMediaSources {
            rom: Some(SourceImage {
                name: Some("kick.rom".into()),
                bytes: firmware,
            }),
            disks: [
                Some(
                    prepare_disk(
                        &vec![0x11; ADF_BYTES],
                        MachineConfig::default().video,
                        Some("Disk 1.adf".into()),
                    )
                    .unwrap(),
                ),
                None,
                None,
                None,
            ],
        };
        assert!(
            save.restore(sources).unwrap() == *captured,
            "The saved document must restore the capture-time machine with unchanged sources"
        );
        open_player_drive(&mut h, "DF0:");
        h.get_by_label("2 - Disk 2.adf").click();
        common::wait_harness(&mut h, |app| {
            app.player.mounted[0].as_deref() == Some("disk-two")
        });
        assert_eq!(
            observe_drive(h.state_mut(), 0, Some(vec![0x22; ADF_BYTES])),
            (true, Some(true))
        );
        std::fs::write(
            game.directory.join("disks/Disk 1.adf"),
            vec![0x44; ADF_BYTES],
        )
        .unwrap();
        tap_f12(&mut h);
        common::edit_fixture(
            h.state_mut(),
            HostCommand::Studio(StudioCommand::WriteMemory {
                address: LATER_PROGRAM,
                bytes: vec![
                    0x33, 0xfc, 0x0e, 0x42, 0x00, 0xdf, 0xf1, 0x80, // MOVE.W #$E42,COLOR00
                    0x33, 0xfc, 0x00, 0x00, 0x00, 0xdf, 0xf0, 0x24, // MOVE.W #0,DSKLEN
                    0x60, 0xfe, // BRA.S to itself
                ],
                restart_instruction: false,
            }),
        );
        common::edit_fixture(
            h.state_mut(),
            HostCommand::Studio(StudioCommand::SetRegister {
                register: exchange::commands::EditRegister::PC,
                value: LATER_PROGRAM,
            }),
        );
        // Run through a complete field even if the first step starts late in a field.
        for _ in 0..2 {
            let cck = h.state().host.status.cck;
            h.state_mut()
                .host
                .queue(HostCommand::Studio(StudioCommand::StepField));
            common::wait_harness(&mut h, |app| {
                !app.host.status.running && app.host.status.cck > cck
            });
        }
        tap_f12(&mut h);
        assert_eq!(h.state().host.status.view, ViewMode::ScreenOnly);
        Some((quicksave.path.clone(), bytes))
    } else {
        None
    };

    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::SetRegister {
            register,
            value: LATER_REGISTER,
        }),
    );
    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: RAM,
            bytes: vec![LATER_BYTE],
            restart_instruction: false,
        }),
    );
    assert_eq!(
        read_register(&common::read_cpu(h.state_mut())),
        LATER_REGISTER
    );
    assert_eq!(common::read_memory(h.state_mut(), RAM, 1), [LATER_BYTE]);
    if let Some(captured) = &captured {
        let later = common::snapshot(h.state_mut());
        assert!(later.cck() > captured.cck());
        assert!(!later.disk_dma().active);
        assert!(
            later.picture().pixels != captured.picture().pixels,
            "The live display must differ from the saved frame before Quick Load"
        );
        assert!(h.state().host.status.manually_paused);
    }

    let generation = h.state().host.status.generation;
    h.get_by_label("Quick load").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.generation > generation);
    if let Some(captured) = &captured {
        use exchange::commands::{HostObservation, HostValue};

        let reply = common::idle_command(
            h.state_mut(),
            HostCommand::Observe(HostObservation::MachineState),
        );
        assert!(!reply.status.running && reply.status.manually_paused);
        let HostValue::MachineState(restored) = reply.value.unwrap() else {
            panic!("Missing machine state immediately after Library Quick Load");
        };
        assert_eq!(reply.status.cck, captured.cck());
        assert_eq!(restored.cck(), captured.cck());
        assert!(
            restored.same_video_state(captured),
            "Quick Load must restore the saved video state and frame"
        );
        assert!(restored.disk_dma().active);
        assert_eq!(restored.disk_dma().length, captured.disk_dma().length);
        assert!(restored.same_disk_transfer(captured));
        assert_eq!(restored.disk_dma().pointer, captured.disk_dma().pointer);
        assert_eq!(restored.kickstart_rom(), captured.kickstart_rom());
    } else {
        assert!(h.state().host.status.running);
        h.get_by_label("Pause").click_accesskit();
        common::wait_harness(&mut h, |app| !app.host.status.running);
    }
    assert_eq!(
        read_register(&common::read_cpu(h.state_mut())),
        SAVED_REGISTER
    );
    assert_eq!(common::read_memory(h.state_mut(), RAM, 1), [SAVED_BYTE]);
    assert!(h.state().file_error.is_none());
    if let (Some(game), Some((path, bytes))) = (&game, saved) {
        let assert_restored_media = |h: &mut egui_kittest::Harness<'_, EmulatorApp>| {
            assert_eq!(
                h.state().player.mounted,
                [Some("disk-one".into()), None, None, None]
            );
            let drives = h.state().host.status.drives;
            assert_eq!(
                drives.map(|drive| drive.inserted),
                [true, false, false, false]
            );
            assert!(drives[0].read_only);
            // A cold spindle needs time to reach speed before the full-track DMA read.
            let timeout = std::time::Duration::from_secs(30);
            assert_eq!(
                disk_dma::read_sector_with_timeout(h.state_mut(), 0, 0, timeout),
                [0x44; 512]
            );
        };
        assert_restored_media(&mut h);
        drop(h);
        let mut reopened = game_app(root.path());
        reopened.navigate_player(PlayerScreen::Library);
        let mut h = quicksave_harness(reopened);
        h.get_by_label(&game.manifest.title).click_accesskit();
        common::wait_harness(&mut h, |app| app.player.native.selected_saves.len() == 1);
        assert_eq!(
            h.state().player.native.selected_saves[0]
                .path
                .canonicalize()
                .unwrap(),
            path.canonicalize().unwrap()
        );
        h.get_by_label("Load state").click_accesskit();
        common::wait_harness(&mut h, |app| app.host.status.running);
        h.get_by_label("Pause").click_accesskit();
        common::wait_harness(&mut h, |app| !app.host.status.running);
        assert_eq!(
            read_register(&common::read_cpu(h.state_mut())),
            SAVED_REGISTER
        );
        assert_eq!(common::read_memory(h.state_mut(), RAM, 1), [SAVED_BYTE]);
        assert!(h.state().file_error.is_none());
        assert_restored_media(&mut h);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}

fn screenshot_directory(game: &LibraryGame) -> PathBuf {
    game.directory.join("Screenshots")
}

fn directory_files(directory: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    paths
}

fn saved_progress_and_artwork(game: &LibraryGame) -> (Vec<(PathBuf, Vec<u8>)>, Vec<u8>) {
    let saves = gui::game_library::saves(game)
        .unwrap()
        .entries
        .into_iter()
        .map(|save| {
            let bytes = std::fs::read(&save.path).unwrap();
            (save.path, bytes)
        })
        .collect();
    let artwork =
        std::fs::read(game.directory.join(game.manifest.artwork.as_ref().unwrap())).unwrap();
    (saves, artwork)
}

#[test]
fn screenshot_clicks_keep_the_active_game_destination_and_existing_files() {
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    let [one, two] = library.games.as_slice() else {
        panic!("Expected two fixture games");
    };
    for (game, color) in [(one, [12, 34, 56]), (two, [78, 90, 12])] {
        image::save_buffer(
            game.directory.join(game.manifest.artwork.as_ref().unwrap()),
            &color,
            1,
            1,
            image::ColorType::Rgb8,
        )
        .unwrap();
    }
    let mut app = game_app(&root);
    app.start_library_game(one.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.player.native.active_game.is_some() && app.host.presented.is_some()
    });
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    let save = common::snapshot_json(h.state_mut());
    common::persist_quicksave(one, &save).unwrap();
    let mut other_save = TestSave::from_json(&save).unwrap();
    other_save.header.association.game_id = Some(two.manifest.id.clone());
    common::persist_save(two, &other_save.to_json().unwrap()).unwrap();
    let before = [one, two].map(saved_progress_and_artwork);

    h.get_by_label("Library").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("two").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(
        h.state().player.native.selected_game.as_deref(),
        Some("two")
    );
    h.get_by_label("Return to session").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .manifest
            .id,
        "one"
    );

    let directory = screenshot_directory(one);
    assert!(!directory.exists());
    let screenshot = h.get_by_label("Screenshot");
    let bounds = screenshot.rect();
    assert!(bounds.is_positive());
    assert!(h.ctx.content_rect().contains_rect(bounds));
    for label in ["Quick save", "Quick load"] {
        let control = h.get_by_label(label).rect();
        assert!(bounds.top() >= control.bottom());
    }
    screenshot.click();
    h.step();
    assert_eq!(
        directory_files(&directory),
        [directory.join("screenshot-1.png")]
    );
    assert!(h.state().toast_message.is_none());
    h.get_by_label("Screenshot").click_accesskit();
    h.step();
    let created = directory_files(&directory);
    assert_eq!(created.len(), 2);
    for path in &created {
        assert_eq!(path.extension().unwrap(), "png");
        image::open(path).unwrap();
    }
    let previous: Vec<_> = created
        .iter()
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    let occupied = directory.join("screenshot-3.png");
    std::fs::write(&occupied, b"existing file").unwrap();
    h.get_by_label("Screenshot").click_accesskit();
    h.step();
    assert_eq!(directory_files(&directory).len(), 4);
    assert_eq!(std::fs::read(occupied).unwrap(), b"existing file");
    for (path, bytes) in created.iter().zip(previous) {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    image::open(directory.join("screenshot-4.png")).unwrap();
    assert!(!screenshot_directory(two).exists());
    assert_eq!([one, two].map(saved_progress_and_artwork), before);
    let numbered = directory_files(&directory)
        .into_iter()
        .map(|path| (path.clone(), std::fs::read(path).unwrap()))
        .collect::<Vec<_>>();
    let other_files = directory_files(&two.directory);
    h.get_by_label("Cover").click_accesskit();
    h.step();
    assert!(image::open(one.directory.join("cover.png")).is_ok());
    assert_eq!(directory_files(&two.directory), other_files);
    assert_eq!([one, two].map(saved_progress_and_artwork), before);
    assert_eq!(
        directory_files(&directory),
        numbered
            .iter()
            .map(|(path, _)| path)
            .cloned()
            .collect::<Vec<_>>()
    );
    for (path, bytes) in numbered {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    assert!(h.state().file_error.is_none());
}

fn screenshot_pixel(x: usize, y: usize, width: usize, height: usize) -> [u8; 4] {
    match (x, y) {
        (0, 0) => [255, 0, 0, 255],
        (_, 0) if x == width - 1 => [0, 255, 0, 255],
        (0, _) if y == height - 1 => [0, 0, 255, 255],
        _ if x == width - 1 && y == height - 1 => [255, 255, 0, 255],
        _ => [(x % 223) as u8, (y % 227) as u8, ((x + y) % 229) as u8, 255],
    }
}

struct ScreenTextureObserver {
    size: [usize; 2],
    capture: common::ScreenCapture,
}

impl egui_kittest::TestRenderer for ScreenTextureObserver {
    fn handle_delta(&mut self, delta: &mut egui::TexturesDelta) {
        self.capture.apply_delta(delta);
        delta.clear();
    }

    fn render(
        &mut self,
        _ctx: &egui::Context,
        output: &egui::FullOutput,
    ) -> Result<image::RgbaImage, String> {
        let texture = self.capture.id.ok_or("The game texture was not uploaded")?;
        let clipped = output.shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                let bounds = mesh.calc_bounds();
                bounds.width() > shape.clip_rect.width()
                    && bounds.height() > shape.clip_rect.height()
            }
            _ => false,
        });
        if !clipped {
            return Err("The game texture must fill a clipped mesh".into());
        }
        let [width, height] = self.size;
        if self.capture.pixels.len() != width * height {
            return Err("The observed texture has an unexpected pixel count".into());
        }
        // Return the full uploaded texture, including parts clipped in the viewport.
        let pixel_at = |x: u32, y: u32| {
            let pixel = self.capture.pixels[y as usize * width + x as usize];
            image::Rgba(pixel.to_srgba_unmultiplied())
        };
        Ok(image::RgbaImage::from_fn(
            width as u32,
            height as u32,
            pixel_at,
        ))
    }
}

#[test]
fn screenshot_uses_every_displayed_pixel_at_a_clipped_scale_during_run_and_reset() {
    use egui_kittest::kittest::Queryable;
    use std::time::{Duration, Instant};

    const GAME_ZOOM: f32 = 1.25;

    for (standard, height, command) in [
        (VideoStandard::Pal, 568, None),
        (VideoStandard::Ntsc, 480, Some(HostCommand::Run)),
        (VideoStandard::Pal, 568, Some(HostCommand::Reset)),
    ] {
        let (_, library) = library();
        let game = &library.games[0];
        let width = 720;
        let mut expected = Vec::new();
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let rgba = screenshot_pixel(x, y, width, height);
                let [r, g, b, a] = rgba;
                pixels.push(u32::from_be_bytes([a, r, g, b]));
                expected.extend_from_slice(&rgba);
            }
        }
        let fixture = NativeFixture::default()
            .program(0x1000, &[0x60, 0xfe])
            .picture_pixels(width, height, pixels);
        let mut startup = exchange::Startup::default();
        startup.config = MachineConfig {
            video: standard,
            ..Default::default()
        };
        let mut app = EmulatorApp::with_startup(startup.with_native_fixture(fixture));
        app.set_view_mode(ViewMode::ScreenOnly);
        // Attach the fixture game while the real host presents the prepared machine image.
        app.player.native.active_game = Some(game.clone());
        app.game_appearance.screen_scale = gui::ScreenScale::Four;
        app.game_appearance.zoom_factor = GAME_ZOOM;
        // The paused image can arrive during harness construction. Observe each
        // texture update starting with the first frame.
        let mut h = session_harness_builder()
            .renderer(ScreenTextureObserver {
                size: [width, height],
                capture: common::ScreenCapture::new([width, height]),
            })
            .build_ui_state(|ui, app| app.update_ui(ui), app);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let host = &h.state().host;
            if host.is_idle()
                && host.status.view == ViewMode::ScreenOnly
                && host.presented.is_some()
                && h.ctx.zoom_factor() == GAME_ZOOM
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Prepared {standard:?} texture did not reach Game view at {GAME_ZOOM} zoom: view {:?}, picture {:?}, zoom {}",
                host.status.view,
                host.presented,
                h.ctx.zoom_factor(),
            );
            h.step();
            std::thread::sleep(Duration::from_millis(1));
        }
        let host = &h.state().host;
        let previous = host.presented.unwrap();
        assert!(!host.status.running);
        assert_eq!(previous.generation, host.status.generation);
        assert_eq!(previous.view_epoch, host.status.view_epoch);
        assert_eq!(previous.cck, host.status.cck);
        assert!(previous.request_id.is_some());
        let observed_texture = h.render().unwrap();
        assert_eq!(observed_texture.as_raw(), &expected);

        let pending = command.map(|command| {
            // Let the worker publish without drawing the replacement texture.
            let context = h.ctx.clone();
            let running = matches!(&command, HostCommand::Run);
            let generation = previous.generation.wrapping_add(u64::from(!running));
            // Running fills both picture slots. Reset produces one requested
            // stopped picture. In either case the newest queued picture is stable.
            let expected_publication =
                previous
                    .publication
                    .wrapping_add(if running { 2 } else { 1 });
            let app = h.state_mut();
            app.host.queue(command);
            let deadline = Instant::now() + Duration::from_secs(10);
            let pending = loop {
                app.poll_host(&context);
                let status = app.host.status;
                if status.running == running
                    && status.generation == generation
                    && status.publication == expected_publication
                {
                    break status.publication;
                }
                assert!(
                    Instant::now() < deadline,
                    "The replacement pictures did not reach the exchange"
                );
                std::thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(h.render().unwrap().as_raw(), &expected);
            (pending, generation, running)
        });

        // Contention may postpone the upload. Keep clicking the old texture until
        // one click and the pending upload complete in the same update.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut captures = 0;
        loop {
            h.get_by_label("Screenshot").click_accesskit();
            h.step();
            captures += 1;
            let files = directory_files(&screenshot_directory(game));
            assert_eq!(files.len(), captures);
            let path = screenshot_directory(game).join(format!("screenshot-{captures}.png"));
            let decoded = image::open(path).unwrap().into_rgba8();
            assert_eq!(decoded.dimensions(), (width as u32, height as u32));
            assert_eq!(decoded.as_raw(), &expected);
            assert!(h.state().file_error.is_none());
            if pending.is_none() {
                h.get_by_label("Cover").click_accesskit();
                h.step();
                let cover = image::open(game.directory.join("cover.png"))
                    .unwrap()
                    .into_rgba8();
                assert_eq!(cover.dimensions(), (width as u32, height as u32));
                assert_eq!(cover.as_raw(), &expected);
            }
            let Some((pending, generation, running)) = pending else {
                break;
            };
            if let Some(presented) = h.state().host.presented.filter(|info| *info != previous) {
                let status = h.state().host.status;
                assert_eq!(status.running, running);
                assert_eq!(presented.generation, generation);
                assert_eq!(presented.view_epoch, previous.view_epoch);
                assert_eq!(presented.publication, pending);
                if !running {
                    assert_eq!(presented.cck, status.cck);
                    assert!(presented.request_id.is_some());
                }
                let observed_texture = h.render().unwrap();
                assert_ne!(observed_texture.as_raw(), &expected);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "The click did not coincide with the pending upload"
            );
        }
    }
}

#[test]
fn game_capture_after_returning_from_studio_uses_the_newly_displayed_picture() {
    use egui_kittest::kittest::Queryable;
    use exchange::video::FrameInfo;

    let (_, library) = library();
    let game = &library.games[0];
    let mut app = common::app_with_fixture(
        NativeFixture::default()
            .program(0x1000, &[0x60, 0xfe])
            .picture_color(0xff2a71b0),
    );
    app.set_view_mode(ViewMode::ScreenOnly);
    app.player.native.active_game = Some(game.clone());
    app.game_appearance.screen_scale = gui::ScreenScale::Four;
    app.studio.appearance.screen_scale = gui::ScreenScale::Four;
    let size = [720, 568];
    let mut h = session_harness_builder()
        .renderer(ScreenTextureObserver {
            size,
            capture: common::ScreenCapture::new(size),
        })
        .build_ui_state(|ui, app| app.update_ui(ui), app);
    common::wait_harness(&mut h, |app| {
        app.host.status.view == ViewMode::ScreenOnly && app.host.presented.is_some()
    });
    let old_game = h.render().unwrap();
    let initial = h.state().host.presented.unwrap();

    h.state_mut().set_view_mode(ViewMode::Developer);
    common::settle_harness(&mut h);
    h.state_mut()
        .host
        .queue(HostCommand::Studio(StudioCommand::StepField));
    common::wait_harness(&mut h, |app| {
        app.host.presented.is_some_and(|info| {
            !app.host.status.running && info.cck > initial.cck && info.cck == app.host.status.cck
        })
    });
    let studio_image = h.render().unwrap();
    assert_ne!(studio_image, old_game);
    let stopped = h.state().host.presented.unwrap();

    h.state_mut().set_view_mode(ViewMode::ScreenOnly);
    common::settle_harness(&mut h);
    let incoming = h.state().host.presented.unwrap();
    assert_eq!(h.state().host.status.view, ViewMode::ScreenOnly);
    assert_eq!(incoming.view_epoch, stopped.view_epoch + 1);
    assert!(incoming.publication > stopped.publication);
    assert!(matches!(
        (stopped.request_id, incoming.request_id),
        (Some(previous), Some(current)) if previous != current
    ));
    assert_eq!(
        incoming,
        FrameInfo {
            view_epoch: incoming.view_epoch,
            publication: incoming.publication,
            request_id: incoming.request_id,
            ..stopped
        }
    );
    assert_eq!(h.render().unwrap(), studio_image);
    h.get_by_label("Screenshot").click_accesskit();
    h.step();
    let screenshot = image::open(screenshot_directory(game).join("screenshot-1.png"))
        .unwrap()
        .into_rgba8();
    assert_eq!(screenshot, studio_image);

    h.state_mut().game_appearance.screen_scale = gui::ScreenScale::Fit;
    h.step();
    h.get_by_label("Cover").click_accesskit();
    h.step();
    let cover = image::open(game.directory.join("cover.png"))
        .unwrap()
        .into_rgba8();
    assert_eq!(cover, studio_image);
    assert_eq!(h.state().host.status.cck, stopped.cck);
    assert!(h.state().file_error.is_none());
}

#[test]
fn screenshot_rejects_the_previous_game_image_when_the_new_library_reuses_its_id() {
    use egui_kittest::kittest::Queryable;
    use std::time::{Duration, Instant};

    let (root, first_library) = library();
    let (second_root, second_library) = library();
    let first = &first_library.games[0];
    let second = &second_library.games[0];
    assert_eq!(first.manifest.id, second.manifest.id);
    let mut app = game_app(&root);
    app.start_library_game(first.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.player.native.active_game.is_some() && app.host.presented.is_some()
    });

    select_library_with_current_profiles(&mut h, &second_root);
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .directory,
        first.directory
    );

    h.state_mut().start_library_game(second.clone(), None);
    let deadline = Instant::now() + Duration::from_secs(10);
    // Supply a click on the update that accepts the new game, before the GUI
    // has drawn any of its images. Earlier clicks still belong to the first game.
    loop {
        h.get_by_label("Screenshot").click_accesskit();
        h.step();
        let active = h.state().player.native.active_game.as_ref().unwrap();
        if active.directory == second.directory {
            break;
        }
        assert!(Instant::now() < deadline, "The new game did not start");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        h.state().file_error.as_deref(),
        Some("Could not save screenshot: No game image is available")
    );
    let directory = screenshot_directory(second);
    assert!(!directory.exists());

    common::settle_harness(&mut h);
    h.get_by_label("OK").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.file_error.is_none() && app.host.presented.is_some()
    });
    h.get_by_label("Screenshot").click_accesskit();
    h.step();
    let files = directory_files(&directory);
    assert_eq!(files, [directory.join("screenshot-1.png")]);
    image::open(&files[0]).unwrap();
}

#[test]
fn screenshot_stays_with_the_active_game_after_editing_the_same_id_in_another_library() {
    use egui_kittest::kittest::Queryable;

    let (first_root, first_library) = library();
    let (second_root, second_library) = library();
    let first = &first_library.games[0];
    let second = &second_library.games[0];
    assert_eq!(first.manifest.id, second.manifest.id);
    let mut app = game_app(&first_root);
    app.start_library_game(first.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.player.native.active_game.is_some() && app.host.presented.is_some()
    });

    h.get_by_label("Library").click_accesskit();
    common::settle_harness(&mut h);
    common::select_library(&mut h, &second_root);
    common::wait_harness(&mut h, |app| app.player.native.library.games.len() == 2);
    h.get_by_label("one").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Edit game").click_accesskit();
    common::settle_harness(&mut h);
    h.state_mut()
        .player
        .native
        .library_editor
        .as_mut()
        .unwrap()
        .name = "Renamed".into();
    h.step();
    h.get_by_label("Save game").click_accesskit();
    settle_caption(&mut h, &[]);
    assert!(h.state().file_error.is_none());
    assert!(h.state().player.native.library_editor.is_none());
    let renamed = second_root.join("Renamed");
    assert!(renamed.join("game.json").is_file());
    assert!(!second.directory.exists());

    h.get_by_label("Return to session").click_accesskit();
    common::settle_harness(&mut h);
    let directory = screenshot_directory(first);
    assert!(!directory.exists());
    h.get_by_label("Screenshot").click_accesskit();
    h.step();
    let files = directory_files(&directory);
    assert_eq!(files, [directory.join("screenshot-1.png")]);
    image::open(&files[0]).unwrap();
    assert!(!renamed.join("Screenshots").exists());
    h.get_by_label("Cover").click_accesskit();
    h.step();
    assert!(image::open(first.directory.join("cover.png")).is_ok());
    assert!(!renamed.join("cover.png").exists());
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .directory,
        first.directory
    );
}

#[test]
fn capture_buttons_are_adjacent_in_regular_and_compact_library_game_views_only() {
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    let mut diagnostic = game_app(&root);
    start_diagnostic_fixture(&mut diagnostic, [None; 4]);
    let h = session_harness(diagnostic);
    assert_eq!(h.state().player.screen, PlayerScreen::Session);
    assert!(h.query_by_label("Screenshot").is_none());
    assert!(h.query_by_label("Cover").is_none());

    let mut app = game_app(&root);
    app.start_library_game(library.games[0].clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.player.native.active_game.is_some());
    let assert_capture_controls = |h: &egui_kittest::Harness<'_, EmulatorApp>| {
        let screenshot = h.get_by_label("Screenshot");
        let cover = h.get_by_label("Cover");
        assert!(!screenshot.accesskit_node().is_disabled());
        assert!(!cover.accesskit_node().is_disabled());
        assert!(h.ctx.content_rect().contains_rect(screenshot.rect()));
        assert!(h.ctx.content_rect().contains_rect(cover.rect()));
        assert!(cover.rect().left() >= screenshot.rect().right());
        assert!(cover.rect().top() < screenshot.rect().bottom());
        assert!(cover.rect().bottom() > screenshot.rect().top());
    };
    assert_capture_controls(&h);
    h.set_size(egui::vec2(640.0, 720.0));
    common::settle_harness(&mut h);
    h.get_by_label("Game controls").click_accesskit();
    common::settle_harness(&mut h);
    assert_capture_controls(&h);
    let generation = h.state().host.status.generation;
    for pressed in [true, false] {
        assert!(gui::keyboard_input::receive_key(
            &h.ctx,
            common::keyboard::key("F12", pressed),
            Some(generation)
        ));
    }
    common::settle_harness(&mut h);
    assert_eq!(h.state().view_mode, ViewMode::Developer);
    assert!(h.query_by_label("Screenshot").is_none());
    assert!(h.query_by_label("Cover").is_none());
}

#[derive(Default)]
struct CoverTextureObserver {
    covers: std::collections::HashMap<egui::TextureId, egui::ColorImage>,
}

impl egui_kittest::TestRenderer for CoverTextureObserver {
    fn handle_delta(&mut self, delta: &mut egui::TexturesDelta) {
        for (id, update) in common::texture_updates(delta) {
            let egui::ImageData::Color(image) = &update.image;
            if image.resolution() == [720, 568] && update.pos.is_none() {
                self.covers.insert(*id, image.as_ref().clone());
            }
        }
        for id in &delta.free {
            self.covers.remove(id);
        }
        delta.clear();
    }

    fn render(
        &mut self,
        _ctx: &egui::Context,
        output: &egui::FullOutput,
    ) -> Result<image::RgbaImage, String> {
        let image = output
            .shapes
            .iter()
            .find_map(|shape| {
                let egui::Shape::Rect(rect) = &shape.shape else {
                    return None;
                };
                let brush = rect.brush.as_ref()?;
                let bounds = rect.rect;
                (rect.fill.a() > 0
                    && shape.clip_rect.contains_rect(bounds)
                    && (bounds.width() - 110.0).abs() <= 1.0)
                    .then(|| self.covers.get(&brush.fill_texture_id))
                    .flatten()
            })
            .ok_or("The library did not draw the captured cover")?;
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Text(text) if text.galley.text() == "one"
        )));
        let bytes = image
            .pixels()
            .iter()
            .flat_map(egui::Color32::to_srgba_unmultiplied)
            .collect();
        image::RgbaImage::from_raw(720, 568, bytes).ok_or_else(|| "Unexpected cover size".into())
    }
}

#[test]
fn cover_replaces_one_png_and_updates_the_drawn_thumbnail_at_each_precedence() {
    use egui_kittest::kittest::Queryable;

    for (declared, higher_priority) in [
        (Some("alternate.png"), Some("alternate.png")),
        (None, Some("cover.jpg")),
        (None, None),
    ] {
        let (root, library) = library();
        let one = &library.games[0];
        let png = one.directory.join("cover.png");
        image::RgbImage::from_pixel(5, 3, image::Rgb([12, 34, 56]))
            .save(&png)
            .unwrap();
        let competing = higher_priority.map(|name| {
            let path = one.directory.join(name);
            image::RgbImage::from_pixel(8, 3, image::Rgb([240, 16, 63]))
                .save(&path)
                .unwrap();
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        });
        let manifest_path = one.directory.join("game.json");
        let mut manifest = serde_json::to_value(&one.manifest).unwrap();
        manifest["artwork"] = serde_json::json!(declared);
        manifest["custom"] = serde_json::json!({"preserve": [1, 2]});
        let before = serde_json::to_vec(&manifest).unwrap();
        std::fs::write(&manifest_path, &before).unwrap();
        let files_before = directory_files(&one.directory);

        let mut pixels = Vec::new();
        let first = image::RgbaImage::from_fn(720, 568, |x, y| {
            let rgba = screenshot_pixel(x as usize, y as usize, 720, 568);
            let [r, g, b, a] = rgba;
            pixels.push(u32::from_be_bytes([a, r, g, b]));
            image::Rgba(rgba)
        });
        let mut app = common::app_with_fixture(
            NativeFixture::default()
                .program(0x1000, &[0x60, 0xfe])
                .picture_pixels(720, 568, pixels),
        );
        app.set_view_mode(ViewMode::ScreenOnly);
        app.player.native.library_root = Some(root.clone());
        app.player.native.library = GameLibrary::discover(&root).unwrap();
        app.player.native.active_game = Some(app.player.native.library.games[0].clone());
        app.game_appearance.screen_scale = gui::ScreenScale::Four;
        let mut h = session_harness_builder()
            .renderer(CoverTextureObserver::default())
            .build_ui_state(|ui, app| app.update_ui(ui), app);
        common::wait_harness(&mut h, |app| {
            app.host.status.view == ViewMode::ScreenOnly && app.host.presented.is_some()
        });
        h.get_by_label("Library").click_accesskit();
        common::settle_harness(&mut h);
        h.get_by_label("two").click_accesskit();
        common::settle_harness(&mut h);
        h.get_by_label("Return to session").click_accesskit();
        common::settle_harness(&mut h);
        let capture = |h: &mut egui_kittest::Harness<'_, EmulatorApp>| {
            h.get_by_label("Cover").click_accesskit();
            h.step();
            assert!(h.state().file_error.is_none());
            let captured = image::open(&png).unwrap().into_rgba8();
            h.get_by_label("Library").click_accesskit();
            common::settle_harness(h);
            assert_eq!(
                h.state().player.native.selected_game.as_deref(),
                Some("two")
            );
            assert_eq!(h.render().unwrap(), captured);
            captured
        };
        assert_eq!(capture(&mut h), first);
        let manifest_after_first = std::fs::read(&manifest_path).unwrap();
        if let Some((path, bytes)) = &competing {
            manifest["artwork"] = serde_json::json!("cover.png");
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&manifest_after_first).unwrap(),
                manifest
            );
            assert_eq!(std::fs::read(path).unwrap(), *bytes);
        } else {
            assert_eq!(manifest_after_first, before);
        }
        h.get_by_label("Return to session").click_accesskit();
        common::settle_harness(&mut h);
        let first_generation = h.state().host.presented.unwrap().generation;
        h.state_mut().host.queue(HostCommand::Reset);
        common::wait_harness(&mut h, |app| {
            app.host
                .presented
                .is_some_and(|image| image.generation != first_generation)
        });
        let second = capture(&mut h);
        assert_ne!(second, first);
        assert_eq!(std::fs::read(&manifest_path).unwrap(), manifest_after_first);
        assert_eq!(directory_files(&one.directory), files_before);
        if let Some((path, bytes)) = &competing {
            assert_eq!(std::fs::read(path).unwrap(), *bytes);
        }

        let mut reopened = game_app(&root);
        reopened.navigate_player(PlayerScreen::Library);
        let mut reopened = session_harness_builder()
            .renderer(CoverTextureObserver::default())
            .build_ui_state(|ui, app| app.update_ui(ui), reopened);
        common::settle_harness(&mut reopened);
        assert_eq!(reopened.render().unwrap(), second);
    }
}

#[test]
fn cover_write_failure_keeps_previous_png_and_manifest_and_manifest_failure_allows_retry() {
    use egui_kittest::kittest::Queryable;
    use std::io::{Error, Write};

    let (root, library) = library();
    let game = &library.games[0];
    let previous = image::RgbImage::from_pixel(2, 1, image::Rgb([200, 30, 50]));
    previous
        .save(game.directory.join("missing-cover.png"))
        .unwrap();
    let cover = game.directory.join("cover.png");
    previous.save(&cover).unwrap();
    let previous_cover = std::fs::read(&cover).unwrap();
    let manifest = game.directory.join("game.json");
    let before = std::fs::read(&manifest).unwrap();
    let files_before = directory_files(&game.directory);
    let error = gui::game_library::persist_cover(game, |file| {
        file.write_all(b"\x89PNG\r\n\x1a\n")?;
        assert_eq!(std::fs::read(&cover)?, previous_cover);
        Err(Error::other("simulated full disk"))
    })
    .unwrap_err();
    assert_eq!(error, "simulated full disk");
    assert_eq!(std::fs::read(&cover).unwrap(), previous_cover);
    assert_eq!(std::fs::read(&manifest).unwrap(), before);
    assert_eq!(directory_files(&game.directory), files_before);

    let blocker = game.directory.join("game.json.pending");
    std::fs::create_dir(&blocker).unwrap();
    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.player.native.active_game.is_some() && app.host.presented.is_some()
    });
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    h.get_by_label("Cover").click_accesskit();
    h.step();
    let error = h.state().file_error.clone().unwrap();
    assert!(error.contains("Saved cover.png but could not select it in game.json"));
    common::settle_harness(&mut h);
    assert!(h.get_all_by_value(&error).next().is_some());
    assert_eq!(std::fs::read(&manifest).unwrap(), before);
    assert_eq!(
        image::open(&cover).unwrap().to_rgba8().dimensions(),
        (720, 568)
    );
    assert_ne!(std::fs::read(&cover).unwrap(), previous_cover);
    let discovered = GameLibrary::discover(&root).unwrap();
    assert_eq!(
        image::load_from_memory(discovered.games[0].artwork.as_deref().unwrap())
            .unwrap()
            .to_rgb8(),
        previous
    );

    std::fs::remove_dir(&blocker).unwrap();
    h.get_by_label("OK").click_accesskit();
    h.step();
    h.get_by_label("Cover").click_accesskit();
    h.step();
    assert!(h.state().file_error.is_none());
    let discovered = GameLibrary::discover(&root).unwrap();
    assert_eq!(
        discovered.games[0].manifest.artwork.as_deref(),
        Some("cover.png")
    );
    assert_eq!(
        discovered.games[0].artwork.as_deref().unwrap(),
        std::fs::read(&cover).unwrap()
    );
    h.get_by_label("Resume").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.running);
}

#[test]
fn cover_before_the_new_game_displays_a_frame_preserves_that_games_existing_artwork() {
    use egui_kittest::kittest::Queryable;
    use std::time::{Duration, Instant};

    let (root, first_library) = library();
    let (second_root, second_library) = library();
    let first = &first_library.games[0];
    let second = &second_library.games[0];
    assert_eq!(first.manifest.id, second.manifest.id);
    let cover = second.directory.join("cover.png");
    image::RgbImage::from_pixel(2, 1, image::Rgb([20, 60, 100]))
        .save(&cover)
        .unwrap();
    let png = std::fs::read(&cover).unwrap();
    let manifest_path = second.directory.join("game.json");
    let manifest = std::fs::read(&manifest_path).unwrap();
    let mut app = game_app(&root);
    app.start_library_game(first.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.player.native.active_game.is_some() && app.host.presented.is_some()
    });
    select_library_with_current_profiles(&mut h, &second_root);
    assert_eq!(
        h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .directory,
        first.directory
    );
    h.state_mut().start_library_game(second.clone(), None);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        h.get_by_label("Cover").click_accesskit();
        h.step();
        if h.state()
            .player
            .native
            .active_game
            .as_ref()
            .unwrap()
            .directory
            == second.directory
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "The second library game did not start"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        h.state().file_error.as_deref(),
        Some("Could not save cover: No game image is available")
    );
    assert_eq!(std::fs::read(&cover).unwrap(), png);
    assert_eq!(std::fs::read(&manifest_path).unwrap(), manifest);

    common::settle_harness(&mut h);
    h.get_by_label("OK").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.file_error.is_none() && app.host.presented.is_some()
    });
    h.get_by_label("Cover").click_accesskit();
    h.step();
    assert!(h.state().file_error.is_none());
    assert_ne!(std::fs::read(cover).unwrap(), png);
}

#[test]
fn screenshot_directory_failure_is_visible_and_the_game_can_resume() {
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    let game = &library.games[0];
    let blocked = screenshot_directory(game);
    std::fs::write(&blocked, b"keep this file").unwrap();
    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.player.native.active_game.is_some()
            && app.host.presented.is_some()
            && app.host.status.running
    });
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    let before = h.state().host.status;
    h.get_by_label("Screenshot").click_accesskit();
    h.run_steps(2);
    let error = h.state().file_error.as_ref().unwrap();
    assert!(error.starts_with("Could not save screenshot:"));
    assert!(h.get_all_by_value(error.as_str()).next().is_some());
    assert!(h.state().toast_message.is_none());
    assert_eq!(std::fs::read(blocked).unwrap(), b"keep this file");
    assert_eq!(h.state().host.status.generation, before.generation);
    assert_eq!(h.state().host.status.cck, before.cck);
    h.get_by_label("OK").click_accesskit();
    h.step();
    assert!(h.state().file_error.is_none());
    h.get_by_label("Resume").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.host.status.running && app.host.status.cck > before.cck
    });
}

#[test]
fn screenshot_write_error_preserves_existing_images_and_hides_partial_output() {
    use std::io::{Error, Write};

    let (_, library) = library();
    let game = &library.games[0];
    let directory = screenshot_directory(game);
    std::fs::create_dir(&directory).unwrap();
    let prior = directory.join("screenshot-1.png");
    image::save_buffer(&prior, &[10, 20, 30], 1, 1, image::ColorType::Rgb8).unwrap();
    let before = std::fs::read(&prior).unwrap();
    let error = gui::game_library::persist_screenshot(game, |file| {
        file.write_all(b"\x89PNG\r\n\x1a\n")?;
        assert!(!directory.join("screenshot-2.png").exists());
        Err(Error::other("simulated full disk"))
    })
    .unwrap_err();
    assert_eq!(error.to_string(), "simulated full disk");
    assert_eq!(std::fs::read(&prior).unwrap(), before);
    assert_eq!(directory_files(&directory), [prior]);
}

#[cfg(windows)]
#[test]
fn screenshot_publishes_a_png_beyond_the_legacy_windows_path_limit() {
    use std::os::windows::ffi::OsStrExt;

    let (root, library) = library();
    let root = std::path::absolute(root).unwrap();
    assert!(!root.as_os_str().as_encoded_bytes().starts_with(br"\\?\"));
    // Keep the game readable through its ordinary path and put the PNG beyond MAX_PATH.
    let padding = 235_usize.saturating_sub(root.as_os_str().encode_wide().count() + 1);
    let game_directory = root.join("g".repeat(padding.max(1)));
    std::fs::rename(&library.games[0].directory, &game_directory).unwrap();
    let game = GameLibrary::discover(&root).unwrap().games.remove(0);
    assert_eq!(game.directory, game_directory);
    let directory = screenshot_directory(&game);
    let path = directory.join("screenshot-1.png");
    assert!(path.as_os_str().encode_wide().count() >= 260);

    let expected = image::RgbImage::from_pixel(1, 1, image::Rgb([10, 20, 30]));
    gui::game_library::persist_screenshot(&game, |file| {
        image::DynamicImage::ImageRgb8(expected.clone())
            .write_to(file, image::ImageFormat::Png)
            .map_err(std::io::Error::other)
    })
    .unwrap();
    let files = directory_files(&directory);
    assert_eq!(files, [path]);
    assert_eq!(image::open(&files[0]).unwrap().to_rgb8(), expected);
}
#[test]
fn mixed_catalog_keeps_healthy_progress_and_legacy_files_while_creating_a_quick_slot() {
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    let game = &library.games[0];
    let directory = game.directory.join("saves");
    std::fs::create_dir(&directory).unwrap();
    let association = SaveAssociation {
        game_id: Some(game.manifest.id.clone()),
        ..Default::default()
    };
    let mut saved = TestSave::synthetic(association, 0x11223344).unwrap();
    saved.header.timestamp = 1_700_000_000;
    saved.header.description = Some("Earlier part".into());
    let healthy = saved.to_json().unwrap();
    let schema_invalid = healthy.replacen("\"keyboard_reset_asserted\":", "\"unknown\":", 1);
    let old = br#"{"header":{"timestamp":999999999,"description":"Ignore this","screenshot_png":[],"association":{"mounted":[null,null,null,null]},"read_only":[true,true,true,true]},"state":{}}"#;
    let corrupt = b"{\"header\":";
    let fixtures: [(&str, &[u8]); 5] = [
        ("z-corrupt.json", corrupt),
        ("a-old.json", old),
        ("d-equal-time.json", healthy.as_bytes()),
        ("c-schema-invalid.json", schema_invalid.as_bytes()),
        ("b-equal-time.json", healthy.as_bytes()),
    ];
    for (name, bytes) in fixtures {
        std::fs::write(directory.join(name), bytes).unwrap();
    }
    std::fs::write(directory.join("slot-1.txt"), "a-old.json").unwrap();
    std::fs::write(directory.join("slot-2.txt"), "b-equal-time.json").unwrap();
    let listing = gui::game_library::saves(game).unwrap().entries;
    let names: Vec<_> = listing
        .iter()
        .map(|entry| entry.path.file_name().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "d-equal-time.json",
            "c-schema-invalid.json",
            "b-equal-time.json",
            "z-corrupt.json",
            "a-old.json",
        ]
    );
    assert!(listing.iter().all(|entry| !entry.quicksave()));
    assert!(listing[4].header.is_none());
    assert!(listing[4]
        .problem
        .as_deref()
        .unwrap()
        .contains("expected a canonical Base64 string"));
    assert!(listing[3]
        .problem
        .as_deref()
        .unwrap()
        .contains("Corrupt save"));
    assert_eq!(listing[1].header.as_ref(), Some(&saved.header));
    assert!(listing[1].problem.is_none());
    assert!(!directory.join("quicksave.txt").exists());

    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| {
        app.host.status.running && app.player.native.saves.len() == 5
    });
    assert!(h.get_by_label("Quick load").accesskit_node().is_disabled());
    assert!(h.state().file_error.is_none());
    assert!(!directory.join("quicksave.txt").exists());
    assert_eq!(
        std::fs::read(directory.join("slot-1.txt")).unwrap(),
        b"a-old.json"
    );

    h.get_by_label("Help").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Open Configurations").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    common::settle_harness(&mut h);
    assert_eq!(
        h.state().player.screen,
        gui::player::PlayerScreen::Configuration
    );
    assert!(h.query_by_label("Playing on desktop").is_none());
    assert!(h.query_by_label("Configurations guide").is_none());
    h.get_by_label("Help").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Configurations guide");
    let before = common::snapshot(h.state_mut());
    let generation = h.state().host.status.generation;
    h.get_by_label("Return to session").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(common::snapshot(h.state_mut()), before);
    assert!(h.state().file_error.is_none());
    assert!(h.query_by_label("Playing on desktop").is_none());
    assert!(h.query_by_label("Configurations guide").is_none());
    h.get_by_label("Quick save");

    press_frontend_shortcut(&h, "F6");
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 6);
    assert!(h.state().file_error.is_none());
    assert!(h
        .state()
        .toast_message
        .as_ref()
        .unwrap()
        .0
        .contains("Progress saved"));
    assert!(h.state().player.native.saves[0].quicksave());
    assert_eq!(
        h.state()
            .player
            .native
            .saves
            .iter()
            .filter(|entry| entry.header.is_some())
            .count(),
        4
    );
    assert_eq!(
        h.state().player.native.saves[0].path,
        directory.join("slots/quicksave.json"),
    );
    for (name, bytes) in fixtures {
        assert_eq!(std::fs::read(directory.join(name)).unwrap(), bytes);
    }
    assert_eq!(
        std::fs::read(directory.join("slot-2.txt")).unwrap(),
        b"b-equal-time.json"
    );
}

#[test]
fn edit_description_and_pending_deletion_preserve_save_identity_and_newer_quicksave() {
    use egui_kittest::kittest::{by, Queryable};

    let (root, library) = library();
    let game = &library.games[0];
    let directory = game.directory.join("saves");
    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::settle_harness(&mut h);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    h.get_by_label("Save").click_accesskit();
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 1);
    let original = h.state().player.native.saves[0].path.clone();
    let before_bytes = std::fs::read_to_string(&original).unwrap();
    let before_bytes = before_bytes.replacen(r#""header":{"#, r#""header":{"version":20,"#, 1);
    assert!(before_bytes.contains(r#""version":20"#));
    let before_bytes = before_bytes.as_bytes();
    std::fs::write(&original, before_bytes).unwrap();
    let before = TestSave::from_bytes(before_bytes).unwrap();
    let pointer = directory.join("quicksave.txt");
    std::fs::write(&pointer, original.file_name().unwrap().to_str().unwrap()).unwrap();
    let initial = game.directory.join("initial.json");
    std::fs::write(&initial, before_bytes).unwrap();
    let pointer_before = std::fs::read(&pointer).unwrap();
    let adf = game.directory.join("disks/Disk 1.adf");
    let original_adf = std::fs::read(&adf).unwrap();
    std::fs::remove_file(&adf).unwrap();

    h.get_by_label("Edit description").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Edit save description");
    let editor = h
        .query_all(by().role(egui::accesskit::Role::TextInput))
        .next()
        .unwrap();
    editor.focus();
    editor.type_text("After the introduction");
    h.step();
    h.get_by_label("Save description").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.player.native.saves.iter().any(|entry| {
            entry.path == original
                && entry
                    .header
                    .as_ref()
                    .and_then(|header| header.description.as_deref())
                    == Some("After the introduction")
        })
    });
    let edited_bytes = std::fs::read(&original).unwrap();
    let mut edited = TestSave::from_bytes(&edited_bytes).unwrap();
    assert_eq!(
        edited.header.description.take().as_deref(),
        Some("After the introduction")
    );
    assert_eq!(edited, before);
    let document: serde_json::Value = serde_json::from_slice(&edited_bytes).unwrap();
    assert_eq!(document["header"]["version"], 20);
    let raw = |bytes: &[u8]| {
        let value: std::collections::BTreeMap<String, Box<serde_json::value::RawValue>> =
            serde_json::from_slice(bytes).unwrap();
        value["state"].get().to_owned()
    };
    assert_eq!(raw(&edited_bytes), raw(before_bytes));
    assert_eq!(std::fs::read(&pointer).unwrap(), pointer_before);
    assert!(h.state().file_error.is_none());
    std::fs::write(&adf, original_adf).unwrap();

    let start = h.ctx.input(|input| input.time) + 1.0;
    h.input_mut().time = Some(start);
    h.get_by_label("Delete save").click_accesskit();
    common::settle_harness(&mut h);
    assert!(h.get_by_label("Quick load").accesskit_node().is_disabled());
    assert!(h.query_by_label("Load state").is_none());
    assert_eq!(std::fs::read(&original).unwrap(), edited_bytes);
    h.input_mut().time = Some(start + 9.0);
    h.step();
    h.get_by_label("Undo").click_accesskit();
    common::settle_harness(&mut h);
    assert_eq!(std::fs::read(&original).unwrap(), edited_bytes);
    assert_eq!(std::fs::read(&pointer).unwrap(), pointer_before);
    assert!(h.get_by_label("Quick load").accesskit_node().is_disabled());

    let start = h.ctx.input(|input| input.time) + 1.0;
    h.input_mut().time = Some(start);
    h.get_by_label("Delete save").click_accesskit();
    h.step();
    h.get_by_label("Quick save").click_accesskit();
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 2);
    let replacement = h.state().player.native.saves[0].path.clone();
    assert_ne!(replacement, original);
    assert_eq!(std::fs::read(&original).unwrap(), edited_bytes);
    assert!(!h.get_by_label("Quick load").accesskit_node().is_disabled());
    let generation = h.state().host.status.generation;
    common::command(h.state_mut(), HostCommand::Faster)
        .value
        .unwrap();
    common::settle_harness(&mut h);
    assert_eq!(h.state().host.status.speed, 2.0);
    h.get_by_label("Library").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("two").click_accesskit();
    common::settle_harness(&mut h);
    h.input_mut().time = Some(start + 9.9);
    h.step();
    assert!(original.exists());
    h.input_mut().time = Some(start + 10.1);
    h.step();
    assert!(!original.exists());
    assert!(replacement.exists());
    assert_eq!(std::fs::read(&pointer).unwrap(), pointer_before);
    assert_eq!(std::fs::read(&initial).unwrap(), before_bytes);
    assert_eq!(h.state().host.status.generation, generation);
    assert!(!h.state().host.status.running);
    assert!(h.state().file_error.is_none());
}

#[test]
fn active_game_rename_requires_releasing_the_mount_on_windows() {
    use egui_kittest::kittest::{by, Queryable};

    let (root, mut library) = library();
    let game = &mut library.games[0];
    game.manifest.disks[0].allow_writing = true;
    write_game_manifest(game);
    let original = game.directory.clone();
    let disk = original.join("disks/Disk 1.adf");
    let bytes = std::fs::read(&disk).unwrap();
    let before_manifest = std::fs::read(original.join("game.json")).unwrap();
    let renamed = root.join("Renamed writable game");
    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    let generation = h.state().host.status.generation;
    assert!(h.state().host.status.drives[0].write_access);
    assert_eq!(
        h.state().host.status.drives.map(|drive| drive.read_only),
        [false, true, true, true]
    );

    let click = |h: &mut egui_kittest::Harness<'_, EmulatorApp>, label| {
        h.get(by().role(egui::accesskit::Role::Button).label(label))
            .click_accesskit();
        common::settle_harness(h);
    };
    let choose_rename = |h: &mut egui_kittest::Harness<'_, EmulatorApp>| {
        click(h, "Library");
        click(h, "one");
        click(h, "Edit game");
        h.state_mut()
            .player
            .native
            .library_editor
            .as_mut()
            .unwrap()
            .name = "Renamed writable game".into();
        common::settle_harness(h);
        click(h, "Save game");
    };
    choose_rename(&mut h);
    let error = h.state().file_error.as_deref().unwrap();
    let instruction = if cfg!(windows) {
        "Eject these mounted disks before renaming this game."
    } else {
        "Set writable drives to Read only or eject"
    };
    assert!(error.contains(instruction));
    assert!(error.contains("DF0 (Disk 1.adf)"));
    assert_eq!(
        std::fs::read(original.join("game.json")).unwrap(),
        before_manifest
    );
    assert_eq!(std::fs::read(&disk).unwrap(), bytes);
    assert!(!renamed.exists());
    assert_eq!(h.state().host.status.generation, generation);
    assert!(h.state().host.status.drives[0].write_access);
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-one"));

    click(&mut h, "OK");
    click(&mut h, "Cancel");
    click(&mut h, "Return to session");
    common::command(
        h.state_mut(),
        HostCommand::SetDiskReadOnly {
            drive: 0,
            read_only: true,
        },
    )
    .value
    .unwrap();
    common::settle_harness(&mut h);
    assert!(!h.state().host.status.drives[0].write_access);
    choose_rename(&mut h);
    if cfg!(windows) {
        let error = h.state().file_error.as_deref().unwrap();
        assert!(error.contains(instruction) && error.contains("DF0 (Disk 1.adf)"));
        assert_eq!(
            std::fs::read(original.join("game.json")).unwrap(),
            before_manifest
        );
        assert_eq!(std::fs::read(&disk).unwrap(), bytes);
        assert!(!renamed.exists());
        assert_eq!(h.state().host.status.generation, generation);
        let drive = h.state().host.status.drives[0];
        assert!(drive.inserted && drive.read_only && !drive.write_access);
        assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk-one"));

        click(&mut h, "OK");
        click(&mut h, "Cancel");
        click(&mut h, "Return to session");
        eject_first_game_disk(&mut h);
        choose_rename(&mut h);
    }
    assert!(h.state().file_error.is_none());
    assert!(!original.exists());
    assert_eq!(
        std::fs::read(renamed.join("disks/Disk 1.adf")).unwrap(),
        bytes
    );
    assert_eq!(h.state().host.status.generation, generation);
    assert!(h.state().host.status.drives[0].read_only);
    assert_eq!(
        h.state().player.mounted[0].as_deref(),
        (!cfg!(windows)).then_some("disk-one")
    );
}

#[test]
fn native_autosave_counts_running_game_time_and_keeps_quick_and_ordinary_slots() {
    use egui_kittest::kittest::Queryable;
    use gui::game_library::SaveKind;

    let (root, library) = library();
    let game = &library.games[0];
    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now);
    common::settle_harness(&mut h);
    let tick = |h: &mut egui_kittest::Harness<'_, EmulatorApp>, elapsed| {
        h.input_mut().time = Some(now + elapsed);
        common::settle_harness(h);
    };
    let click = |h: &mut egui_kittest::Harness<'_, EmulatorApp>, label| {
        h.get_by_label(label).click_accesskit();
        common::settle_harness(h);
    };
    let catalog = || gui::game_library::saves(game).unwrap().entries;
    let autosave = || {
        catalog()
            .into_iter()
            .find(|row| row.kind == SaveKind::Autosave)
    };

    click(&mut h, "Save");
    click(&mut h, "Quick save");
    assert_eq!(catalog().len(), 2);
    let previous: Vec<_> = catalog()
        .into_iter()
        .map(|row| (std::fs::read(&row.path).unwrap(), row.path))
        .collect();
    tick(&mut h, 3.0);
    click(&mut h, "Library");
    tick(&mut h, 30.0);
    assert!(autosave().is_none());
    click(&mut h, "Configurations");
    tick(&mut h, 50.0);
    assert!(autosave().is_none());
    click(&mut h, "Return to session");
    assert!(!h.state().host.status.running);

    h.state_mut().set_view_mode(ViewMode::Developer);
    common::settle_harness(&mut h);
    common::command(h.state_mut(), HostCommand::Run)
        .value
        .unwrap();
    tick(&mut h, 70.0);
    assert!(autosave().is_none());
    h.state_mut().set_view_mode(ViewMode::ScreenOnly);
    common::settle_harness(&mut h);
    click(&mut h, "Resume");
    tick(&mut h, 74.0);
    click(&mut h, "Pause");
    tick(&mut h, 90.0);
    assert!(autosave().is_none());
    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::SetRegister {
            register: exchange::commands::EditRegister::D(7),
            value: 0x1357_2468,
        }),
    );
    common::command(h.state_mut(), HostCommand::Faster)
        .value
        .unwrap();
    click(&mut h, "Resume");
    tick(&mut h, 92.5);
    assert!(autosave().is_none());
    tick(&mut h, 93.5);
    let row = autosave().unwrap();
    let first = std::fs::read(&row.path).unwrap();
    let saved = TestSave::from_bytes(&first).unwrap();
    assert_eq!(saved.cpu().d_long(7), 0x1357_2468);
    assert!(saved.header.timestamp != 0 && !saved.header.screenshot_png.is_empty());
    assert!(h.state().host.status.running);
    assert_eq!(h.state().host.status.speed, 2.0);
    assert_eq!(catalog().len(), 3);
    assert_eq!(h.get_all_by_label("Delete save").count(), 1);
    for (bytes, path) in &previous {
        assert_eq!(std::fs::read(path).unwrap(), *bytes);
    }

    let saves = game.directory.join("saves");
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(saves.join(".progress.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    tick(&mut h, 104.0);
    assert_eq!(std::fs::read(&row.path).unwrap(), first);
    assert!(h.query_by_label("Storage errors").is_some());
    assert!(h.state().host.status.running);
    drop(lock);
    tick(&mut h, 114.0);
    let next = TestSave::from_bytes(&std::fs::read(&row.path).unwrap()).unwrap();
    assert!(next.cck() > saved.cck());
    assert_eq!(catalog().len(), 3);
    let before_close = std::fs::read(&row.path).unwrap();
    h.input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    h.step();
    assert_eq!(std::fs::read(&row.path).unwrap(), before_close);
}

#[test]
fn game_rename_waits_for_all_pending_save_deletions() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let (root, library) = library();
    std::fs::rename(&library.games[0].directory, root.join("Moved original")).unwrap();
    let library = GameLibrary::discover(&root).unwrap();
    let game = &library.games[0];
    let mut app = game_app(&root);
    let contents = serde_json::json!({
        "configurations": app.player.catalog.configurations,
        "mappings": app.player.catalog.mappings,
    });
    std::fs::write(root.join("configurations.json"), contents.to_string()).unwrap();
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    let click = |h: &mut egui_kittest::Harness<'_, EmulatorApp>, label| {
        h.get_by_label(label).click_accesskit();
        common::settle_harness(h);
    };
    click(&mut h, "Pause");
    for count in [1, 2] {
        click(&mut h, "Save");
        common::wait_harness(&mut h, |app| app.player.native.saves.len() == count);
    }
    let saves: Vec<_> = h
        .state()
        .player
        .native
        .saves
        .iter()
        .map(|save| save.path.clone())
        .collect();
    click(&mut h, "Library");
    click(&mut h, "one");
    common::wait_harness(&mut h, |app| app.player.native.selected_saves.len() == 2);
    let start = h.ctx.input(|input| input.time) + 1.0;
    h.input_mut().time = Some(start);
    h.get_all_by_label("Delete save")
        .next()
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut h);
    click(&mut h, "Delete save");

    click(&mut h, "two");
    click(&mut h, "Edit game");
    assert!(!h
        .get_by_role_and_label(Role::TextInput, "Game name")
        .accesskit_node()
        .is_disabled());
    click(&mut h, "Cancel");
    click(&mut h, "one");
    common::wait_harness(&mut h, |app| app.player.native.selected_saves.len() == 2);
    h.get_all_by_label("Undo").next().unwrap().click_accesskit();
    common::settle_harness(&mut h);
    click(&mut h, "Edit game");
    assert!(h
        .get_by_role_and_label(Role::TextInput, "Game name")
        .accesskit_node()
        .is_disabled());
    assert!(!h.get_by_label("Save game").accesskit_node().is_disabled());
    h.state_mut()
        .player
        .native
        .library_editor
        .as_mut()
        .unwrap()
        .name = "Renamed".into();
    common::settle_harness(&mut h);
    assert!(h.get_by_label("Save game").accesskit_node().is_disabled());
    assert!(saves.iter().all(|path| path.is_file()));

    let draft = h.state_mut().player.native.library_editor.as_mut().unwrap();
    draft.name = "one".into();
    draft.description = "Edited while deletion was pending".into();
    common::settle_harness(&mut h);
    click(&mut h, "Save game");
    assert_eq!(
        std::fs::read_to_string(game.directory.join("description.md")).unwrap(),
        "Edited while deletion was pending"
    );
    assert!(!root.join("one").exists());
    assert!(saves.iter().all(|path| path.is_file()));
    common::wait_harness(&mut h, |app| app.player.native.selected_saves.len() == 2);
    h.get_by_label("Undo").click_accesskit();
    // Simulate a refreshed description adding a widget above the saves before egui handles Undo.
    let game_index = h
        .state()
        .player
        .native
        .library
        .games
        .iter()
        .position(|listed| listed.manifest.id == game.manifest.id)
        .unwrap();
    let description = &mut h.state_mut().player.native.library.games[game_index].description;
    let original_description = description.clone();
    description.push_str("\nAn extra paragraph from a library refresh");
    h.step();
    h.get_by_label("An extra paragraph from a library refresh");
    h.state_mut().player.native.library.games[game_index].description = original_description;
    common::settle_harness(&mut h);
    assert!(h.query_by_label("Undo").is_none());
    click(&mut h, "Edit game");
    assert!(!h
        .get_by_role_and_label(Role::TextInput, "Game name")
        .accesskit_node()
        .is_disabled());
    click(&mut h, "Cancel");

    h.get_all_by_label("Delete save")
        .nth(1)
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut h);
    let last_delete = h.ctx.input(|input| input.time);
    click(&mut h, "Edit game");
    assert!(h
        .get_by_role_and_label(Role::TextInput, "Game name")
        .accesskit_node()
        .is_disabled());
    h.input_mut().time = Some(last_delete + 10.1);
    common::settle_harness(&mut h);
    assert!(!h
        .get_by_role_and_label(Role::TextInput, "Game name")
        .accesskit_node()
        .is_disabled());
    assert!(!saves[1].exists());

    // Let the library finish reading the folders after the deletion before moving one.
    let other = &library.games[1];
    let mut updated = other.manifest.clone();
    updated.title = "Updated other game".into();
    std::fs::write(
        other.directory.join("game.json"),
        serde_json::to_vec(&updated).unwrap(),
    )
    .unwrap();
    common::wait_harness(&mut h, |app| {
        app.player
            .native
            .library
            .games
            .iter()
            .any(|game| game.manifest == updated)
    });
    if cfg!(windows) {
        common::command(
            h.state_mut(),
            HostCommand::MountDisk {
                drive: 0,
                read_only: true,
                file: None,
                prepared: None,
                name: None,
                disk_id: None,
            },
        )
        .value
        .unwrap();
    }
    h.state_mut()
        .player
        .native
        .library_editor
        .as_mut()
        .unwrap()
        .name = "Renamed".into();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        h.step();
        let save = h.get_by_label("Save game");
        if !save.accesskit_node().is_disabled() && h.ctx.content_rect().contains_rect(save.rect()) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Save game did not become usable"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    click(&mut h, "Save game");
    assert!(
        !game.directory.exists(),
        "Rename failed: {:?}",
        h.state().file_error
    );
    assert!(root
        .join("Renamed/saves")
        .join(saves[0].file_name().unwrap())
        .is_file());
    assert!(root.join("two/game.json").is_file());
    assert!(h.state().file_error.is_none());
}

#[cfg(windows)]
#[test]
fn refused_ordinary_deletion_preserves_the_file_and_the_quicksave_slot() {
    use egui_kittest::kittest::Queryable;
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;

    let (root, library) = library();
    let game = &library.games[0];
    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    for label in ["Quick save", "Save"] {
        h.get_by_label(label).click_accesskit();
        common::settle_harness(&mut h);
    }
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 2);
    let saves = &h.state().player.native.saves;
    assert_eq!(saves.len(), 2);
    let slot = saves[0].path.clone();
    let ordinary = saves[1].path.clone();
    let slot_bytes = fs::read(&slot).unwrap();
    let ordinary_bytes = fs::read(&ordinary).unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&ordinary)
        .unwrap();
    let start = h.ctx.input(|input| input.time) + 1.0;
    h.input_mut().time = Some(start);
    h.get_by_label("Delete save").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Undo");
    assert!(!h.get_by_label("Quick load").accesskit_node().is_disabled());
    h.input_mut().time = Some(start + 10.1);
    common::settle_harness(&mut h);
    h.get_by_label("File operation failed");
    assert!(h
        .query_by_label_contains("Could not delete the file")
        .is_some());
    assert_eq!(fs::read(&ordinary).unwrap(), ordinary_bytes);
    assert_eq!(fs::read(&slot).unwrap(), slot_bytes);
    assert!(h.query_by_label("Undo").is_none());
    drop(held);

    h.get_by_label("OK").click_accesskit();
    common::settle_harness(&mut h);
    let generation = h.state().host.status.generation;
    h.get_by_label("Quick load").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.generation > generation);
    assert!(!h.state().host.status.running);
    assert!(h.state().file_error.is_none());
}

#[test]
fn closing_cancels_unexpired_ordinary_deletion_and_leaves_legacy_files_untouched() {
    use egui_kittest::kittest::{by, Queryable};
    let (root, library) = library();
    let game = &library.games[0];
    let directory = game.directory.join("saves");
    std::fs::create_dir(&directory).unwrap();
    for name in ["legacy.json", "corrupt.json"] {
        std::fs::write(directory.join(name), b"{").unwrap();
    }
    std::fs::write(directory.join("slot-1.txt"), "legacy.json").unwrap();
    let open = || {
        let mut app = game_app(&root);
        app.start_library_game(game.clone(), None);
        let mut h = session_harness(app);
        common::wait_harness(&mut h, |app| {
            app.host.status.running && app.player.native.saves.len() == 2
        });
        h.get_by_label("Pause").click_accesskit();
        common::wait_harness(&mut h, |app| !app.host.status.running);
        h
    };
    let mut h = open();
    assert!(!directory.join("quicksave.txt").exists());
    h.query_all(by().label("Delete save"))
        .next()
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Undo");
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + 2.0);
    h.input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    h.step();
    assert!(directory.join("legacy.json").exists());
    drop(h);

    let mut h = open();
    assert!(h.query_by_label("Undo").is_none());
    let start = h.ctx.input(|input| input.time) + 1.0;
    h.input_mut().time = Some(start);
    h.query_all(by().label("Delete save"))
        .next()
        .unwrap()
        .click_accesskit();
    h.step();
    h.input_mut().time = Some(start + 10.1);
    h.step();
    assert!(!directory.join("legacy.json").exists());
    assert!(directory.join("corrupt.json").exists());
    assert_eq!(
        std::fs::read(directory.join("slot-1.txt")).unwrap(),
        b"legacy.json"
    );
    assert!(!directory.join("quicksave.txt").exists());
    h.input_mut().time = Some(start + 12.0);
    common::settle_harness(&mut h);
    h.get_by_label("Delete save").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Undo").click_accesskit();
    h.step();
    assert_eq!(std::fs::read(directory.join("corrupt.json")).unwrap(), b"{");
    drop(h);

    std::fs::write(directory.join("legacy.json"), b"{").unwrap();
    let h = open();
    assert!(h
        .state()
        .player
        .native
        .saves
        .iter()
        .all(|row| !row.quicksave()));
    assert!(h.get_by_label("Quick load").accesskit_node().is_disabled());
}

#[test]
fn progress_write_failure_reports_in_game_and_allows_later_success() {
    use egui_kittest::kittest::{by, Queryable};
    let (root, library) = library();
    let game = &library.games[0];
    let directory = game.directory.join("saves");
    std::fs::write(&directory, b"Not a directory").unwrap();
    let mut app = game_app(&root);
    app.start_library_game(game.clone(), None);
    let mut h = session_harness(app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    assert!(h
        .query_by_label_contains("Could not list saved progress")
        .is_some());

    h.get(by().role(egui::accesskit::Role::Button).label("Quick save"))
        .click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Storage errors");
    assert!(h
        .query_all_by_label("The update did not reach storage.")
        .any(|row| row.accesskit_node().role() == egui::accesskit::Role::Label));
    assert!(h.state().file_error.is_none());
    assert!(h.state().host.status.running);
    assert_eq!(std::fs::read(&directory).unwrap(), b"Not a directory");

    std::fs::remove_file(&directory).unwrap();
    h.get(by().role(egui::accesskit::Role::Button).label("Quick save"))
        .click_accesskit();
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 1);
    assert!(h.state().player.native.saves[0].quicksave());
    assert!(h.state().host.status.running);
}

fn save_preview_pattern() -> image::RgbaImage {
    // The outer colored strips mark every edge. The fields inside contain
    // one-pixel vertical and horizontal periods, plus thin isolated lines.
    const LETTERS: [[u8; 7]; 4] = [
        [14, 17, 17, 31, 17, 17, 17],
        [17, 27, 21, 21, 17, 17, 17],
        [31, 4, 4, 4, 4, 4, 31],
        [14, 17, 16, 23, 17, 17, 15],
    ];
    image::RgbaImage::from_fn(720, 568, |x, y| {
        let color = if x < 8 || x >= 712 {
            [248, 24, 24]
        } else if y < 8 || y >= 560 {
            [20, 248, 20]
        } else if y < 166 {
            [if x % 2 == 0 { 235 } else { 35 }; 3]
        } else if y < 328 {
            [if y % 2 == 0 { 235 } else { 35 }; 3]
        } else if y < 440 {
            if x % 13 == 0 || y % 13 == 0 {
                [248; 3]
            } else {
                [12; 3]
            }
        } else {
            let row = (y % 10) as usize;
            let column = x % 6;
            let letter = ((x / 6) % 4) as usize;
            if row < 7 && column < 5 && LETTERS[letter][row] & (16 >> column) != 0 {
                [250; 3]
            } else {
                [10; 3]
            }
        };
        image::Rgba([color[0], color[1], color[2], 255])
    })
}

#[test]
fn saved_preview_preserves_the_frame_and_integrates_source_pixels_at_display_scale() {
    use egui_kittest::kittest::Queryable;
    let (root, library) = library();
    let game = &library.games[0];
    let image = save_preview_pattern();
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let association = SaveAssociation {
        game_id: Some(game.manifest.id.clone()),
        ..Default::default()
    };
    let mut save = TestSave::synthetic(association, 0).unwrap();
    save.header.timestamp = 1_710_054_000;
    save.header.screenshot_png = png.into_inner();
    save.header.description = Some("Saved preview test".into());
    let path = common::persist_quicksave(game, &save.to_json().unwrap()).unwrap();
    let bytes = std::fs::read(&path).unwrap();

    let scene = || {
        let mut app = game_app(&root);
        app.player.native.saves = gui::game_library::saves(game).unwrap().entries;
        app.player.native.active_game = Some(game.clone());
        app
    };
    let captures = std::env::var_os("AMIGA_SAVE_PREVIEW_CAPTURE").map(PathBuf::from);
    if let Some(directory) = &captures {
        std::fs::create_dir_all(directory).unwrap();
        image.save(directory.join("original.png")).unwrap();
    }
    let mut observed = Vec::new();
    for (name, panel_width, dpi, zoom) in [
        ("narrow", 192.0, 1.0, 1.0),
        ("default", 220.0, 1.0, 1.0),
        ("wide", 321.0, 1.5, 1.15),
    ] {
        let viewport_size = egui::vec2(1280.0, 1160.0);
        let builder = || {
            egui_kittest::Harness::builder()
                .with_size(viewport_size)
                .with_pixels_per_point(dpi)
        };
        let prepare = |h: &mut egui_kittest::Harness<'_, EmulatorApp>| {
            h.ctx.set_zoom_factor(zoom);
            common::settle_harness(h);
            let viewport_width = h.ctx.content_rect().width();
            if name != "default" {
                h.get_by_label("Resize panel")
                    .set_value_accesskit(f64::from(panel_width / viewport_width));
                common::settle_harness(h);
            }
            let divider = h.get_by_label("Resize panel").rect().center().x;
            let measured = h.ctx.content_rect().right() - divider;
            assert!((measured - panel_width).abs() <= 1.0, "{name}: {measured}");
        };
        if let Some(directory) = &captures {
            let mut rendered = builder()
                .wgpu()
                .build_ui_state(common::show_full_viewport, scene());
            prepare(&mut rendered);
            rendered
                .render()
                .unwrap()
                .save(directory.join(format!("{name}-catalog.png")))
                .unwrap();
            let mut baseline = egui_kittest::Harness::<()>::builder()
                .with_size(viewport_size)
                .with_pixels_per_point(dpi)
                .wgpu()
                .build_ui(|ui| {
                    let id = ui.make_persistent_id("baseline-preview");
                    let texture = ui.data_mut(|data| data.get_temp::<egui::TextureHandle>(id));
                    let texture = texture.unwrap_or_else(|| {
                        let color =
                            egui::ColorImage::from_rgba_unmultiplied([720, 568], image.as_raw());
                        let texture = ui.ctx().load_texture(
                            "Original PNG",
                            color,
                            egui::TextureOptions::LINEAR,
                        );
                        ui.data_mut(|data| data.insert_temp(id, texture.clone()));
                        texture
                    });
                    ui.add(egui::Image::new(&texture).max_size(egui::vec2(110.0, 110.0)));
                });
            baseline.ctx.set_zoom_factor(zoom);
            baseline.run_steps(2);
            baseline
                .render()
                .unwrap()
                .save(directory.join(format!("{name}-baseline.png")))
                .unwrap();
        }
        let mut h = builder()
            .renderer(SavePreviewTexture::default())
            .build_ui_state(common::show_full_viewport, scene());
        prepare(&mut h);
        h.get_by_label("Quicksave");
        h.get_by_label("Saved preview test");
        let preview = h.render().unwrap();
        let (width, height) = (preview.width() as usize, preview.height() as usize);
        observed.push(width);
        let pixel = |x, y| preview.get_pixel(x as u32, y as u32).0;
        for (px, py) in [(0, height / 2), (width - 1, height / 2)] {
            let color = pixel(px, py);
            assert!(color[0] > 180 && color[1] < 80, "{name}: {color:?}");
        }
        for (px, py) in [(width / 2, 0), (width / 2, height - 1)] {
            let color = pixel(px, py);
            assert!(color[1] > 180 && color[0] < 80, "{name}: {color:?}");
        }
        for y in [height / 7, height * 2 / 5] {
            for x in width / 4..width * 3 / 4 {
                let intensity = pixel(x, y)[0];
                assert!(
                    (100..=170).contains(&intensity),
                    "{name}: {x},{y} = {intensity}"
                );
            }
        }
        let line_values: Vec<_> = (width / 4..width * 3 / 4)
            .map(|x| pixel(x, height * 7 / 10)[0])
            .collect();
        let minimum = line_values.iter().min().unwrap();
        let maximum = line_values.iter().max().unwrap();
        assert!(
            maximum - minimum >= 20 && (40..230).contains(maximum),
            "{name}: {minimum} to {maximum}"
        );
    }
    assert!(
        observed[0] < observed[1] && observed[1] < observed[2],
        "{observed:?}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let original = TestSave::from_bytes(&bytes).unwrap().header.screenshot_png;
    assert_eq!(
        image::load_from_memory(&original).unwrap().into_rgba8(),
        image
    );
}

#[derive(Default)]
struct SavePreviewTexture {
    observed: Option<(egui::TextureId, egui::ColorImage)>,
}

impl egui_kittest::TestRenderer for SavePreviewTexture {
    fn handle_delta(&mut self, delta: &mut egui::TexturesDelta) {
        for (id, upload) in common::texture_updates(delta) {
            let egui::ImageData::Color(image) = &upload.image;
            let [width, height] = image.resolution();
            if (140..720).contains(&width)
                && (height as f32 / width as f32 - 568.0 / 720.0).abs() < 0.008
            {
                self.observed = Some((*id, image.as_ref().clone()));
            }
        }
        delta.clear();
    }

    fn render(
        &mut self,
        ctx: &egui::Context,
        output: &egui::FullOutput,
    ) -> Result<image::RgbaImage, String> {
        let (id, image) = self
            .observed
            .as_ref()
            .ok_or("Missing reduced save thumbnail")?;
        let bounds = output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::Shape::Mesh(mesh) = &shape.shape {
                    if mesh.texture_id == *id {
                        let bounds = mesh.calc_bounds();
                        assert!(
                            bounds.left() >= shape.clip_rect.left() - 0.5
                                && bounds.right() <= shape.clip_rect.right() + 0.5,
                            "Thumbnail bounds {bounds:?} exceed the horizontal clip {:?}",
                            shape.clip_rect
                        );
                        return Some(bounds);
                    }
                }
                None
            })
            .ok_or("Missing painted save thumbnail")?;
        let [width, height] = image.resolution();
        assert!((bounds.width() * ctx.pixels_per_point() - width as f32).abs() <= 1.0);
        assert!((bounds.height() * ctx.pixels_per_point() - height as f32).abs() <= 1.0);
        let bytes = image
            .pixels()
            .iter()
            .flat_map(|pixel| pixel.to_srgba_unmultiplied())
            .collect();
        image::RgbaImage::from_raw(width as u32, height as u32, bytes)
            .ok_or_else(|| "Invalid thumbnail image".into())
    }
}
