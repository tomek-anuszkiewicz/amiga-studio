#![allow(clippy::unwrap_used)]

#[path = "../../../../../crates/gui/tests/common/mod.rs"]
mod common;
use exchange::commands::{FrontendEvent, HostCommand, HostReply, HostStatus, HostValue, ViewMode};
use exchange::host_runtime::ExecutionGate;
use exchange::test_support::NativeFixture;
use exchange::{queues, start, Frontend, Lifecycle, Startup, Wake};
use gui::ScreenScale;
use std::time::{Duration, Instant};

#[cfg(not(target_arch = "wasm32"))]
#[path = "../native_input.rs"]
mod native_input;
#[path = "../../../mixed_load_fps"]
mod mixed_load_fps {
    #[allow(dead_code)]
    pub mod window;
}
#[path = "../progress.rs"]
mod progress;
#[cfg(not(target_arch = "wasm32"))]
mod test_native_input;
mod test_progress;
mod test_window;

use mixed_load_fps::window::{Boot, Progress, Sampler};
use progress::{validate_session, SpeedChange, BOOT_SPEED, DOUBLE_SPEED, MEASUREMENT_SPEED};

const GENERATION: u64 = 8;

struct FpsWorker {
    frontend: Frontend,
    _lifecycle: Lifecycle,
    status: HostStatus,
}

impl FpsWorker {
    fn new(fixture: NativeFixture) -> Self {
        // Commands and replies stay live while the test holds the guest at a fixed CCK.
        let mut startup = Startup::default().with_native_fixture(fixture);
        startup.view = ViewMode::ScreenOnly;
        startup.execution_gate = Some(ExecutionGate::closed());
        let (mut frontend, ends) = queues(Wake::new(|_| {}));
        let lifecycle = start(ends, startup).unwrap();
        let event = next_event(&mut frontend);
        let status = match event {
            FrontendEvent::StatusChanged(status) => Some(status),
            _ => None,
        }
        .unwrap();
        Self {
            frontend,
            _lifecycle: lifecycle,
            status,
        }
    }

    fn execute(&mut self, id: u64, mut command: HostCommand) -> HostReply {
        let deadline = Instant::now() + Duration::from_secs(5);
        while let Err(busy) = self
            .frontend
            .commands
            .try_send(self.status.request(id, command))
        {
            command = busy.0;
            assert!(Instant::now() < deadline, "Owner command queue stayed busy");
            std::thread::sleep(Duration::from_millis(1));
        }
        loop {
            let event = next_event(&mut self.frontend);
            if let FrontendEvent::Reply(reply) = event {
                assert_eq!(reply.id, id);
                self.status = reply.status;
                return reply;
            }
            assert!(
                matches!(event, FrontendEvent::StatusChanged(_)),
                "{event:?}"
            );
            assert!(Instant::now() < deadline, "Owner command did not complete");
        }
    }
}

