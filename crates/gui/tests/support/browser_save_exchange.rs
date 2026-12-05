//! Native leg of the Chromium save exchange driven by browser_save_exchange.py.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(not(target_arch = "wasm32"))]
#[path = "../common/mod.rs"]
mod common;

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use egui_kittest::{kittest::Queryable, Harness};
    use gui::host_commands::{HostCommand, StudioCommand};
    use gui::player::PlayerScreen;
    use gui::{EditRegister, EmulatorApp, ViewMode};
    use std::path::{Path, PathBuf};

    let mut args = std::env::args_os().skip(1);
    let directory = PathBuf::from(args.next().expect("Missing browser fixture directory"));
    let edited_d7: u32 = args
        .next()
        .expect("Missing expected D7 value")
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(args.next().is_none(), "Unexpected save exchange input");

    let rom_path = directory.join("test.rom");
    let first_path = directory.join("first.adf");
    let second_path = directory.join("second.adf");
    let source_path = directory.join("browser.json");
    let original = std::fs::read(&source_path).unwrap();
    let saved = save_state::SaveState::from_bytes(&original).unwrap();
    let expected_header = saved.header.clone();
    let browser_json: serde_json::Value = serde_json::from_slice(&original).unwrap();
    assert!(browser_json["header"].get("version").is_none());
    assert_eq!(
        browser_json["state"]["floppy"]["drives"][0]["track_data"],
        serde_json::json!({ "locator": "second.adf" })
    );
    let browser_id = expected_header.association.mounted[0].as_deref().unwrap();
    assert!(browser_id.starts_with("browser-"), "{browser_id}");
    let sources = save_state::MediaSources {
        rom: Some(save_state::SourceImage {
            name: Some("test.rom".into()),
            bytes: std::fs::read(&rom_path).unwrap(),
        }),
        disks: [
            Some(save_state::SourceImage {
                name: Some("second.adf".into()),
                bytes: std::fs::read(&second_path).unwrap(),
            }),
            None,
            None,
            None,
        ],
    };
    let mut expected = saved.restore(&sources).unwrap();
    expected.keyboard.release_keys();
    expected.game_ports.release_controls();

    let mut app = EmulatorApp::default();
    let library = tempfile::tempdir_in(&directory).unwrap();
    app.player.desktop.library_root = Some(library.path().to_owned());
    app.navigate_player(PlayerScreen::Configuration);
    app.import_kickstart(&rom_path).unwrap();
    let ctx = egui::Context::default();
    app.load_setup_disk(0, &first_path);
    app.load_setup_disk(0, &second_path);
    // Boot with only the ROM so the saved disk reference must use setup sources.
    app.player.setup_mounted.fill(None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1024.0, 600.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut harness);
    common::choose_manual_kickstart(&mut harness, "test.rom");
    harness.get_by_label("Start").click_accesskit();
    common::wait_harness(&mut harness, |app| app.host.status.running);
    harness.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut harness, |app| !app.host.status.running);
    let mut app = std::mem::take(harness.state_mut());
    assert!(app.file_error.is_none(), "{:?}", app.file_error);
    let generation = app.host.status.generation;
    app.load_state_file(&source_path);
    common::settle(&mut app, &ctx);
    assert!(app.file_error.is_none(), "{:?}", app.file_error);
    assert_eq!(app.host.status.generation, generation + 1);
    assert_eq!(app.host.status.cck, expected.cck);
    assert!(!app.host.status.running);
    let mut expected_association = expected_header.association.clone();
    expected_association.mounted[0] = Some("manual-1".into());
    assert_ne!(expected_association.mounted[0].as_deref(), Some(browser_id));
    assert_eq!(app.player.mounted, expected_association.mounted);
    assert_eq!(common::snapshot(&mut app), *expected);

    let check_export =
        |app: &mut EmulatorApp, output: &Path, expected: &machine_loop::A500State| {
            assert!(!output.exists(), "Unexpected existing export at {output:?}");
            app.save_state_file(output);
            common::settle(app, &ctx);
            assert!(app.file_error.is_none(), "{:?}", app.file_error);
            let native_bytes = std::fs::read(output).unwrap();
            let reopened = save_state::SaveState::from_bytes(&native_bytes).unwrap();
            let native_json: serde_json::Value = serde_json::from_slice(&native_bytes).unwrap();
            assert!(native_json["header"].get("version").is_none());
            let reference = &native_json["state"]["floppy"]["drives"][0]["track_data"];
            let locator = Path::new(reference["locator"].as_str().unwrap());
            assert!(locator.is_absolute());
            assert_eq!(
                locator.canonicalize().unwrap(),
                second_path.canonicalize().unwrap()
            );
            assert_eq!(reference, &serde_json::json!({ "locator": locator }));
            assert_eq!(reopened.header.association, expected_association);
            assert_eq!(reopened.header.read_only, expected_header.read_only);
            assert_eq!(
                reopened.header.screenshot_png,
                expected_header.screenshot_png
            );
            assert_eq!(*reopened.restore(&sources).unwrap(), *expected);
        };
    check_export(
        &mut app,
        &directory.join("native-unchanged.json"),
        &expected,
    );

    // The disk-reading guest leaves D7 alone, including after the browser resumes it.
    assert_ne!(expected.cpu.d_long(7), edited_d7);
    app.set_view_mode(ViewMode::Developer);
    common::command(
        &mut app,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: EditRegister::D(7),
            value: edited_d7,
        }),
    )
    .value
    .unwrap();
    expected.cpu.set_d_long(7, edited_d7);
    assert_eq!(common::snapshot(&mut app), *expected);
    check_export(&mut app, &directory.join("native.json"), &expected);
    assert_eq!(std::fs::read(source_path).unwrap(), original);
}

#[cfg(target_arch = "wasm32")]
fn main() {}
