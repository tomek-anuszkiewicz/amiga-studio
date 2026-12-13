//! The native package builder uses its production paths.

#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use exchange::commands::{HostCommand, RestoreMedia};
use exchange::machine_config::{DeviceKind, MachineConfig};
use exchange::media::{MachineSetup, SourceImage};
use exchange::save_metadata::SaveAssociation;
use exchange::test_support::TestSave;
use gui::disk_storage::{disk_file, prepare_disk};
use gui::game_library::GameLibrary;
use gui::library_edit::GameDraft;
use gui::player_config::{ConfigurationCatalog, JoystickMapping, NamedConfiguration};
use gui::EmulatorApp;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

const START_ID: &str = "start-0123456789abcdef";
const FRAME_MAGIC: &[u8] = b"AMIGAGAME\x01";
const DEMO_LIBRARY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/browser_demo/library"
);

fn demo_media() -> (Vec<u8>, Vec<u8>) {
    let library = Path::new(DEMO_LIBRARY);
    (
        fs::read(library.join("kickstarts/Disk Patrol.rom")).unwrap(),
        fs::read(library.join("Disk Patrol/disks/Disk Patrol Board.adf")).unwrap(),
    )
}

struct Fixture {
    _temporary: TempDir,
    game: PathBuf,
    library: PathBuf,
    output: PathBuf,
    receipt: PathBuf,
    rom: Vec<u8>,
    disk: Vec<u8>,
}

impl Fixture {
    fn new() -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let (rom, disk) = demo_media();
        let library = temporary.path().join("Library with spaces");
        let game = library.join("Packaged title");
        fs::create_dir_all(library.join("kickstarts")).unwrap();
        fs::create_dir_all(game.join("disks")).unwrap();
        fs::create_dir_all(game.join("initial_states")).unwrap();
        fs::create_dir_all(game.join("saves")).unwrap();
        fs::write(library.join("kickstarts/demo.rom"), &rom).unwrap();
        fs::write(game.join("disks/board.adf"), &disk).unwrap();
        fs::write(
            game.join("description.txt"),
            "A board from the selected Library.",
        )
        .unwrap();
        fs::write(game.join("saves/personal.json"), "private ordinary save").unwrap();
        fs::write(game.join("saves/.quicksave"), "private quick slot").unwrap();
        fs::write(game.join("saves/.autosave"), "private auto slot").unwrap();
        fs::write(game.join("legacy.json"), "legacy startup snapshot").unwrap();

        let mut catalog = ConfigurationCatalog::default();
        let configuration = catalog.configurations.first_mut().unwrap();
        configuration.launch.rom = "kickstarts/demo.rom".into();
        configuration.launch.drives[1] = true;
        configuration.controls.host.frontend.release = "Escape".into();
        configuration.controls.host.frontend.save = "F11".into();
        configuration.controls.host.frontend.load = "F12".into();
        write_json(
            &library.join("configurations.json"),
            &json!({"configurations": catalog.configurations, "mappings": catalog.mappings}),
        );

