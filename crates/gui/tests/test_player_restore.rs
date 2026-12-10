#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used)]

mod common;

use exchange::commands::{HostCommand, RestoreMedia, StudioCommand};
use exchange::machine_config::DeviceKind;
use gui::EmulatorApp;

#[test]
fn stopped_owner_snapshot_restores_exact_machine_state() {
    let mut app = EmulatorApp::default();
    for _ in 0..100 {
        common::command(&mut app, HostCommand::Studio(StudioCommand::StepCck))
            .value
            .unwrap();
    }
    let json = common::snapshot_json(&mut app);
    let mut new_app = EmulatorApp::default();
    let restored = common::command(
        &mut new_app,
        HostCommand::RestorePlayer {
            show_game: false,
            json,
            media: RestoreMedia::default(),
            game_id: None,
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            resume: false,
        },
    );
    assert!(restored.value.is_ok(), "{:?}", restored.value);
    assert!(!restored.status.running);
    assert_eq!(app.host.status.cck, new_app.host.status.cck);
    assert_eq!(common::snapshot(&mut app), common::snapshot(&mut new_app));
}
