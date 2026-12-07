#![allow(clippy::unwrap_used)]

mod common;
#[path = "common/preferences.rs"]
mod preferences;

use common::TestContext as _;
use eframe::Storage;
use gui::host_commands::{HostCommand, StudioCommand};
use gui::EmulatorApp;
use preferences::MemoryStorage;

#[test]
fn battery_offset_persists_separately_and_ui_refreshes_host_utc() {
    use eframe::App;
    let mut storage = MemoryStorage::new();
    let mut app = EmulatorApp::default();
    common::command(
        &mut app,
        HostCommand::LoadRtcBattery(rtc::RtcBattery {
            offset_seconds: -123,
        }),
    );
    let snapshot = common::snapshot_json(&mut app);
    app.save(&mut storage);
    let battery: rtc::RtcBattery = eframe::get_value(&storage, "rtc_battery").unwrap();
    assert_eq!(battery.offset_seconds, -123);
    let encoded = storage.get_string("rtc_battery").unwrap();
    assert!(!encoded.contains("timestamp"));
    assert!(!encoded.contains("registers"));
    let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
    context.storage = Some(&storage);
    let mut restarted = EmulatorApp::new(&context);
    common::settle(&mut restarted, &context.egui_ctx);
    assert_eq!(restarted.host.status.battery, battery);
    assert!(common::command(
        &mut restarted,
        HostCommand::RestorePlayer {
            media: gui::host_commands::RestoreMedia::default(),
            json: snapshot,
            game_id: None,
            ports: [
                save_state::launch::DeviceKind::Mouse,
                save_state::launch::DeviceKind::Joystick
            ],
            resume: false
        }
    )
    .value
    .is_ok());
    assert_eq!(restarted.host.status.battery, battery);
    // Model an old sample while the UI is paused, then refresh without stepping.
    common::command(&mut restarted, HostCommand::SupplyUtc(631152000));
    let before_cck = restarted.host.status.cck;
    let lower = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let _ = context
        .egui_ctx
        .run_test_ui(egui::RawInput::default(), |ui| restarted.update_ui(ui));
    common::command(&mut restarted, HostCommand::Studio(StudioCommand::ReadCpu));
    let upper = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!((lower - 123..=upper - 123).contains(&restarted.host.status.rtc_time));
    assert_eq!(restarted.host.status.cck, before_cck);
}