        image::RgbaImage::from_pixel(1, 1, image::Rgba([4, 17, 99, 255]))
            .save(game.join("cover.png"))
            .unwrap();
        let output = temporary.path().join("game.frame");
        let receipt = temporary.path().join("build receipt.json");
        let fixture = Self {
            _temporary: temporary,
            game,
            library,
            output,
            receipt,
            rom,
            disk,
        };
        fixture.manifest(fixture.manifest_value());
        fixture
    }

    fn manifest_value(&self) -> Value {
        json!({
            "id": "test-game",
            "title": "Packaged title",
            "configuration": "standard",
            "disks": [{
                "id": "board",
                "filename": "board.adf",
                "allow_writing": true
            }],
            "mounted": ["board", null, null, null],
            "description": "description.txt"
        })
    }

    fn manifest(&self, manifest: Value) {
        write_json(&self.game.join("game.json"), &manifest);
    }

    fn start_state(&self, game: &str, disk: &str, rom: Vec<u8>) -> Vec<u8> {
        let mut manifest = self.manifest_value();
        manifest["start_states"] = json!([{"id": START_ID, "name": "At the board"}]);
        self.manifest(manifest);
        let association = SaveAssociation {
            game_id: Some(game.into()),
            mounted: [Some(disk.into()), None, None, None],
        };
        let state = TestSave::prepare(setup(rom, self.disk.clone()), association, 0).unwrap();
        let bytes = state.to_json().unwrap().into_bytes();
        fs::write(
            self.game.join(format!("initial_states/{START_ID}.json")),
            &bytes,
        )
        .unwrap();
        bytes
    }

    fn build(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_browser-package"))
            .args([&self.game, &self.output, &self.receipt])
            .output()
            .unwrap()
    }

    fn assert_start_copied_and_rejected_on_load(&self, bytes: &[u8], cause: &str) {
        let output = self.build();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let package = fs::read(&self.output).unwrap();
        let mut contents = package.strip_prefix(FRAME_MAGIC).unwrap();
        let _manifest = segment(&mut contents);
        let rom = segment(&mut contents);
        let disk = segment(&mut contents);
        let start = segment(&mut contents);
        assert_eq!(rom, self.rom);
        assert_eq!(disk, self.disk);
        assert_eq!(start, bytes);
        assert_eq!(
            segment(&mut contents),
            fs::read(self.game.join("cover.png")).unwrap()
        );
        assert!(contents.is_empty());
        assert!(self.receipt.is_file());

        let mut app = EmulatorApp::default();
        let live = common::snapshot(&mut app);
        let generation = app.host.status.generation;
        let reply = common::command(
            &mut app,
            HostCommand::RestorePlayer {
                show_game: false,
                json: String::from_utf8(start.to_vec()).unwrap(),
                game_id: Some("test-game".into()),
                ports: [DeviceKind::Mouse, DeviceKind::Joystick],
                resume: false,
                media: RestoreMedia {
                    roms: vec![SourceImage {
                        name: Some("demo.rom".into()),
                        bytes: rom.to_vec(),
                    }],
                    disk_files: vec![(
                        "board".into(),
                        disk_file(self.game.join("disks/board.adf")),
                    )],
                    ..Default::default()
                },
            },
        );
        let error = reply.value.unwrap_err();
        assert!(error.contains(cause), "Expected {cause:?}, got {error:?}");
        assert_eq!(reply.status.generation, generation);
        assert_eq!(common::snapshot(&mut app), live);
    }

    fn assert_rejected(&self, cause: &str) {
        let output = self.build();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{error}");
        assert!(error.contains(cause), "Expected {cause:?}, got {error:?}");
        assert!(!self.output.exists());
        assert!(!self.receipt.exists());
    }
}

fn write_json(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

fn setup(rom: Vec<u8>, disk: Vec<u8>) -> MachineSetup {
    let config = MachineConfig::default();
    MachineSetup {
        config,
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true, true, false, false],
        rom,
        disks: [
            Some(prepare_disk(&disk, config.video, None).unwrap()),
            None,
            None,
            None,
        ],
    }
}

fn segment<'a>(input: &mut &'a [u8]) -> &'a [u8] {
    let (length, rest) = input.split_at(4);
    let count = u32::from_le_bytes(length.try_into().unwrap()) as usize;
    let (segment, remainder) = rest.split_at(count);
    *input = remainder;
    segment
}