fn next_event(frontend: &mut Frontend) -> FrontendEvent {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(event) = frontend.events.try_recv().unwrap() {
            return event;
        }
        assert!(Instant::now() < deadline, "Owner event did not arrive");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn running_owner() -> FpsWorker {
    let mut owner = FpsWorker::new(NativeFixture::default());
    owner.execute(0, HostCommand::Run).value.unwrap();
    owner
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
    validate_session(Some(GENERATION), GENERATION).unwrap();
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
    let generation = owner.status.generation;
    assert_eq!(owner.status.speed, 1.0);
    for (i, (previous, target, expected)) in [
        (BOOT_SPEED, DOUBLE_SPEED, 2.0),
        (DOUBLE_SPEED, MEASUREMENT_SPEED, 4.0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut change = SpeedChange::new(previous, target);
        assert!(!change.confirmed(owner.status.speed).unwrap());
        assert!(change.acknowledge(owner.status).is_err());
        let reply = owner.execute(i as u64 + 1, HostCommand::Faster);
        assert!(matches!(reply.value, Ok(HostValue::Done)));
        assert_eq!(reply.status.speed, expected);
        assert_eq!(reply.status.generation, generation);
        // A status publication alone may arrive before the command reply.
        assert!(!change.confirmed(reply.status.speed).unwrap());
        change.acknowledge(reply.status).unwrap();
        assert!(change.confirmed(owner.status.speed).unwrap());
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
    use exchange::commands::{HostObservation, StudioCommand};
    use exchange::fps::{FpsObservation, FpsValue};

    let program = include_bytes!("../../../mixed_load_fps/fixtures/program.bin");
    let mut fixture = NativeFixture::default().program(0x1000, program);
    for (address, value) in [
        (0x8000, 0x1234_5678u32),
        (0x8004, 0x9876_5432u32),
        (0x8024, 0x4321_abceu32),
    ] {
        fixture = fixture.memory(address, &value.to_be_bytes());
    }
    let mut owner = FpsWorker::new(fixture);
    let paused = owner.status;
    assert!(!paused.running);
    assert_eq!(paused.view, ViewMode::ScreenOnly);

    let observation = HostObservation::Fps(FpsObservation::MixedLoadBoot);
    let reply = owner.execute(1, HostCommand::Observe(observation));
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

    let legacy_read = owner.execute(
        2,
        HostCommand::Studio(StudioCommand::ReadMemory {
            address: 0x8000,
            length: 40,
        }),
    );
    assert!(legacy_read.value.is_err());
    assert_eq!(legacy_read.status, paused);
}

#[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
fn floppy_write_owner(idle: u16, gate_open: bool) -> (gui::EmulatorApp, tempfile::TempDir) {
    use gui::disk_storage::disk_file;

    let media = tempfile::tempdir().unwrap();
    let disk = media.path().join("private.adf");
    std::fs::write(&disk, vec![0; 901_120]).unwrap();
    let mut fixture = NativeFixture::default()
        .program(0x1000, &[0x60, 0xfe])
        .with_floppy_write_gate_open(gate_open);
    let guest = [0x4652u16, 0x1234, 0, idle];
    for (offset, value) in guest.into_iter().enumerate() {
        fixture = fixture.memory(0x3000 + 2 * offset as u32, &value.to_be_bytes());
    }
    let mut startup = Startup::default().with_native_fixture(fixture);
    startup.view = ViewMode::ScreenOnly;
    startup.execution_gate = Some(ExecutionGate::closed());
    let mut app = gui::EmulatorApp::with_startup(startup);
    for command in [
        HostCommand::MountDisk {
            read_only: true,
            drive: 0,
            prepared: None,
            disk_id: Some("private".into()),
            name: Some("private.adf".into()),
            file: Some(disk_file(disk)),
        },
        HostCommand::SetDiskReadOnly {
            drive: 0,
            read_only: false,
        },
        HostCommand::Run,
        HostCommand::Faster,
        HostCommand::Faster,
    ] {
        common::command(&mut app, command).value.unwrap();
    }
    (app, media)
}

#[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
#[test]
#[allow(clippy::panic)]
fn floppy_observation_reads_the_guest_and_leaves_playback_and_write_gate_alone() {
    use exchange::commands::HostObservation;
    use exchange::fps::{FpsObservation, FpsValue};

    let observe = || HostCommand::Observe(HostObservation::Fps(FpsObservation::Floppy));
    let (mut app, _media) = floppy_write_owner(1, true);
    let before = app.host.status;
    assert!(before.running);
    assert!(before.drives[0].write_access);
    let reply = common::command(&mut app, observe());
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
    let reply = common::command(&mut app, observe());
    assert_eq!(reply.status.field_number, before.field_number);
    assert!(
        matches!(reply.value, Ok(HostValue::Fps(FpsValue::Floppy(second)))
        if second.observed_at > first.observed_at)
    );
}

#[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
#[test]
fn floppy_write_pause_requires_both_guest_idle_and_a_closed_write_gate() {
    use exchange::fps::{FpsCommand, FpsValue};

    for (idle, gate_open, expected_pause) in [(0, false, false), (1, true, false), (1, false, true)]
    {
        let (mut app, _media) = floppy_write_owner(idle, gate_open);
        let before = app.host.status;
        let reply = common::command(
            &mut app,
            HostCommand::Fps(FpsCommand::PauseBetweenFloppyWrites),
        );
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
    use exchange::commands::DriveStatus;
    use exchange::fps::{validate_writable_df0, FloppyFpsObservation};
    use gui::session::stopped_floppy_flushed;

    let (app, _media) = floppy_write_owner(1, false);
    let mut status = app.host.status;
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
