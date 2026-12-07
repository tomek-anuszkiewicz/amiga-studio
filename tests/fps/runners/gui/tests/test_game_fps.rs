#![allow(clippy::unwrap_used)]

#[path = "../../../../../crates/gui/tests/common/mod.rs"]
mod common;
use common::TestContext as _;
use debugger::DebuggerSession;
use gui::host_commands::{self, HostCommand, HostRequest, HostValue};
use gui::host_owner::MachineOwner;
use gui::ScreenScale;
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
#[path = "../focus.rs"]
mod focus;
#[cfg(not(target_arch = "wasm32"))]
use focus::native as native_focus;
#[cfg(feature = "fps-benchmark")]
use gui::session;
#[path = "../../../mixed_load_fps"]
mod mixed_load_fps {
    #[allow(dead_code)]
    pub mod window;
}
#[path = "../progress.rs"]
mod progress;

use mixed_load_fps::window::{Boot, Progress, Sampler};
use progress::{
    validate_game_view, validate_running, validate_session, validate_speed, Display, SpeedChange,
    BOOT_SPEED, DOUBLE_SPEED, MEASUREMENT_SPEED,
};

const GENERATION: u64 = 8;

fn running_owner() -> MachineOwner {
    let mut session = Box::new(DebuggerSession::new());
    session.toggle_run();
    MachineOwner::from_debugger(*session, gui::ViewMode::ScreenOnly)
}

fn progress(field_number: u64, fields: u32, work_loops: u32) -> Progress {
    Progress {
        fields,
        work_loops,
        fault: 0,
        field_number,
        cck: field_number * 70_000,
    }
}