#[test]
fn first_entries_in_independent_libraries_keep_distinct_package_identities_after_editing() {
    let temporary = tempfile::tempdir().unwrap();
    let (rom, _) = demo_media();
    let mut catalog = ConfigurationCatalog::default();
    catalog.configurations[0].launch.rom = "kickstarts/demo.rom".into();
    let config = json!({"configurations": catalog.configurations, "mappings": catalog.mappings});
    let create_first_game = |name| {
        let root = temporary.path().join(name);
        fs::create_dir_all(root.join("kickstarts")).unwrap();
        fs::write(root.join("kickstarts/demo.rom"), &rom).unwrap();
        write_json(&root.join("configurations.json"), &config);
        let mut draft = GameDraft::new("standard".into());
        draft.name = "Same title".into();
        let game = draft.save(&root, [true; 4]).unwrap().game;
        (root, game)
    };
    let (first_root, first) = create_first_game("First library");
    let (_, second) = create_first_game("Second library");
    assert_ne!(first.manifest.id, second.manifest.id);

    let package_id = |directory: &Path| {
        let output = temporary.path().join("game.frame");
        gui::write_browser_package(directory, &output, None).unwrap();
        let package = fs::read(output).unwrap();
        let mut contents = package.strip_prefix(FRAME_MAGIC).unwrap();
        let manifest: Value = serde_json::from_slice(segment(&mut contents)).unwrap();
        manifest["id"].as_str().unwrap().to_owned()
    };
    assert_eq!(package_id(&first.directory), first.manifest.id);
    assert_eq!(package_id(&second.directory), second.manifest.id);

    let reopened = GameLibrary::discover(&first_root).unwrap().games.remove(0);
    assert_eq!(reopened.manifest.id, first.manifest.id);
    let mut edit = GameDraft::edit(reopened);
    edit.name = "New title".into();
    let edited = edit.save(&first_root, [true; 4]).unwrap().game;
    assert_eq!(edited.manifest.id, first.manifest.id);
    assert_eq!(package_id(&edited.directory), first.manifest.id);
}

#[test]
fn demo_library_packages_disk_patrol_with_its_original_controls_and_media() {
    let temporary = tempfile::tempdir().unwrap();
    let output = temporary.path().join("game.frame");
    let game = Path::new(DEMO_LIBRARY).join("Disk Patrol");
    let result = Command::new(env!("CARGO_BIN_EXE_browser-package"))
        .args([&game, &output])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );

    let package = fs::read(output).unwrap();
    let mut contents = package.strip_prefix(FRAME_MAGIC).unwrap();
    let manifest: Value = serde_json::from_slice(segment(&mut contents)).unwrap();
    let mut configuration = NamedConfiguration::default();
    configuration.launch.rom = "Disk Patrol.rom".into();
    let mut arrows = JoystickMapping::default();
    arrows.keys[4] = 0x40; // Amiga Space key.
    assert_eq!(
        manifest,
        json!({
            "id": "amiga-disk-patrol",
            "title": "Disk Patrol",
            "configuration": configuration,
            "mappings": [arrows],
            "disks": [{"id": "board", "filename": "Disk Patrol Board.adf", "allow_writing": false}],
            "mounted": ["board", null, null, null],
            "start_states": [],
            "has_artwork": false,
            "description": "Move with the arrow keys and press Space to fire."
        })
    );
    let (rom, disk) = demo_media();
    assert_eq!(segment(&mut contents), rom);
    assert_eq!(segment(&mut contents), disk);
    assert!(contents.is_empty());
}

#[test]
fn package_includes_ordered_library_assets_and_keeps_browser_warning_bindings() {
    let fixture = Fixture::new();
    let state = fixture.start_state("test-game", "board", fixture.rom.clone());
    let output = fixture.build();
    let warnings = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{warnings}");
    for (key, action) in [
        ("Esc", "Release mouse"),
        ("F5", "Pause / Resume"),
        ("F11", "Quick save"),
        ("F12", "Quick load"),
    ] {
        assert!(
            warnings.lines().any(|line| line.contains(key)
                && line.contains(action)
                && line.contains("may conflict")
                && line.contains("Try this binding")),
            "Missing {key} warning in {warnings}"
        );
    }

    let package = fs::read(&fixture.output).unwrap();
    let mut contents = package.strip_prefix(FRAME_MAGIC).unwrap();
    let manifest: Value = serde_json::from_slice(segment(&mut contents)).unwrap();
    assert_eq!(manifest["title"], "Packaged title");
    assert_eq!(manifest["id"], "test-game");
    assert_eq!(
        manifest["description"],
        "A board from the selected Library."
    );
    assert_eq!(
        manifest["disks"],
        json!([{"id":"board","filename":"board.adf","allow_writing":true}])
    );
    assert_eq!(manifest["mounted"], json!(["board", null, null, null]));
    assert_eq!(
        manifest["start_states"],
        json!([{"id":START_ID,"name":"At the board"}])
    );
    let configuration: NamedConfiguration =
        serde_json::from_value(manifest["configuration"].clone()).unwrap();
    assert_eq!(configuration.launch.rom, "demo.rom");
    assert_eq!(configuration.launch.drives, [true, true, false, false]);
    let keys = configuration.controls.host.frontend;
    assert_eq!(
        [keys.release, keys.pause, keys.save, keys.load],
        ["Escape", "F5", "F11", "F12"]
    );
    assert_eq!(segment(&mut contents), fixture.rom);
    assert_eq!(segment(&mut contents), fixture.disk);
    assert_eq!(segment(&mut contents), state);
    assert_eq!(
        segment(&mut contents),
        fs::read(fixture.game.join("cover.png")).unwrap()
    );
    assert!(
        contents.is_empty(),
        "Personal and legacy saves must stay out of the package"
    );
}

