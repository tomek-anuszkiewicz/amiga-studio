#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
#[path = "common/library_save.rs"]
mod library_save;
use async_channel::Sender;
use egui::{accesskit::Role, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::{
    kittest::{NodeT, Queryable},
    Harness,
};
use exchange::commands::{HostCommand, StudioCommand};
use exchange::machine_config::KICKSTART_ROM_SIZE;
use exchange::test_support::TestSave;
use gui::game_library::{add_start_state, GameLibrary, GameManifest, GameStartState, LibraryGame};
use gui::player::PlayerScreen;
use gui::{EmulatorApp, ViewMode};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

type PlayerHarness = Harness<'static, EmulatorApp>;

fn read_manifest(game: &LibraryGame) -> GameManifest {
    serde_json::from_slice(&fs::read(game.directory.join("game.json")).unwrap()).unwrap()
}

fn save_manifest(game: &LibraryGame) {
    fs::write(
        game.directory.join("game.json"),
        serde_json::to_vec(&game.manifest).unwrap(),
    )
    .unwrap();
}

fn state_file(game: &LibraryGame, entry: &GameStartState) -> PathBuf {
    game.directory
        .join(format!("initial_states/{}.json", entry.id))
}

fn add_state(game: &mut LibraryGame, suffix: &str, name: &str, bytes: Option<&[u8]>) {
    let entry = GameStartState {
        id: format!("start-{suffix}"),
        name: name.into(),
    };
    if let Some(bytes) = bytes {
        let path = state_file(game, &entry);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    game.manifest.start_states.push(entry);
    save_manifest(game);
}

fn test_rom() -> Vec<u8> {
    let mut rom = vec![0; KICKSTART_ROM_SIZE];
    rom[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    rom
}

fn fixture() -> (tempfile::TempDir, Vec<LibraryGame>) {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("kick.rom"), test_rom()).unwrap();
    for id in ["First game", "Other game"] {
        let directory = root.path().join(id);
        fs::create_dir_all(directory.join("disks")).unwrap();
        fs::write(directory.join("disks/disk.adf"), vec![0x11; 901_120]).unwrap();
        fs::write(
            directory.join("game.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": id, "title": id, "configuration": "standard",
                "disks": [{"id": "disk", "filename": "disk.adf"}],
                "mounted": ["disk", null, null, null],
                "custom": "keep"
            }))
            .unwrap(),
        )
        .unwrap();
    }
    let library = GameLibrary::discover(root.path()).unwrap();
    assert!(library.errors.is_empty(), "{:?}", library.errors);
    (root, library.games)
}

fn new_app(root: &Path) -> EmulatorApp {
    configure_app(EmulatorApp::default(), root)
}

fn configure_app(mut app: EmulatorApp, root: &Path) -> EmulatorApp {
    app.set_view_mode(ViewMode::ScreenOnly);
    app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
    app.player.catalog.configurations[0].launch.drives[1] = true;
    let mut contents = serde_json::to_value(&app.player.catalog).unwrap();
    contents.as_object_mut().unwrap().remove("selected");
    fs::write(root.join("configurations.json"), contents.to_string()).unwrap();
    app.player.native.library_root = Some(root.to_path_buf());
    app.player.native.library = GameLibrary::discover(root).unwrap();
    app
}

fn harness(app: EmulatorApp) -> PlayerHarness {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 1000.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut h);
    h
}

fn click(h: &mut PlayerHarness, label: &str) {
    h.get_by_label(label).click_accesskit();
    common::settle_harness(h);
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "The player did not reach the expected state"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn library_game(h: &mut PlayerHarness, name: &str) {
    click(h, name);
    wait_until(|| {
        h.step();
        h.query_by_label("Edit game")
            .is_some_and(|button| !button.accesskit_node().is_disabled())
            && h.query_by_label("Reading saved progress…").is_none()
    });
}

fn name_entry(h: &mut PlayerHarness, name: &str) {
    h.get_by_role_and_label(Role::TextInput, "Start state name")
        .set_text_value_accesskit(name);
    common::settle_harness(h);
}

fn set_d7(app: &mut EmulatorApp, value: u32) {
    common::edit_fixture(
        app,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: exchange::commands::EditRegister::D(7),
            value,
        }),
    )
    .value
    .unwrap();
}

