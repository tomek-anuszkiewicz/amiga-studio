use super::{AppHost, HostCommand, MachineOwner, StorageFailure, ViewMode, HOST_RETRY_DELAY};
use crate::host_commands::StorageOutcome;
use crate::player::PlayerScreen;
use crate::EmulatorApp;
use egui_kittest::{kittest::Queryable, Harness};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

fn paused_game() -> EmulatorApp {
    let mut session = debugger::DebuggerSession::new();
    let loaded = session.load_binary(0x1000, &[0x60, 0xfe], true);
    assert!(loaded.is_ok(), "Could not load the guest loop: {loaded:?}");
    let owner = MachineOwner::from_debugger(session, ViewMode::ScreenOnly);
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

fn close(harness: &mut Harness<'_, EmulatorApp>) -> Result<(), &'static str> {
    let viewport = harness
        .input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .ok_or("The harness has no root viewport")?;
    viewport.events.push(egui::ViewportEvent::Close);
    wait(harness, |app| app.close_ready);
    assert!(harness.state().host.status.shutdown);
    Ok(())
}

fn read_log(directory: &Path) -> io::Result<Vec<String>> {
    let contents = std::fs::read_to_string(directory.join("floppy-errors.log"))?;
    Ok(contents.lines().map(str::to_owned).collect())
}

fn log_line(number: usize) -> String {
    format!(
        "Publish disk recording | DF{} | Disk {number}.adf | Refusal {number} | The update did not reach storage.",
        number % 2
    )
}

#[test]
fn owner_storage_reports_keep_the_latest_hundred_across_native_views() {
    let profile = tempfile::tempdir().unwrap();
    let mut app = paused_game();
    app.host.enable_floppy_log(Some(profile.path().to_owned()));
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
        harness.state_mut().record_storage_failure(StorageFailure {
            operation: "Save progress".into(),
            ..recording_failure(number)
        });
    }
    let expected: Vec<_> = (19..112)
        .map(recording_failure)
        .chain((112..119).map(|number| StorageFailure {
            operation: "Save progress".into(),
            ..recording_failure(number)
        }))
        .collect();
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
        harness.get_by_label("Hide").click_accesskit();
        wait(&mut harness, |app| !app.host.storage_panel_open);
        assert!(harness.query_by_label("Refusal 19").is_none());
        harness.get_by_label("Show").click_accesskit();
        wait(&mut harness, |app| app.host.storage_panel_open);
        harness.get_by_label("Refusal 19");
    }
    let after_frame = harness.state().host.presented.unwrap();
    assert_eq!(after_frame.generation, before_frame.generation);
    assert_eq!(after_frame.field_number, before_frame.field_number);
    assert_eq!(after_frame.cck, before_frame.cck);
    close(&mut harness).unwrap();
    assert_eq!(
        read_log(profile.path()).unwrap(),
        (0..112).map(log_line).collect::<Vec<_>>()
    );
}

#[test]
fn desktop_error_log_appends_after_app_process_restart() {
    const PROFILE: &str = "AMIGA_FLOPPY_LOG_TEST_PROFILE";
    const ATTEMPT: &str = "AMIGA_FLOPPY_LOG_TEST_ATTEMPT";
    if let Some(directory) = std::env::var_os(PROFILE).map(std::path::PathBuf::from) {
        let exe = std::env::current_exe().unwrap();
        assert_ne!(exe.parent().unwrap(), directory);
        assert_ne!(std::env::current_dir().unwrap(), directory);
        let number = std::env::var(ATTEMPT).unwrap().parse().unwrap();
        let mut app = paused_game();
        app.host.enable_floppy_log(Some(directory));
        app.host
            .startup
            .as_mut()
            .unwrap()
            .report_storage_failure(recording_failure(number));
        let mut harness = game_harness(app);
        close(&mut harness).unwrap();
        return;
    }

    let fixture = tempfile::tempdir().unwrap();
    let directory = fixture.path().join("app-data");
    let working = fixture.path().join("working");
    std::fs::create_dir(&working).unwrap();
    let exe = std::env::current_exe().unwrap();
    assert_ne!(exe.parent().unwrap(), working);
    for number in 0..2 {
        let output = std::process::Command::new(&exe)
            .args([
                "--exact",
                "app_host::test_app_host_storage::desktop_error_log_appends_after_app_process_restart",
            ])
            .current_dir(&working)
            .env(PROFILE, &directory)
            .env(ATTEMPT, number.to_string())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            read_log(&directory).unwrap(),
            (0..=number).map(log_line).collect::<Vec<_>>()
        );
        assert!(!working.join("floppy-errors.log").exists());
    }
}

#[test]
fn refused_log_append_keeps_the_original_report_and_game_controls() {
    let profile = tempfile::tempdir().unwrap();
    let refused_path = profile.path().join("floppy-errors.log");
    std::fs::create_dir(&refused_path).unwrap();
    for directory in [Some(profile.path().to_owned()), None] {
        let mut app = paused_game();
        app.host.enable_floppy_log(directory.clone());
        app.host
            .startup
            .as_mut()
            .unwrap()
            .report_storage_failure(recording_failure(7));
        let mut harness = game_harness(app);
        wait(&mut harness, |app| {
            app.host.storage_reports.reports.len() == 2
        });
        harness.get_by_label("Write floppy error log");
        harness.get_by_label("Refusal 7");
        let reports = &harness.state().host.storage_reports.reports;
        assert!(reports.contains(&recording_failure(7)));
        let problem = reports
            .iter()
            .find(|report| report.operation == "Write floppy error log")
            .unwrap();
        assert_eq!(problem.medium.as_deref(), Some("Disk 7.adf"));
        assert_eq!(problem.drive, Some(1));
        match directory {
            Some(_) => assert!(problem.cause.contains("floppy-errors.log")),
            None => assert!(problem
                .cause
                .contains("application data directory is unavailable")),
        }
        assert!(!harness.state().host.storage_exhausted());
        let generation = harness.state().host.status.generation;
        harness.state_mut().host.queue(HostCommand::Run);
        wait(&mut harness, |app| app.host.status.running);
        harness.state_mut().host.queue(HostCommand::Pause);
        wait(&mut harness, |app| {
            app.host.is_idle() && !app.host.status.running
        });
        assert_eq!(harness.state().host.status.generation, generation);
        assert_eq!(harness.state().host.storage_reports.reports.len(), 2);
        close(&mut harness).unwrap();
    }
    assert!(refused_path.read_dir().unwrap().next().is_none());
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
