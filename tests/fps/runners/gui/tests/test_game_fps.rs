#![allow(clippy::unwrap_used)]

#[path = "../../../../../crates/gui/tests/common/mod.rs"]
mod common;
use debugger::DebuggerSession;
use gui::host_commands::{self, HostCommand, HostRequest, HostValue};
use gui::host_owner::MachineOwner;
use gui::ScreenScale;
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
#[path = "../focus.rs"]
mod focus;
#[cfg(feature = "fps-benchmark")]
use gui::session;
#[path = "../../../mixed_load_fps"]
mod mixed_load_fps {
    #[allow(dead_code)]
    pub mod window;
}
#[path = "../progress.rs"]
mod progress;
#[cfg(not(target_arch = "wasm32"))]
mod test_focus;
mod test_progress;
mod test_window;

use mixed_load_fps::window::{Boot, Progress, Sampler};
use progress::{validate_session, SpeedChange, BOOT_SPEED, DOUBLE_SPEED, MEASUREMENT_SPEED};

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