fn paused_game(root: &Path, game: &LibraryGame) -> EmulatorApp {
    let mut app = new_app(root);
    app.start_library_game(game.clone(), None);
    let ctx = egui::Context::default();
    common::settle(&mut app, &ctx);
    assert_eq!(app.player.screen, PlayerScreen::Session);
    assert!(app.host.status.running);
    common::command(&mut app, HostCommand::Pause).value.unwrap();
    common::wait(&mut app, &ctx, |app| !app.host.status.running);
    app
}

fn snapshot_with_time(app: &mut EmulatorApp, time: u64, marker: u32) -> TestSave {
    set_d7(app, marker);
    let mut saved = TestSave::from_json(&common::snapshot_json(app)).unwrap();
    saved.header.timestamp = time;
    saved
}

fn promote(h: &mut PlayerHarness, row: usize, name: &str) {
    h.get_all_by_label("Add to start states")
        .nth(row)
        .unwrap()
        .click_accesskit();
    common::settle_harness(h);
    name_entry(h, name);
    confirm_failed_promotion(h);
}

fn confirm_failed_promotion(h: &mut PlayerHarness) {
    click(h, "Add start state");
    wait_until(|| {
        h.step();
        h.query_all_by(|node| {
            node.value()
                .is_some_and(|text| text.contains("Could not save the start state"))
        })
        .next()
        .is_some()
    });
}

fn save_fixture() -> (tempfile::TempDir, LibraryGame) {
    let root = tempfile::tempdir().unwrap();
    let mut draft = gui::library_edit::GameDraft::new("standard".into());
    draft.name = "Start state game".into();
    let game = draft
        .save(root.path(), [true, false, false, false])
        .unwrap()
        .game;
    (root, game)
}

fn assert_promoted_source(quicksave: bool, name: &str) {
    let (_root, game) = save_fixture();
    let mut save = library_save::prepared_save(&game.manifest.id, test_rom(), 0);
    save.header.timestamp = 10;
    let quick_bytes = save.to_json_pretty().unwrap();
    let quick = common::persist_quicksave(&game, &quick_bytes).unwrap();
    save.header.timestamp = 20;
    let ordinary_bytes = save.to_json().unwrap();
    let ordinary = common::persist_save(&game, &ordinary_bytes).unwrap();
    let (source, expected) = if quicksave {
        (&quick, &quick_bytes)
    } else {
        (&ordinary, &ordinary_bytes)
    };

    let published = add_start_state(
        &game.directory,
        &game.manifest.id,
        source,
        quicksave,
        name.into(),
    )
    .unwrap();
    let manifest = read_manifest(&game);
    assert_eq!(manifest.start_states, published.start_states);
    let [entry] = manifest.start_states.as_slice() else {
        panic!("Expected one published start state");
    };
    assert_eq!(entry.name, name);
    assert_eq!(
        fs::read(state_file(&game, entry)).unwrap(),
        expected.as_bytes()
    );
    assert_eq!(
        fs::read_dir(game.directory.join("initial_states"))
            .unwrap()
            .count(),
        1
    );
    assert_eq!(fs::read(ordinary).unwrap(), ordinary_bytes.as_bytes());
    assert_eq!(fs::read(quick).unwrap(), quick_bytes.as_bytes());
}

#[test]
fn promotion_copies_the_selected_ordinary_save_under_the_supplied_name() {
    assert_promoted_source(false, "Menu");
}

#[test]
fn promotion_copies_the_designated_quicksave_under_the_supplied_name() {
    assert_promoted_source(true, "Level 1");
}