#[test]
fn packaging_accepts_f12_for_the_player_and_checks_conflicting_bindings() {
    let fixture = Fixture::new();
    let catalog = ConfigurationCatalog::default();
    let mut profile = catalog.selected().unwrap().clone();
    profile.launch.rom = "kickstarts/demo.rom".into();
    profile.controls.host.frontend.pause = "F12".into();
    assert!(catalog.validate(&profile).unwrap_err().contains("reserved"));

    let write_profile = |profile: &NamedConfiguration| {
        write_json(
            &fixture.library.join("configurations.json"),
            &json!({"configurations": [profile], "mappings": catalog.mappings}),
        );
    };
    let assert_package_binding = |key| {
        let output = fixture.build();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let package = fs::read(&fixture.output).unwrap();
        let mut contents = package.strip_prefix(FRAME_MAGIC).unwrap();
        let manifest: Value = serde_json::from_slice(segment(&mut contents)).unwrap();
        let packaged: NamedConfiguration =
            serde_json::from_value(manifest["configuration"].clone()).unwrap();
        assert_eq!(packaged.controls.host.frontend.pause, key);
    };
    write_profile(&profile);
    assert_package_binding("F12");
    fs::remove_file(&fixture.output).unwrap();
    fs::remove_file(&fixture.receipt).unwrap();

    profile
        .controls
        .host
        .keyboard
        .push((gui::host_keys::HostKey::Position("F12".into()), 0x20));
    write_profile(&profile);
    fixture.assert_rejected("keyboard override");
    profile.controls.host.frontend.pause = "F5".into();
    write_profile(&profile);
    assert_package_binding("F5");
}

#[test]
fn missing_and_invalid_declared_assets_fail_with_their_identity() {
    let fixture = Fixture::new();
    fs::remove_file(fixture.library.join("kickstarts/demo.rom")).unwrap();
    fixture.assert_rejected("demo.rom");
    fs::write(fixture.library.join("kickstarts/demo.rom"), [1, 2, 3]).unwrap();
    fixture.assert_rejected("expected 262144 bytes");
    fs::write(fixture.library.join("kickstarts/demo.rom"), &fixture.rom).unwrap();
    fs::write(fixture.game.join("disks/board.adf"), [1, 2, 3]).unwrap();
    fixture.assert_rejected("Disk board (board.adf) is invalid");
    fs::write(fixture.game.join("disks/board.adf"), &fixture.disk).unwrap();
    fs::write(fixture.game.join("cover.png"), "invalid image").unwrap();
    fixture.assert_rejected("Cover");
    fs::remove_file(fixture.game.join("cover.png")).unwrap();
    fs::remove_file(fixture.game.join("description.txt")).unwrap();
    fixture.assert_rejected("Description description.txt");
}