#[test]
fn waits_for_advancing_scene_progress_and_warms_up_after_two_faster_replies() {
    let mut boot = Boot::default();
    // Acknowledgement permits observation, but firmware fields and counter changes
    // without the scene signature do not confirm readiness.
    validate_session(Some(GENERATION), GENERATION, true).unwrap();
    for firmware_field in 1..=40 {
        let observation = progress(
            firmware_field,
            firmware_field as u32,
            firmware_field as u32 * 11,
        );
        assert_eq!(boot.observe(false, observation).unwrap(), None);
    }
    let first = progress(41, 0, 0);
    assert_eq!(boot.observe(true, first).unwrap(), None);
    assert_eq!(boot.observe(true, progress(42, 0, 0)).unwrap(), None);
    assert_eq!(boot.observe(true, progress(43, 0, 1)).unwrap(), None);
    let confirmation = progress(44, 1, 300);
    assert_eq!(
        boot.observe(true, confirmation).unwrap(),
        Some((first, confirmation))
    );

    let mut owner = running_owner();
    let generation = owner.status().generation;
    assert_eq!(owner.status().speed, 1.0);
    for (i, (previous, target, expected)) in [
        (BOOT_SPEED, DOUBLE_SPEED, 2.0),
        (DOUBLE_SPEED, MEASUREMENT_SPEED, 4.0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut change = SpeedChange::new(previous, target);
        assert!(!change.confirmed(owner.status().speed).unwrap());
        assert!(change.acknowledge(owner.status()).is_err());
        let reply = owner.execute(HostRequest {
            id: i as u64 + 1,
            generation,
            view_epoch: 0,
            command: HostCommand::Faster,
        });
        assert!(matches!(reply.value, Ok(HostValue::Done)));
        assert_eq!(reply.status.speed, expected);
        assert_eq!(reply.status.generation, generation);
        // A status publication alone may arrive before the command reply.
        assert!(!change.confirmed(reply.status.speed).unwrap());
        change.acknowledge(reply.status).unwrap();
        assert!(change.confirmed(owner.status().speed).unwrap());
        assert!(change.confirmed(previous).is_err());
    }

    let mut sampler = Sampler::new(100);
    assert_eq!(sampler.observe(131, 10.0).unwrap(), None);
    assert_eq!(
        sampler.observe(132, 11.0).unwrap(),
        Some(Duration::from_secs(10))
    );
    assert!(sampler.sample.is_none());
    assert_eq!(sampler.observe(332, 21.0).unwrap(), None);
    let sample = serde_json::to_value(sampler.sample).unwrap();
    assert_eq!(sample["warmup_start_field"], 100);
    assert_eq!(sample["start_field"], 132);
}

#[cfg(feature = "fps-benchmark")]
#[test]
fn paused_game_reads_the_three_final_mixed_load_fps_counters() {
    use gui::host_commands::HostObservation;
    use gui::session::{FpsObservation, FpsValue};
    use gui::ViewMode;

    let mut session = DebuggerSession::new();
    let program = include_bytes!("../../../mixed_load_fps/fixtures/program.bin");
    session.load_binary(0x1000, program, true).unwrap();
    let memory = &mut session.machine.physical_memory;
    for (address, value) in [
        (0x8000, 0x1234_5678u32),
        (0x8004, 0x9876_5432u32),
        (0x8024, 0x4321_abceu32),
    ] {
        memory
            .write_bytes_debug(address, &value.to_be_bytes())
            .unwrap();
    }
    let mut owner = MachineOwner::from_debugger(session, ViewMode::ScreenOnly);
    let paused = owner.status();
    assert!(!paused.running);
    assert_eq!(paused.view, ViewMode::ScreenOnly);

    let observation = HostObservation::Fps(FpsObservation::MixedLoadBoot);
    let reply = owner.execute(paused.request(1, HostCommand::Observe(observation)));
    assert_eq!(reply.status, paused);
    assert!(matches!(
        reply.value,
        Ok(HostValue::Fps(FpsValue::MixedLoadBoot {
            signature_matches: true,
            fields: 0x1234_5678,
            work_loops: 0x9876_5432,
            fault: 0x4321_abce,
        }))
    ));

    let legacy_read = owner.execute(paused.request(
        2,
        HostCommand::Studio(host_commands::StudioCommand::ReadMemory {
            address: 0x8000,
            length: 40,
        }),
    ));
    assert!(legacy_read.value.is_err());
    assert_eq!(legacy_read.status, paused);
}

#[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
fn floppy_write_owner(idle: u16, gate_open: bool) -> (MachineOwner, tempfile::TempDir) {
    use gui::host_commands::DiskFile;

    let media = tempfile::tempdir().unwrap();
    let disk = media.path().join("private.adf");
    std::fs::write(&disk, vec![0; 901_120]).unwrap();
    let mut session = DebuggerSession::new();
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    let guest = [0x4652u16, 0x1234, 0, idle];
    for (offset, value) in guest.into_iter().enumerate() {
        session
            .machine
            .physical_memory
            .write_bytes_debug(0x3000 + 2 * offset as u32, &value.to_be_bytes())
            .unwrap();
    }
    session.machine.paula.pins.disk_write_enable = gate_open;
    let mut owner = MachineOwner::from_debugger(session, gui::ViewMode::ScreenOnly);
    for (index, command) in [
        HostCommand::MountDisk {
            read_only: true,
            drive: 0,
            bytes: None,
            disk_id: Some("private".into()),
            name: Some("private.adf".into()),
            file: Some(DiskFile::Native(disk)),
        },
        HostCommand::SetDiskReadOnly {
            drive: 0,
            read_only: false,
        },
        HostCommand::Run,
        HostCommand::Faster,
        HostCommand::Faster,
    ]
    .into_iter()
    .enumerate()
    {
        owner
            .execute(owner.status().request(index as u64 + 1, command))
            .value
            .unwrap();
    }
    (owner, media)
}

#[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
#[test]
#[allow(clippy::panic)]
fn floppy_observation_reads_the_guest_and_leaves_playback_and_write_gate_alone() {
    use gui::host_commands::HostObservation;
    use gui::session::{FpsObservation, FpsValue};

    let observe = || HostCommand::Observe(HostObservation::Fps(FpsObservation::Floppy));
    let (mut owner, _media) = floppy_write_owner(1, true);
    let before = owner.status();
    assert!(before.running);
    assert!(before.drives[0].write_access);
    let reply = owner.execute(before.request(6, observe()));
    assert_eq!(reply.status, before);
    let HostValue::Fps(FpsValue::Floppy(first)) = reply.value.unwrap() else {
        panic!("Expected floppy observation");
    };
    assert_eq!(first.marker, 0x4652);
    assert_eq!(first.transfers, 0x1234);
    assert_eq!(first.fault, 0);
    assert!(first.write_idle && first.write_gate_open);
    assert!(!first.ready && !first.write_protected && !first.write_pending);
    std::thread::sleep(Duration::from_millis(1));
    let reply = owner.execute(before.request(7, observe()));
    assert_eq!(reply.status.field_number, before.field_number);
    assert!(
        matches!(reply.value, Ok(HostValue::Fps(FpsValue::Floppy(second)))
        if second.observed_at > first.observed_at)
    );
}

#[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
#[test]
fn floppy_write_pause_requires_both_guest_idle_and_a_closed_write_gate() {
    use gui::session::{FpsCommand, FpsValue};

    for (idle, gate_open, expected_pause) in [(0, false, false), (1, true, false), (1, false, true)]
    {
        let (mut owner, _media) = floppy_write_owner(idle, gate_open);
        let before = owner.status();
        let reply = owner
            .execute(before.request(6, HostCommand::Fps(FpsCommand::PauseBetweenFloppyWrites)));
        assert!(
            matches!(reply.value, Ok(HostValue::Fps(FpsValue::FloppyPauseRequested(requested)))
            if requested == expected_pause)
        );
        assert_eq!(reply.status.field_number, before.field_number);
        assert_eq!(
            reply.status.pause_pending || !reply.status.running,
            expected_pause
        );
    }
}

#[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
#[test]
fn floppy_game_requires_write_access_and_waits_for_publication_after_pausing() {
    use gui::host_commands::DriveStatus;
    use gui::session::{stopped_floppy_flushed, validate_writable_df0, FloppyFpsObservation};

    let (owner, _media) = floppy_write_owner(1, false);
    let mut status = owner.status();
    assert!(validate_writable_df0(status).is_ok());
    let writable = status.drives[0];
    for drive in [
        DriveStatus {
            write_access: false,
            ..writable
        },
        DriveStatus {
            read_only: true,
            ..writable
        },
        DriveStatus {
            write_failed: true,
            ..writable
        },
    ] {
        status.drives[0] = drive;
        assert!(validate_writable_df0(status).is_err());
    }

    let mut stopped = FloppyFpsObservation {
        marker: 0x4652,
        transfers: 5,
        fault: 0,
        write_idle: true,
        ready: true,
        observed_at: Duration::from_secs(5),
        write_protected: false,
        write_gate_open: false,
        write_pending: true,
    };
    assert!(!stopped_floppy_flushed(0x4652, &stopped).unwrap());
    stopped.write_pending = false;
    assert!(stopped_floppy_flushed(0x4652, &stopped).unwrap());
    stopped.write_gate_open = true;
    assert!(stopped_floppy_flushed(0x4652, &stopped).is_err());
    stopped.write_gate_open = false;
    assert!(stopped_floppy_flushed(0x4651, &stopped).is_err());
}

#[test]
fn requires_two_matching_clear_observations_and_valid_final_progress() {
    let mut boot = Boot::default();
    let first = progress(40, 20, 100);
    let later = progress(41, 21, 110);
    let fault = Progress {
        fault: 0xbad,
        ..later
    };

    assert_eq!(boot.observe(true, first).unwrap(), None);
    assert_eq!(boot.observe(false, later).unwrap(), None);
    assert_eq!(boot.observe(true, later).unwrap(), None);
    assert_eq!(boot.observe(true, first).unwrap(), None);
    assert!(boot.observe(true, fault).is_err());
    assert!(later.advances(first));
    assert!(!fault.advances(first));
    assert!(!first.advances(later));
    assert!(!Progress {
        cck: first.cck,
        ..later
    }
    .advances(first));
    assert!(!Progress {
        field_number: first.field_number,
        ..later
    }
    .advances(first));
    assert!(!Progress {
        fields: first.fields,
        ..later
    }
    .advances(first));
    assert!(!Progress {
        work_loops: first.work_loops,
        ..later
    }
    .advances(first));
}

#[test]
fn counts_fields_across_sparse_status_reads_and_times_the_final_stall() {
    let mut sampler = Sampler::new(960);
    assert_eq!(sampler.observe(966, 49.0).unwrap(), None);
    assert_eq!(
        sampler.observe(1_000, 51.0).unwrap(),
        Some(Duration::from_secs(10))
    );
    for (field, now, seconds_until_end) in [
        (1_000, 52.0, 9.0),
        (1_030, 54.0, 7.0),
        (1_120, 58.0, 3.0),
        (1_120, 60.5, 0.5),
    ] {
        assert_eq!(
            sampler.observe(field, now).unwrap(),
            Some(Duration::from_secs_f64(seconds_until_end))
        );
        assert!(sampler.sample.is_none());
    }
    assert_eq!(sampler.observe(1_120, 61.5).unwrap(), None);
    let sample = sampler.sample;
    assert_eq!(
        serde_json::to_value(sample).unwrap(),
        serde_json::json!({
            "warmup_start_field": 960,
            "start_field": 1_000,
            "end_field": 1_120,
            "seconds": 10.5,
            "speed": 4.0,
        })
    );
    assert_eq!(sampler.observe(1_150, 65.0).unwrap(), None);
    assert_eq!(sampler.sample, sample);
}

#[test]
fn rejects_a_regressing_owner_field_count_in_warmup_or_timing() {
    for last_field in [120, 180] {
        let mut sampler = Sampler::new(100);
        sampler.observe(last_field, 1.0).unwrap();
        assert_eq!(
            sampler.observe(last_field - 1, 2.0),
            Err("The owner's completed-field counter went backwards".into())
        );
        assert!(sampler.sample.is_none());
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn native_launch_waits_for_continuous_focus_after_a_startup_loss() {
    use progress::StartupFocus;
    let mut focus = StartupFocus::default();
    let after_ms = Duration::from_millis;

    assert!(!focus.observe(false, after_ms(0)));
    assert!(!focus.observe(true, after_ms(20)));
    assert!(!focus.observe(true, after_ms(200)));
    assert!(!focus.observe(false, after_ms(210)));
    assert!(!focus.observe(true, after_ms(220)));
    assert!(!focus.observe(true, after_ms(519)));
    assert!(focus.observe(true, after_ms(520)));
}

#[test]
fn rejects_lost_focus_and_machine_replacement() {
    assert!(validate_session(Some(GENERATION), GENERATION, true).is_ok());
    assert_eq!(
        validate_session(Some(GENERATION), GENERATION, false),
        Err("The Game window lost focus".into())
    );
    assert_eq!(
        validate_session(Some(GENERATION), GENERATION + 1, true),
        Err("Machine generation changed during the benchmark".into())
    );
    assert!(validate_session(Some(GENERATION), GENERATION - 1, true).is_err());
}

#[test]
fn rejects_leaving_game_pausing_or_dropping_from_measurement_speed() {
    let status = running_owner().status();
    assert!(validate_game_view(true, false).is_ok());
    assert!(validate_running(status).is_ok());
    assert!(validate_speed(4.0, 4.0).is_ok());
    assert_eq!(
        validate_game_view(false, false),
        Err("The session left Game view".into())
    );
    assert_eq!(
        validate_game_view(true, true),
        Err("The Game session was paused".into())
    );
    assert!(validate_running(host_commands::HostStatus {
        continuous_run: false,
        ..status
    })
    .is_err());
    assert!(validate_running(host_commands::HostStatus {
        pause_pending: true,
        ..status
    })
    .is_err());
    assert!(validate_running(host_commands::HostStatus {
        halted: true,
        ..status
    })
    .is_err());
    assert_eq!(
        validate_speed(2.0, 4.0),
        Err("Expected Game speed 4×, observed 2×".into())
    );
}

#[test]
fn rejects_viewport_resize_dpi_change_and_game_image_scale_change() {
    let ctx = egui::Context::default();
    let display = |width, dpi, scale| {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 720.0),
            )),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(dpi);
        let _ = ctx.run_test_ui(raw, |_| {});
        Display::current(&ctx, scale)
    };
    let original = display(1280.0, 1.0, ScreenScale::Fit);
    assert!(original
        .validate(&display(1280.0, 1.0, ScreenScale::Fit))
        .is_ok());
    assert!(original
        .validate(&display(1200.0, 1.0, ScreenScale::Fit))
        .is_err());
    assert!(original
        .validate(&display(1280.0, 1.5, ScreenScale::Fit))
        .is_err());
    assert!(original
        .validate(&display(1280.0, 1.0, ScreenScale::One))
        .is_err());
    assert_eq!(
        serde_json::to_value(original).unwrap(),
        serde_json::json!({"pixels_per_point": 1.0, "screen_scale": "Fit"}),
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn records_transient_focus_loss_between_gui_passes() {
    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    raw.viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .focused = Some(true);
    focus::watch_focus(&ctx);
    let _ = ctx.run_test_ui(raw.clone(), |_| assert!(focus::focused(&ctx)));
    native_focus::watch_native_input(&ctx);
    native_focus::observe_native_event(&ctx, &winit::event::WindowEvent::Focused(false), None);
    let interruption =
        native_focus::native_interruption(&ctx, native_focus::Phase::Warmup).unwrap();
    assert_eq!(
        serde_json::to_value(interruption).unwrap(),
        serde_json::json!({"event": "focus_lost", "stage": "warmup"}),
    );
    let _ = ctx.run_test_ui(raw.clone(), |_| assert!(!focus::focused(&ctx)));
    native_focus::stop_watching_native_input(&ctx);
    focus::stop_watching_focus(&ctx);
    let _ = ctx.run_test_ui(raw, |_| assert!(focus::focused(&ctx)));
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn records_pointer_input_only_after_steady_focus_and_omits_button_details() {
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    raw.viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .focused = Some(true);
    let _ = ctx.run_test_ui(raw, |_| {});
    let event = WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Pressed,
        button: MouseButton::Left,
    };
    native_focus::observe_native_event(&ctx, &event, None);
    assert!(native_focus::native_interruption(&ctx, native_focus::Phase::GuestStartup).is_none());
    native_focus::watch_native_input(&ctx);
    native_focus::observe_native_event(&ctx, &event, None);
    let interruption =
        native_focus::native_interruption(&ctx, native_focus::Phase::GuestStartup).unwrap();
    assert_eq!(
        serde_json::to_value(interruption).unwrap(),
        serde_json::json!({"event": "pointer_button", "stage": "guest_startup"}),
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn native_focus_deadline_preserves_the_initial_stage_in_the_report() {
    let timeout = native_focus::Interruption::initial_focus_timeout;
    assert!(timeout(Duration::from_secs(30)).is_none());
    assert_eq!(
        serde_json::to_value(timeout(Duration::from_secs(60)).unwrap()).unwrap(),
        serde_json::json!({"event": "initial_focus_timeout", "stage": "initial_focus"}),
    );
}