#[test]
fn promotion_failures_and_unavailable_start_states_preserve_the_live_game_and_healthy_siblings() {
    let (root, mut games) = fixture();
    let mut app = paused_game(root.path(), &games[0]);
    let game = &mut games[0];
    let saved = snapshot_with_time(&mut app, 10, 0x1234);
    let json = saved.to_json().unwrap();
    let source = common::persist_save(game, &json).unwrap();
    fs::write(source.with_file_name("broken.json"), b"corrupt save").unwrap();
    let mut foreign = saved;
    foreign.header.association.game_id = Some("Other game".into());
    let foreign = foreign.to_json().unwrap();
    set_d7(&mut app, 0x4321);
    let before = common::snapshot(&mut app);
    let mut h = harness(app);
    click(&mut h, "Library");
    library_game(&mut h, "First game");
    assert_eq!(h.get_all_by_label("Add to start states").count(), 1);

    let manifest_path = game.directory.join("game.json");
    let baseline = fs::read(&manifest_path).unwrap();
    let assets = game.directory.join("initial_states");
    fs::write(&assets, b"blocked").unwrap();
    promote(&mut h, 0, "Intro");
    assert_eq!(fs::read(&manifest_path).unwrap(), baseline);
    assert_eq!(fs::read(&assets).unwrap(), b"blocked");
    fs::remove_file(&assets).unwrap();

    let manifest_blocker = game.directory.join("game.json.pending");
    fs::write(&manifest_blocker, b"blocked").unwrap();
    confirm_failed_promotion(&mut h);
    assert_eq!(fs::read(&manifest_path).unwrap(), baseline);
    assert_eq!(fs::read(&manifest_blocker).unwrap(), b"blocked");
    assert_eq!(fs::read_dir(&assets).unwrap().count(), 0);
    fs::remove_file(&manifest_blocker).unwrap();

    fs::write(&source, foreign.as_bytes()).unwrap();
    confirm_failed_promotion(&mut h);
    assert_eq!(fs::read(&manifest_path).unwrap(), baseline);
    assert_eq!(fs::read(&source).unwrap(), foreign.as_bytes());
    fs::remove_file(&source).unwrap();
    confirm_failed_promotion(&mut h);
    assert_eq!(fs::read(&manifest_path).unwrap(), baseline);
    assert_eq!(fs::read_dir(&assets).unwrap().count(), 0);
    assert_eq!(common::snapshot(h.state_mut()), before);
    click(&mut h, "Cancel");

    add_state(game, "0000000000000001", "Missing", None);
    add_state(
        game,
        "0000000000000002",
        "Foreign",
        Some(foreign.as_bytes()),
    );
    add_state(
        game,
        "0000000000000003",
        "Corrupt",
        Some(b"broken snapshot"),
    );
    add_state(game, "0000000000000004", "Healthy", Some(json.as_bytes()));
    let mut incompatible: serde_json::Value = serde_json::from_str(&json).unwrap();
    incompatible["state"]["physical_memory"]["chip_ram"] = serde_json::json!([1, 2]);
    let incompatible = serde_json::to_vec(&incompatible).unwrap();
    fs::write(&source, &incompatible).unwrap();
    game.manifest = add_start_state(
        &game.directory,
        &game.manifest.id,
        &source,
        false,
        "Old".into(),
    )
    .unwrap();
    let promoted = game.manifest.start_states.last().unwrap();
    assert_eq!(fs::read(state_file(game, promoted)).unwrap(), incompatible);
    wait_until(|| {
        h.step();
        h.query_by_label("Load Healthy")
            .is_some_and(|button| !button.accesskit_node().is_disabled())
    });
    for label in ["Load Missing", "Load Foreign", "Load Corrupt"] {
        assert!(
            h.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    assert!(!h
        .get_by_label("Load Healthy")
        .accesskit_node()
        .is_disabled());
    assert!(!h.get_by_label("Start game").accesskit_node().is_disabled());
    assert!(h
        .query_all_by(|node| node
            .value()
            .is_some_and(|value| value.contains("another game")))
        .next()
        .is_some());

    let generation = h.state().host.status.generation;
    assert!(!h.get_by_label("Load Old").accesskit_node().is_disabled());
    click(&mut h, "Load Old");
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    let error = h.state().file_error.as_deref().unwrap();
    assert!(error.contains("invalid type: sequence"), "{error}");
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(common::snapshot(h.state_mut()), before);
    click(&mut h, "OK");

    click(&mut h, "Load Healthy");
    common::wait_harness(&mut h, |app| app.host.status.generation > generation);
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk"));
    assert_eq!(common::snapshot(h.state_mut()).cpu().d_long(7), 0x1234);
}

#[test]
fn renaming_a_named_start_state_preserves_its_saved_machine_and_live_session() {
    let (root, mut games) = fixture();
    let game = &mut games[0];
    let mut app = paused_game(root.path(), game);
    let saved = snapshot_with_time(&mut app, 10, 0x1234).to_json().unwrap();
    add_state(game, "0000000000000001", "Intro", Some(saved.as_bytes()));
    let original = &game.manifest.start_states[0];
    let path = state_file(game, original);
    set_d7(&mut app, 0x4321);

    let mut h = harness(app);
    click(&mut h, "Library");
    library_game(&mut h, &game.manifest.title);
    let before = common::snapshot(h.state_mut());
    let generation = h.state().host.status.generation;

    wait_until(|| {
        h.step();
        h.query_by_label("Rename Intro").is_some()
    });
    click(&mut h, "Rename Intro");
    assert_eq!(
        h.get_by_role_and_label(Role::TextInput, "Start state name")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("Intro")
    );
    name_entry(&mut h, "Ready to play");
    click(&mut h, "Save name");

    assert_eq!(
        read_manifest(game).start_states,
        [GameStartState {
            id: original.id.clone(),
            name: "Ready to play".into(),
        }]
    );
    assert_eq!(fs::read(path).unwrap(), saved.as_bytes());
    assert!(h.query_by_label("Load Intro").is_none());
    assert!(!h
        .get_by_label("Load Ready to play")
        .accesskit_node()
        .is_disabled());

    click(&mut h, "Return to session");
    assert_eq!(h.state().player.screen, PlayerScreen::Session);
    assert_eq!(h.state().host.status.generation, generation);
    assert!(!h.state().host.status.running);
    assert_eq!(common::snapshot(h.state_mut()), before);
}

fn deletion_fixture() -> (
    tempfile::TempDir,
    LibraryGame,
    PlayerHarness,
    Sender<Duration>,
) {
    let (root, mut game) = save_fixture();
    let saved = library_save::prepared_save(&game.manifest.id, test_rom(), 0)
        .to_json()
        .unwrap();
    add_state(
        &mut game,
        "0000000000000001",
        "Intro",
        Some(saved.as_bytes()),
    );
    let (clock, updates) = async_channel::bounded(1);
    let start = Instant::now();
    let mut now = start;
    let app = EmulatorApp::with_start_state_deletion_clock(move || {
        if let Ok(elapsed) = updates.try_recv() {
            now = start + elapsed;
        }
        now
    });
    let mut app = configure_app(app, root.path());
    app.navigate_player(PlayerScreen::Library);
    let mut h = harness(app);
    library_game(&mut h, &game.manifest.title);
    h.input_mut().time = Some(100.0);
    h.step();
    (root, game, h, clock)
}

#[test]
fn named_deletion_survives_tab_navigation_and_only_removes_the_file_after_expiry() {
    let (_root, game, mut h, clock) = deletion_fixture();
    let path = state_file(&game, &game.manifest.start_states[0]);

    click(&mut h, "Delete Intro");
    h.get_by_label("Deleting Start state game / Intro in 10 s");
    assert!(h.get_by_label("Load Intro").accesskit_node().is_disabled());
    click(&mut h, "Configurations");
    assert_eq!(h.state().player.screen, PlayerScreen::Configuration);
    clock.try_send(Duration::from_secs(4)).unwrap();
    h.input_mut().time = Some(104.0);
    click(&mut h, "Library");
    assert_eq!(h.state().player.screen, PlayerScreen::Library);
    h.get_by_label("Deleting Start state game / Intro in 6 s");
    assert!(!h.get_by_label("Undo").accesskit_node().is_disabled());

    click(&mut h, "Undo");
    assert!(h.query_by_label("Undo").is_none());
    assert!(!h.get_by_label("Load Intro").accesskit_node().is_disabled());
    let second_delete = Duration::from_secs(12);
    clock.try_send(second_delete).unwrap();
    h.input_mut().time = Some(110.0);
    h.step();
    assert!(path.is_file());
    assert_eq!(
        read_manifest(&game).start_states,
        game.manifest.start_states
    );

    // The frame timestamp was sampled two seconds before the delete action.
    click(&mut h, "Delete Intro");
    clock
        .try_send(second_delete + Duration::from_millis(9_500))
        .unwrap();
    h.input_mut().time = Some(121.5);
    h.step();
    h.get_by_label("Deleting Start state game / Intro in 1 s");
    assert!(!h.get_by_label("Undo").accesskit_node().is_disabled());
    assert!(path.is_file());

    clock
        .try_send(second_delete + Duration::from_millis(10_250))
        .unwrap();
    h.input_mut().time = Some(122.25);
    h.step();
    assert!(!path.exists());
    assert!(read_manifest(&game).start_states.is_empty());
    assert!(h.query_by_label("Undo").is_none());
    assert!(h.query_by_label("Load Intro").is_none());
}

#[test]
fn named_deletion_can_be_undone_from_an_active_game_session() {
    let (root, game, mut h, clock) = deletion_fixture();
    fs::write(root.path().join("kick.rom"), test_rom()).unwrap();
    let path = state_file(&game, &game.manifest.start_states[0]);
    let original = fs::read(&path).unwrap();

    click(&mut h, "Start game");
    assert_eq!(h.state().player.screen, PlayerScreen::Session);
    assert!(h.state().host.status.running);
    let generation = h.state().host.status.generation;

    click(&mut h, "Library");
    assert_eq!(h.state().player.screen, PlayerScreen::Library);
    click(&mut h, "Delete Intro");
    h.get_by_label("Deleting Start state game / Intro in 10 s");

    clock.try_send(Duration::from_secs(4)).unwrap();
    h.input_mut().time = Some(104.0);
    click(&mut h, "Return to session");
    assert_eq!(h.state().player.screen, PlayerScreen::Session);
    assert_eq!(h.state().host.status.view, ViewMode::ScreenOnly);
    assert_eq!(h.state().host.status.generation, generation);
    let countdown = "Deleting Start state game / Intro in 6 s";
    h.get_by_label(countdown);
    let undo = h.get_by_role_and_label(Role::Button, "Undo");
    assert!(!undo.accesskit_node().is_disabled());
    undo.click_accesskit();
    common::settle_harness(&mut h);
    assert!(h.query_by_label(countdown).is_none());
    assert!(h.query_by_label("Undo").is_none());

    clock.try_send(Duration::from_secs(12)).unwrap();
    h.input_mut().time = Some(112.0);
    h.step();
    assert_eq!(
        read_manifest(&game).start_states,
        game.manifest.start_states
    );
    assert_eq!(fs::read(path).unwrap(), original);

    click(&mut h, "Library");
    assert!(!h.get_by_label("Load Intro").accesskit_node().is_disabled());
}

#[test]
fn closing_before_named_deletion_expires_keeps_the_file_and_entry() {
    let (_root, game, mut h, clock) = deletion_fixture();
    let path = state_file(&game, &game.manifest.start_states[0]);
    let original = fs::read(&path).unwrap();

    click(&mut h, "Delete Intro");
    clock.try_send(Duration::from_secs(3)).unwrap();
    h.step();
    h.get_by_label("Deleting Start state game / Intro in 7 s");
    assert!(!h.get_by_label("Undo").accesskit_node().is_disabled());
    h.input_mut()
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .events
        .push(ViewportEvent::Close);
    h.step();
    let commands = &h.output().viewport_output[&ViewportId::ROOT].commands;
    assert!(commands.contains(&ViewportCommand::CancelClose));
    if !commands.contains(&ViewportCommand::Close) {
        wait_until(|| {
            h.step();
            h.output().viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Close)
        });
    }
    assert!(h.state().host.status.shutdown);
    assert_eq!(
        read_manifest(&game).start_states,
        game.manifest.start_states
    );
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn named_state_with_missing_kickstart_reports_it_only_when_loaded() {
    let (root, mut games) = fixture();
    let game = &mut games[0];
    let mut app = paused_game(root.path(), game);
    let saved = snapshot_with_time(&mut app, 20, 42).to_json().unwrap();
    drop(app);
    add_state(game, "0000000000000001", "Intro", Some(saved.as_bytes()));

    let original = root.path().join("kick.rom");
    let replacement = root.path().join("replacement.rom");
    let mut other_rom = fs::read(&original).unwrap();
    other_rom[0x202] = 1;
    fs::write(&replacement, other_rom).unwrap();
    fs::remove_file(&original).unwrap();
    let mut app = new_app(root.path());
    app.player.catalog.configurations[0].launch.rom = "replacement.rom".into();
    let mut contents = serde_json::to_value(&app.player.catalog).unwrap();
    contents.as_object_mut().unwrap().remove("selected");
    fs::write(
        root.path().join("configurations.json"),
        contents.to_string(),
    )
    .unwrap();
    let mut h = harness(app);
    click(&mut h, "Library");
    library_game(&mut h, "First game");

    let generation = h.state().host.status.generation;
    assert!(!h.get_by_label("Load Intro").accesskit_node().is_disabled());
    assert!(h.state().file_error.is_none());
    click(&mut h, "Load Intro");
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    assert_eq!(
        h.state().file_error.as_deref(),
        Some("Kickstart ROM (kick.rom) content does not match the save")
    );
    h.get_by_label("File operation failed");
    assert_eq!(h.state().host.status.generation, generation);
    assert!(!h.state().host.status.running);
    assert_eq!(read_manifest(game).start_states, game.manifest.start_states);
    assert_eq!(
        fs::read(state_file(game, &game.manifest.start_states[0])).unwrap(),
        saved.as_bytes()
    );
}

#[test]
fn a_named_state_requires_the_profile_edit_before_the_player_loads_again() {
    let (root, mut games) = fixture();
    let mut app = paused_game(root.path(), &games[0]);
    let mut saved = snapshot_with_time(&mut app, 9, 0x3456);
    let live = common::snapshot(&mut app);
    let mut h = harness(app);
    click(&mut h, "Library");
    library_game(&mut h, "Other game");

    let game = &mut games[1];
    saved.header.association.game_id = Some(game.manifest.id.clone());
    game.manifest.configuration = "missing".into();
    add_state(
        game,
        "0000000000000001",
        "Intro",
        Some(saved.to_json().unwrap().as_bytes()),
    );
    wait_until(|| {
        h.step();
        h.query_by_label("Load Intro")
            .is_some_and(|button| !button.accesskit_node().is_disabled())
    });

    let generation = h.state().host.status.generation;
    click(&mut h, "Load Intro");
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    assert!(h
        .state()
        .file_error
        .as_ref()
        .unwrap()
        .contains("In Library, edit the game, select a configuration and save"));
    assert!(h.query_by_label("Replace current session?").is_none());
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(read_manifest(game).configuration, "missing");
    assert_eq!(common::snapshot(h.state_mut()), live);
    click(&mut h, "OK");

    click(&mut h, "Edit game");
    h.get_by_role_and_label(Role::ComboBox, "Configuration")
        .click();
    common::settle_harness(&mut h);
    h.get_by_role_and_label(Role::Button, "Standard A500")
        .click();
    common::settle_harness(&mut h);
    click(&mut h, "Save game");
    assert_eq!(read_manifest(game).configuration, "standard");
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(common::snapshot(h.state_mut()), live);
    click(&mut h, "Load Intro");
    common::wait_harness(&mut h, |app| app.host.status.generation > generation);
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert!(h.state().host.status.running);
    assert_eq!(h.state().player.mounted[0].as_deref(), Some("disk"));
    assert_eq!(read_manifest(game).configuration, "standard");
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
    click(&mut h, "Pause");
    common::wait_harness(&mut h, |app| !app.host.status.running);
    assert_eq!(common::snapshot(h.state_mut()).cpu().d_long(7), 0x3456);
}
