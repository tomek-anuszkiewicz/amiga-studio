use super::{
    captured_state, disk_file, execute, file_mount, game_reset, mount, owner_with_latched_motors,
    quick_load, read_only, request, rom, saved_machine, MachineOwner, ADF_BYTES,
};
use crate::commands::HostCommand;
use crate::machine_config::{DeviceKind, MachineConfig};
use crate::media::MachineSetup;
use crate::save_metadata::SaveAssociation;
use std::{fs, path::Path};

fn launch_with_disks(disks: [Option<(&str, &Path)>; 4]) -> HostCommand {
    HostCommand::Launch {
        read_only: [true; 4],
        disk_files: disks.map(|disk| disk.map(|(_, path)| disk_file(path.to_owned()))),
        rom_name: Some("pal.rom".into()),
        disk_names: disks.map(|disk| disk.map(|(id, _)| id.into())),
        setup: MachineSetup {
            config: MachineConfig::default(),
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            drives: [true, true, true, false],
            rom: rom(),
            disks: Default::default(),
        },
        association: SaveAssociation {
            game_id: Some("game".into()),
            mounted: disks.map(|disk| disk.map(|(id, _)| id.into())),
        },
    }
}

fn assert_rejected_drive_set(owner: &mut MachineOwner, command: HostCommand) {
    let before = owner.status();
    let state = captured_state(owner);
    let association = saved_machine(owner).header.association;
    let reply = request(owner, command);
    let error = match reply.value {
        Err(error) => error,
        Ok(value) => panic!("A disk was mounted in two drives: {value:?}"),
    };
    assert!(error.contains("DF0") && error.contains("DF2"), "{error}");
    assert_eq!(reply.status.drives, before.drives);
    assert_eq!(reply.status.generation, before.generation);
    assert_eq!(reply.status.running, before.running);
    assert_eq!(captured_state(owner), state);
    assert_eq!(saved_machine(owner).header.association, association);
}

pub(super) fn rejects_same_file_at_startup_without_replacing_the_live_session() {
    let directory = tempfile::tempdir().unwrap();
    let live = directory.path().join("live.adf");
    let startup = directory.path().join("startup.adf");
    fs::write(&live, vec![0x16; ADF_BYTES]).unwrap();
    fs::write(&startup, vec![0x43; ADF_BYTES]).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "live", &live));
    execute(&mut owner, read_only(0, false));

    assert_rejected_drive_set(
        &mut owner,
        launch_with_disks([
            Some(("first", &startup)),
            None,
            Some(("second", &startup)),
            None,
        ]),
    );

    execute(
        &mut owner,
        launch_with_disks([Some(("first", &startup)), None, None, None]),
    );
    assert!(owner.status().drives[0].inserted);
    assert!(owner.status().drives[0].read_only);
}

pub(super) fn rejects_same_file_at_reset_without_protecting_the_retained_writer() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.adf");
    let candidate = directory.path().join("candidate.adf");
    fs::write(&first, vec![0x16; ADF_BYTES]).unwrap();
    fs::write(&candidate, vec![0x43; ADF_BYTES]).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(
        &mut owner,
        launch_with_disks([Some(("first", &first)), None, None, None]),
    );
    execute(&mut owner, read_only(0, false));
    let HostCommand::ResetPlayer(Some(mut startup)) = game_reset([
        Some(("first", &first)),
        Some(("candidate", &candidate)),
        Some(("duplicate", &first)),
        None,
    ]) else {
        panic!("Missing startup disks")
    };
    startup.read_only[1] = false;
    assert_rejected_drive_set(&mut owner, HostCommand::ResetPlayer(Some(startup)));

    execute(&mut owner, file_mount(1, "candidate", &candidate));
    execute(&mut owner, read_only(1, false));
    for drive in &owner.status().drives[..2] {
        assert!(drive.inserted && drive.write_access && !drive.read_only);
    }
}

pub(super) fn rejects_same_file_at_restore_and_can_retry_with_distinct_equal_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.adf");
    let second = directory.path().join("second.adf");
    for path in [&first, &second] {
        fs::write(path, vec![0x16; ADF_BYTES]).unwrap();
    }
    let mut owner = owner_with_latched_motors();
    execute(
        &mut owner,
        launch_with_disks([
            Some(("first", &first)),
            None,
            Some(("second", &second)),
            None,
        ]),
    );
    execute(&mut owner, HostCommand::QuickSave);
    mount(&mut owner, 2, None, None);
    execute(&mut owner, read_only(0, false));

    let duplicate_restore = quick_load(&owner, &[("first", &first), ("second", &first)]);
    assert_rejected_drive_set(&mut owner, duplicate_restore);

    let valid_restore = quick_load(&owner, &[("first", &first), ("second", &second)]);
    execute(&mut owner, valid_restore);
    for index in [0, 2] {
        let drive = owner.status().drives[index];
        assert!(drive.inserted && drive.read_only && !drive.write_access);
    }
}
