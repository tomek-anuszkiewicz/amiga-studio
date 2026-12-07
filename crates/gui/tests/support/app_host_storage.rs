use super::{AppHost, MachineOwner, StorageFailure, ViewMode, HOST_RETRY_DELAY};
use crate::host_commands::StorageOutcome;
use crate::player::PlayerScreen;
use crate::EmulatorApp;
use egui_kittest::{kittest::Queryable, Harness};
use std::io;
use std::time::{Duration, Instant};

fn paused_game() -> EmulatorApp {
    let owner = MachineOwner::from_debugger(debugger::DebuggerSession::new(), ViewMode::ScreenOnly);
    let mut app = EmulatorApp::default();
    *app.host = AppHost::new(owner);
    app.view_mode = ViewMode::ScreenOnly;
    app.player.screen = PlayerScreen::Session;
    app
}

fn game_harness(app: EmulatorApp) -> Harness<'static, EmulatorApp> {
    Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(|ui, app| app.update_ui(ui), app)
}

fn wait(harness: &mut Harness<'_, EmulatorApp>, ready: impl Fn(&EmulatorApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready(harness.state()) {
        assert!(Instant::now() < deadline, "GUI did not settle");
        harness.step();
        std::thread::sleep(HOST_RETRY_DELAY);
    }
    harness.step();
}

fn recording_failure(number: usize) -> StorageFailure {
    StorageFailure {
        drive: Some(number % 2),
        medium: Some(format!("Disk {number}.adf")),
        ..StorageFailure::unpublished("Publish disk recording", format!("Refusal {number}"))
    }
}

#[test]
fn owner_storage_reports_keep_the_latest_hundred_across_native_views() {
    let mut app = paused_game();
    let owner = app.host.startup.as_mut().unwrap();
    for number in 0..112 {
        owner.report_storage_failure(recording_failure(number));
    }
    let mut harness = game_harness(app);
    wait(&mut harness, |app| {
        app.host.storage_reports.reports.len() == 100 && app.host.presented.is_some()
    });
    harness.get_by_label("Storage errors");
    harness.get_by_label("Refusal 12");
    assert!(harness.query_by_label("Refusal 11").is_none());
    let before = harness.state().host.status;
    let before_frame = harness.state().host.presented.unwrap();
    assert!(!before.running);

    // A separate batch arrives after the worker's reports have reached the GUI.
    for number in 112..119 {
        harness
            .state_mut()
            .record_storage_failure(recording_failure(number));
    }
    let expected: Vec<_> = (19..119).map(recording_failure).collect();
    for view in [ViewMode::Developer, ViewMode::ScreenOnly] {
        harness.state_mut().set_view_mode(view);
        wait(&mut harness, |app| {
            app.host.status.view == view && app.host.is_idle()
        });
        harness.get_by_label("Storage errors");
        harness.get_by_label("Refusal 19");
        let host = &harness.state().host;
        assert!(host.storage_reports.reports.iter().eq(expected.iter()));
        assert!(host.storage_reports.exhausted.is_none());
        assert_eq!(host.status.generation, before.generation);
        assert_eq!(host.status.cck, before.cck);
        assert!(!host.status.running);
    }
    let after_frame = harness.state().host.presented.unwrap();
    assert_eq!(after_frame.generation, before_frame.generation);
    assert_eq!(after_frame.field_number, before_frame.field_number);
    assert_eq!(after_frame.cck, before_frame.cck);
}

#[test]
fn reported_native_storage_full_prompts_once_then_shuts_down() {
    let mut harness = game_harness(paused_game());
    wait(&mut harness, |app| app.host.runtime.is_some());
    // Exercise classification and application routing with a controlled I/O result.
    let exhausted =
        |operation| StorageFailure::from_io(operation, io::ErrorKind::StorageFull.into());
    harness
        .state_mut()
        .record_storage_failure(exhausted("Save progress"));
    harness
        .state_mut()
        .record_storage_failure(exhausted("Write preferences"));

    wait(&mut harness, |app| app.host.status.storage_exhausted);
    harness.get_by_label("Storage space exhausted");
    harness.get_by_label("Save progress");
    assert!(harness.query_by_label("Write preferences").is_none());
    let app = harness.state();
    let failure = app.host.storage_reports.exhausted.as_ref().unwrap();
    assert_eq!(failure.outcome, StorageOutcome::NotPublished);
    assert!(app.host.storage_reports.reports.is_empty());
    assert!(!app.host.status.running);
    assert!(!app.closing);

    harness.get_by_label("OK").click_accesskit();
    wait(&mut harness, |app| app.close_ready);
    assert!(harness.state().host.status.shutdown);
    assert!(harness.state().file_error.is_none());
    assert!(harness.query_by_label("Storage space exhausted").is_none());
}