#[test]
fn the_package_rejects_duplicate_startup_disks_and_accepts_distinct_disks() {
    let fixture = Fixture::new();
    let mut manifest = fixture.manifest_value();
    manifest["mounted"] = json!(["board", "board", null, null]);
    for allow_writing in [false, true] {
        manifest["disks"][0]["allow_writing"] = allow_writing.into();
        fixture.manifest(manifest.clone());
        fixture.assert_rejected("Disk board.adf is assigned to both DF0 and DF1");
    }

    let mut other_disk = fixture.disk.clone();
    other_disk[0] ^= 0x80;
    fs::write(fixture.game.join("disks/other.adf"), &other_disk).unwrap();
    manifest["disks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"other", "filename":"other.adf"}));
    manifest["mounted"][1] = "other".into();
    fixture.manifest(manifest);
    let output = fixture.build();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let package = fs::read(&fixture.output).unwrap();
    let mut contents = package.strip_prefix(FRAME_MAGIC).unwrap();
    let packaged: Value = serde_json::from_slice(segment(&mut contents)).unwrap();
    assert_eq!(packaged["mounted"], json!(["board", "other", null, null]));
    assert_eq!(segment(&mut contents), fixture.rom);
    assert_eq!(segment(&mut contents), fixture.disk);
    assert_eq!(segment(&mut contents), other_disk);
}

#[test]
fn a_named_start_with_a_duplicate_disk_is_copied_but_rejected_on_load() {
    let fixture = Fixture::new();
    let mut manifest = fixture.manifest_value();
    manifest["start_states"] = json!([{"id": START_ID, "name": "At the board"}]);
    fixture.manifest(manifest);
    let mut setup = setup(fixture.rom.clone(), fixture.disk.clone());
    setup.disks[1] = Some(prepare_disk(&fixture.disk, setup.config.video, None).unwrap());
    let association = SaveAssociation {
        game_id: Some("test-game".into()),
        mounted: [Some("board".into()), Some("board".into()), None, None],
    };
    let state = TestSave::prepare(setup, association, 0).unwrap();
    let bytes = state.to_json().unwrap().into_bytes();
    fs::write(
        fixture.game.join(format!("initial_states/{START_ID}.json")),
        &bytes,
    )
    .unwrap();
    fixture.assert_start_copied_and_rejected_on_load(&bytes, "both DF0 and DF1");
}

#[test]
fn invalid_manifests_fail_packaging_and_invalid_start_states_fail_on_load() {
    let fixture = Fixture::new();
    let mut manifest = fixture.manifest_value();
    manifest["configuration"] = json!("missing profile");
    fixture.manifest(manifest);
    fixture.assert_rejected("Unknown game configuration");

    let mut manifest = fixture.manifest_value();
    manifest["mounted"] = json!([null, null, "board", null]);
    fixture.manifest(manifest);
    fixture.assert_rejected("Startup DF2 is disconnected");

    let mut manifest = fixture.manifest_value();
    let disk = manifest["disks"][0].clone();
    manifest["disks"].as_array_mut().unwrap().push(disk);
    fixture.manifest(manifest);
    fixture.assert_rejected("Disk IDs must be nonempty and unique");

    let start = fixture.game.join(format!("initial_states/{START_ID}.json"));
    let bytes = fixture.start_state("another game", "board", fixture.rom.clone());
    fs::remove_file(&start).unwrap();
    fixture.assert_rejected("At the board");
    fs::write(&start, &bytes).unwrap();
    fixture.assert_start_copied_and_rejected_on_load(&bytes, "belongs to a different game");

    let bytes = fixture.start_state("test-game", "another disk", fixture.rom.clone());
    fixture.assert_start_copied_and_rejected_on_load(
        &bytes,
        "Disk source another disk for DF0 is unavailable: The Library disk is unavailable",
    );
    let mut wrong_rom = fixture.rom.clone();
    wrong_rom[0x1000] ^= 0x80;
    let bytes = fixture.start_state("test-game", "board", wrong_rom);
    fixture.assert_start_copied_and_rejected_on_load(&bytes, "Kickstart ROM");
    fs::write(&start, b"{").unwrap();
    fixture.assert_start_copied_and_rejected_on_load(b"{", "EOF");
}
