use super::MachineOwner;
use super::{
    captured_state, competing_writer, disk_file, execute, file_mount, guest_disk_status,
    guest_read_sector_zero, mount, owner_with_latched_motors, quick_load, read_only, request,
    saved_machine, snapshot_json, tracks_match_adf, write_at_index, ADF_BYTES,
};
use crate::commands::EditRegister;
use crate::commands::{HostCommand, HostValue, RestoreMedia, StorageOutcome, StudioCommand};
use std::{fs, path::Path};

#[cfg(windows)]
use super::{
    assert_complete_adf, finish_floppy_log, indexed_sector_write, load_guest_program, run_field,
    runtime_reply, start_floppy_log_with_delivery,
};
#[cfg(windows)]
use crate::host_runtime::RecordingDelivery;

fn writable_mount(drive: usize, id: &str, path: &Path) -> HostCommand {
    let mut command = file_mount(drive, id, path);
    let HostCommand::MountDisk { read_only, .. } = &mut command else {
        panic!("Missing mount command");
    };
    *read_only = false;
    command
}

pub(super) fn id_only_replacement_reopens_the_previously_authorized_file() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.adf");
    let second = directory.path().join("second.adf");
    fs::write(&first, vec![0x11; ADF_BYTES]).unwrap();
    fs::write(&second, vec![0x22; ADF_BYTES]).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "first", &first));
    execute(&mut owner, file_mount(0, "second", &second));

    let current = vec![0x33; ADF_BYTES];
    fs::write(&first, &current).unwrap();
    execute(
        &mut owner,
        HostCommand::MountDisk {
            read_only: true,
            drive: 0,
            disk_id: Some("first".into()),
            file: None,
            prepared: None,
            name: None,
        },
    );
    let saved = saved_machine(&mut owner);
    assert_eq!(
        saved.header.association.mounted[0].as_deref(),
        Some("first")
    );
    assert_eq!(
        tracks_match_adf(&saved.state.floppy.drives[0], &current),
        Some(true)
    );
    let drive = owner.status().drives[0];
    assert!(drive.inserted && drive.read_only && !drive.write_access);
    assert!(owner.take_storage_reports().is_empty());
}

fn library_owner() -> MachineOwner {
    let mut owner = owner_with_latched_motors();
    let mut initial = saved_machine(&mut owner).document;
    initial.header.association.game_id = Some("game".into());
    let ports = owner.status().ports;
    execute(
        &mut owner,
        HostCommand::RestorePlayer {
            show_game: false,
            json: initial.to_json().unwrap(),
            media: RestoreMedia::default(),
            game_id: Some("game".into()),
            ports,
            resume: false,
        },
    );
    owner
}

pub(super) fn replacement_at_the_mounted_path_protects_the_guest_and_preserves_both_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let former = directory.path().join("former.adf");
    let original = vec![0x11; ADF_BYTES];
    let substitute = vec![0x67; ADF_BYTES];
    fs::write(&path, &original).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, writable_mount(0, "mounted", &path));
    assert_eq!(guest_disk_status(&mut owner, &[0x76, 0x77]) & 0x08, 0x08);

    fs::rename(&path, &former).unwrap();
    fs::write(&path, &substitute).unwrap();
    write_at_index(&mut owner, &[0x93; 512]);

    let disk = owner.status().drives[0];
    assert!(disk.write_failed && disk.inserted && !disk.read_only && !disk.write_access);
    assert_eq!(guest_disk_status(&mut owner, &[]) & 0x08, 0);
    assert_eq!(guest_read_sector_zero(&mut owner, 0), [0x9393_9393; 128]);
    assert_eq!(fs::read(&path).unwrap(), substitute);
    assert_eq!(fs::read(&former).unwrap(), original);

    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].drive, Some(0));
    assert_eq!(reports[0].medium.as_deref(), Some("mounted.adf"));
    assert_eq!(reports[0].outcome, StorageOutcome::NotPublished);
    assert!(reports[0].cause.contains("replaced"));
    assert!(!saved_machine(&mut owner).header.read_only[0]);
    assert!(owner.take_storage_reports().is_empty());

    assert!(competing_writer(&former).is_err());
    assert!(competing_writer(&path).is_ok());
    mount(&mut owner, 0, None, None);
    assert!(competing_writer(&former).is_ok());
}

pub(super) fn a_host_read_only_file_protects_the_guest_and_keeps_its_reservation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let original = vec![0x11; ADF_BYTES];
    fs::write(&path, &original).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, writable_mount(0, "mounted", &path));
    assert_eq!(guest_disk_status(&mut owner, &[0x76, 0x77]) & 0x08, 0x08);

    let original_permissions = fs::metadata(&path).unwrap().permissions();
    let mut protected_permissions = original_permissions.clone();
    protected_permissions.set_readonly(true);
    fs::set_permissions(&path, protected_permissions.clone()).unwrap();
    write_at_index(&mut owner, &[0x93; 512]);
    fs::set_permissions(&path, original_permissions.clone()).unwrap();

    let disk = owner.status().drives[0];
    assert!(disk.write_failed && disk.inserted && !disk.read_only && !disk.write_access);
    assert_eq!(guest_disk_status(&mut owner, &[]) & 0x08, 0);
    assert_eq!(guest_read_sector_zero(&mut owner, 0), [0x9393_9393; 128]);
    assert_eq!(fs::read(&path).unwrap(), original);
    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].drive, Some(0));
    assert_eq!(reports[0].medium.as_deref(), Some("mounted.adf"));
    assert_eq!(reports[0].outcome, StorageOutcome::NotPublished);
    assert!(reports[0].cause.contains("read-only"));
    assert!(!saved_machine(&mut owner).header.read_only[0]);

    assert!(competing_writer(&path).is_err());
    assert!(owner.take_storage_reports().is_empty());
    mount(&mut owner, 0, None, None);
    assert!(competing_writer(&path).is_ok());

    fs::set_permissions(&path, protected_permissions).unwrap();
    execute(&mut owner, file_mount(0, "mounted", &path));
    let refused = request(&mut owner, read_only(0, false));
    assert!(refused.value.unwrap_err().contains("read-only"));
    let disk = refused.status.drives[0];
    assert!(disk.inserted && disk.read_only && !disk.write_access);
    assert_eq!(guest_disk_status(&mut owner, &[0x76, 0x77]) & 0x08, 0);
    assert_eq!(guest_read_sector_zero(&mut owner, 0), [0x1111_1111; 128]);
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::set_permissions(&path, original_permissions).unwrap();
}

#[cfg(windows)]
pub(super) fn denied_file_access_prevents_writes_at_mount_toggle_and_publication() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let original = vec![0x11; ADF_BYTES];
    fs::write(&path, &original).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, writable_mount(0, "mounted", &path));

    // Deny data writes to Everyone while retaining read and delete rights.
    change_windows_file_access(&path, ["/deny", "*S-1-1-0:(WD,AD)"]);
    assert!(!fs::metadata(&path).unwrap().permissions().readonly());
    write_at_index(&mut owner, &[0x93; 512]);
    let drive = owner.status().drives[0];
    assert!(drive.inserted && !drive.write_access && drive.write_failed);
    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].outcome, StorageOutcome::NotPublished);
    assert_eq!(fs::read(&path).unwrap(), original);

    execute(&mut owner, read_only(0, true));
    let denied = request(&mut owner, read_only(0, false));
    assert!(denied.value.is_err());
    let drive = denied.status.drives[0];
    assert!(drive.inserted && drive.read_only && !drive.write_access);
    let rejected = request(&mut owner, writable_mount(0, "new", &path));
    assert!(rejected.value.is_err());
    assert!(!rejected.status.drives[0].inserted);
    execute(&mut owner, file_mount(0, "mounted", &path));
    assert_eq!(guest_disk_status(&mut owner, &[0x76, 0x77]) & 0x08, 0);
    assert_eq!(guest_read_sector_zero(&mut owner, 0), [0x1111_1111; 128]);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[cfg(windows)]
pub(super) fn denied_destination_open_protects_the_guest_and_keeps_its_reservation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let original = vec![0x11; ADF_BYTES];
    fs::write(&path, &original).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, writable_mount(0, "mounted", &path));

    change_windows_file_access(&path, ["/deny", "*S-1-1-0:(RD)"]);
    assert_eq!(
        fs::File::open(&path).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    write_at_index(&mut owner, &[0x93; 512]);
    let drive = owner.status().drives[0];
    assert!(drive.inserted && !drive.write_access && drive.write_failed);
    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].outcome, StorageOutcome::NotPublished);

    change_windows_file_access(&path, ["/remove:d", "*S-1-1-0"]);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(competing_writer(&path).is_err());
    mount(&mut owner, 0, None, None);
    assert!(competing_writer(&path).is_ok());
}

#[cfg(windows)]
fn change_windows_file_access(path: &Path, args: [&str; 2]) {
    let result = std::process::Command::new("icacls")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success());
}

#[derive(Clone, Copy)]
enum RestoreRoute {
    ManualQuick,
    LibraryProgress,
    LibraryQuick,
}

pub(super) fn refused_manual_quick_load_rolls_back_candidate_writers_and_retries_the_slot() {
    assert_refused_restore_rolls_back_candidate_writers(RestoreRoute::ManualQuick);
}

pub(super) fn refused_library_restore_rolls_back_candidate_writers_and_retries_the_save() {
    assert_refused_restore_rolls_back_candidate_writers(RestoreRoute::LibraryProgress);
}

pub(super) fn refused_library_quick_load_rolls_back_candidate_writers_and_retries_the_save() {
    assert_refused_restore_rolls_back_candidate_writers(RestoreRoute::LibraryQuick);
}

fn assert_refused_restore_rolls_back_candidate_writers(route: RestoreRoute) {
    let directory = tempfile::tempdir().unwrap();
    let names = ["retained.adf", "early.adf", "late.adf", "live.adf"];
    let paths = names.map(|name| directory.path().join(name));
    let originals = [0x11, 0x22, 0x33, 0x44].map(|fill| vec![fill; ADF_BYTES]);
    for (path, image) in paths.iter().zip(&originals) {
        fs::write(path, image).unwrap();
    }
    let mut owner = match route {
        RestoreRoute::ManualQuick => owner_with_latched_motors(),
        RestoreRoute::LibraryProgress | RestoreRoute::LibraryQuick => library_owner(),
    };
    for drive in 0..3 {
        execute(
            &mut owner,
            writable_mount(drive, names[drive], &paths[drive]),
        );
    }
    execute(&mut owner, HostCommand::QuickSave);
    let json = snapshot_json(&mut owner);
    let saved = captured_state(&mut owner);

    execute(&mut owner, writable_mount(1, names[3], &paths[3]));
    mount(&mut owner, 2, None, None);
    execute(
        &mut owner,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: EditRegister::D(7),
            value: 0x9876_5432,
        }),
    );
    let blocking = [
        competing_writer(&paths[1]).unwrap(),
        competing_writer(&paths[2]).unwrap(),
    ];

    let disks = [
        (names[0], paths[0].as_path()),
        (names[1], &paths[1]),
        (names[2], &paths[2]),
    ];
    let ports = owner.status().ports;
    let make_command = |owner: &MachineOwner| {
        let media = || RestoreMedia {
            disk_files: disks
                .iter()
                .map(|(id, path)| ((*id).into(), disk_file(path.to_path_buf())))
                .collect(),
            ..RestoreMedia::default()
        };
        match route {
            RestoreRoute::ManualQuick => quick_load(owner, &disks),
            RestoreRoute::LibraryProgress => HostCommand::RestorePlayer {
                show_game: false,
                json: json.clone(),
                media: media(),
                game_id: Some("game".into()),
                ports,
                resume: false,
            },
            RestoreRoute::LibraryQuick => HostCommand::LoadPlayerQuick {
                show_game: false,
                json: json.clone(),
                media: media(),
                game_id: "game".into(),
                ports,
            },
        }
    };

    let live = saved_machine(&mut owner);
    let before = owner.status();
    for (index, blocked) in blocking.into_iter().enumerate() {
        let drive = index + 1;
        let name = names[drive];
        let command = make_command(&owner);
        let denied = request(&mut owner, command);
        let message = denied.value.unwrap_err();
        assert!(
            message.contains(name) && message.contains(&format!("DF{drive}")),
            "{message}"
        );
        assert_eq!(denied.status.drives, before.drives);
        assert_eq!(denied.status.generation, before.generation);
        assert_eq!(denied.status.running, before.running);
        assert!(denied.status.has_quicksave);
        let current = saved_machine(&mut owner);
        assert_eq!(current.state, live.state);
        assert_eq!(current.header.association, live.header.association);
        assert_eq!(current.header.read_only, live.header.read_only);
        assert!(competing_writer(&paths[0]).is_err());
        drop(blocked);
    }

    assert!(competing_writer(&paths[1]).is_ok());

    let command = make_command(&owner);
    let HostValue::PlayerRestored(association) = execute(&mut owner, command) else {
        panic!("Missing restored disk associations");
    };
    assert_eq!(
        association.mounted,
        [
            Some(names[0].into()),
            Some(names[1].into()),
            Some(names[2].into()),
            None
        ]
    );
    assert_eq!(owner.status().generation, before.generation + 1);
    assert_eq!(
        owner.status().drives.map(|disk| disk.write_access),
        [true, true, true, false]
    );
    let restored = captured_state(&mut owner);
    assert_eq!(restored.cck, saved.cck);
    assert_eq!(restored.cpu, saved.cpu);
    for (path, image) in paths.iter().zip(originals) {
        assert_eq!(fs::read(path).unwrap(), image);
    }
    assert!(competing_writer(&paths[3]).is_ok());
    assert!(owner.take_storage_reports().is_empty());
}

pub(super) fn protected_library_mount_keeps_its_reservation_and_writes_after_rename() {
    let root = tempfile::tempdir().unwrap();
    let game = root.path().join("Game");
    let renamed = root.path().join("Renamed Game");
    let path = game.join("disks").join("Disk.adf");
    let new_path = if cfg!(windows) {
        path.with_file_name("Renamed Disk.adf")
    } else {
        renamed.join("disks").join("Disk.adf")
    };
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut expected = vec![0x11; ADF_BYTES];
    fs::write(&path, &expected).unwrap();

    let mut owner = library_owner();
    execute(&mut owner, writable_mount(0, "disk", &path));
    execute(&mut owner, read_only(0, true));
    if cfg!(windows) {
        let before = owner.status();
        assert!(fs::rename(&game, &renamed).is_err());
        assert!(!renamed.try_exists().unwrap());
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_eq!(owner.status().drives, before.drives);
        assert_eq!(owner.status().generation, before.generation);
        fs::rename(&path, &new_path).unwrap();
    } else {
        fs::rename(&game, &renamed).unwrap();
    }
    assert!(competing_writer(&new_path).is_err());
    let generation = owner.status().generation;
    execute(
        &mut owner,
        HostCommand::RelocateLibraryDisks {
            game_id: "game".into(),
            disk_files: vec![("disk".into(), disk_file(new_path.clone()))],
        },
    );
    assert_eq!(owner.status().generation, generation);
    assert_eq!(guest_disk_status(&mut owner, &[0x76, 0x77]) & 0x08, 0);
    assert_eq!(fs::read(&new_path).unwrap(), expected);

    execute(&mut owner, read_only(0, false));
    assert!(owner.status().drives[0].write_access);
    assert_eq!(guest_disk_status(&mut owner, &[]) & 0x08, 0x08);
    write_at_index(&mut owner, &[0x93; 512]);
    expected[..512].fill(0x93);
    assert_eq!(fs::read(&new_path).unwrap(), expected);
    assert!(!path.try_exists().unwrap());
    assert_eq!(
        saved_machine(&mut owner).header.association.mounted[0].as_deref(),
        Some("disk")
    );
    assert!(owner.take_storage_reports().is_empty());

    if cfg!(windows) {
        mount(&mut owner, 0, None, None);
        fs::rename(&game, &renamed).unwrap();
        assert!(!game.try_exists().unwrap());
        assert_eq!(
            fs::read(renamed.join("disks/Renamed Disk.adf")).unwrap(),
            expected
        );
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum WriteBarrier {
    Protect,
    Eject,
    Replace,
    Reset,
}

#[cfg(windows)]
pub(super) fn protection_settles_the_recording_and_keeps_its_reservation() {
    assert_barrier_finishes_failed_recording(WriteBarrier::Protect);
}

#[cfg(windows)]
pub(super) fn eject_discards_the_open_recording_and_releases_its_writer() {
    assert_barrier_discards_open_recording(WriteBarrier::Eject);
}

#[cfg(windows)]
pub(super) fn replacement_discards_the_open_recording_and_releases_its_writer() {
    assert_barrier_discards_open_recording(WriteBarrier::Replace);
}

#[cfg(windows)]
pub(super) fn replacement_logs_the_old_disks_failed_recording_once() {
    let directory = tempfile::tempdir().unwrap();
    let data_directory = directory.path().join("app-data");
    let (mut owner, blocking) = begin_blocked_recording(directory.path());
    assert!(!owner.status().running);
    owner.machine.floppy.finish_floppy_recording(0);
    owner.collect_disk_writes();

    let delivery = RecordingDelivery::default();
    let mut runtime =
        start_floppy_log_with_delivery(owner, &data_directory, Some(delivery.clone()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while delivery.held() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "Missing original disk recording"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(delivery.held(), 1);
    assert!(!data_directory.join("floppy-errors.log").exists());

    let reply = runtime_reply(
        &mut runtime,
        writable_mount(0, "next", &directory.path().join("next.adf")),
    );
    reply.value.unwrap();
    drop(blocking);
    assert!(!reply.status.running);
    let drive = reply.status.drives[0];
    assert!(drive.inserted && drive.write_access && !drive.read_only && !drive.write_failed);
    let HostValue::Snapshot(snapshot) = runtime_reply(&mut runtime, HostCommand::SaveSnapshot)
        .value
        .unwrap()
    else {
        panic!("Missing snapshot after replacement");
    };
    let saved = save_state::SaveState::from_json(&snapshot.json).unwrap();
    assert_eq!(saved.header.association.mounted[0].as_deref(), Some("next"));

    assert_eq!(delivery.held(), 1);
    delivery.release();
    let log = finish_floppy_log(runtime, &data_directory);
    assert_eq!(delivery.held(), 0);
    let [entry]: [&str; 1] = log.lines().collect::<Vec<_>>().try_into().unwrap();
    assert_eq!(
        entry,
        "Write disk recording | DF0 | recording.adf | The original disk mount is no longer authorized | The update did not reach storage."
    );
    assert_complete_adf(
        &directory.path().join("recording.adf"),
        &vec![0x11; ADF_BYTES],
    );
    assert_complete_adf(&directory.path().join("next.adf"), &vec![0x22; ADF_BYTES]);
}

#[cfg(windows)]
pub(super) fn reset_settles_the_recording_and_keeps_its_writer() {
    assert_barrier_finishes_failed_recording(WriteBarrier::Reset);
}

#[cfg(windows)]
fn assert_barrier_discards_open_recording(barrier: WriteBarrier) {
    let directory = tempfile::tempdir().unwrap();
    let mut owner = settle_blocked_recording(barrier, directory.path());
    assert!(!owner.status().running);
    assert!(!owner.status().drives[0].write_failed);
    assert!(!owner.machine.floppy.recording_pending(0));
    assert!(owner.take_storage_reports().is_empty());
}

#[cfg(windows)]
fn assert_barrier_finishes_failed_recording(barrier: WriteBarrier) {
    let directory = tempfile::tempdir().unwrap();
    let mut owner = settle_blocked_recording(barrier, directory.path());
    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].drive, Some(0));
    assert_eq!(reports[0].medium.as_deref(), Some("recording.adf"));
    assert_eq!(reports[0].operation, "Publish disk recording");
    let expected = [5, 32].map(|code| std::io::Error::from_raw_os_error(code).to_string());
    assert!(expected.contains(&reports[0].cause), "{}", reports[0].cause);
    assert_eq!(reports[0].outcome, StorageOutcome::NotPublished);
    assert!(!reports[0].space_exhausted && !reports[0].cause.is_empty());
    assert!(owner.take_storage_reports().is_empty());
}

#[cfg(windows)]
fn begin_blocked_recording(directory: &Path) -> (MachineOwner, fs::File) {
    use std::os::windows::fs::OpenOptionsExt;

    let original = directory.join("recording.adf");
    let later = directory.join("next.adf");
    let original_bytes = vec![0x11; ADF_BYTES];
    let later_bytes = vec![0x22; ADF_BYTES];
    fs::write(&original, &original_bytes).unwrap();
    fs::write(&later, &later_bytes).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, writable_mount(0, "recording", &original));
    assert_eq!(
        saved_machine(&mut owner).header.association.mounted[0].as_deref(),
        Some("recording")
    );

    // Keep a reader open that permits writes and denies replacing the file.
    const FILE_SHARE_READ_WRITE: u32 = 3;
    let blocking = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .open(&original)
        .unwrap();
    start_recording_with_open_write_gate(&mut owner);
    assert!(owner.machine.floppy.recording_pending(0));
    assert!(owner.status().drives[0].write_access);
    assert!(owner.take_storage_reports().is_empty());
    assert_eq!(fs::read(&original).unwrap(), original_bytes);
    (owner, blocking)
}

#[cfg(windows)]
fn settle_blocked_recording(barrier: WriteBarrier, directory: &Path) -> MachineOwner {
    let (mut owner, blocking) = begin_blocked_recording(directory);
    let original = directory.join("recording.adf");
    let later = directory.join("next.adf");
    let command = match barrier {
        WriteBarrier::Protect => read_only(0, true),
        WriteBarrier::Eject => HostCommand::MountDisk {
            drive: 0,
            read_only: true,
            file: None,
            prepared: None,
            name: None,
            disk_id: None,
        },
        WriteBarrier::Replace => writable_mount(0, "next", &later),
        WriteBarrier::Reset => HostCommand::Reset,
    };
    execute(&mut owner, command);

    assert_complete_adf(&original, &vec![0x11; ADF_BYTES]);
    assert_complete_adf(&later, &vec![0x22; ADF_BYTES]);
    drop(blocking);

    let (inserted, requested_protection, retains_old) = match barrier {
        WriteBarrier::Protect => (true, true, true),
        WriteBarrier::Eject => (false, true, false),
        WriteBarrier::Replace => (true, false, false),
        WriteBarrier::Reset => (true, false, true),
    };
    let drive = owner.status().drives[0];
    assert_eq!(drive.inserted, inserted);
    assert_eq!(drive.read_only, requested_protection);
    assert_eq!(drive.write_access, !requested_protection);
    let expected = match barrier {
        WriteBarrier::Protect | WriteBarrier::Reset => Some("recording"),
        WriteBarrier::Eject => None,
        WriteBarrier::Replace => Some("next"),
    };
    assert_eq!(
        saved_machine(&mut owner).header.association.mounted[0].as_deref(),
        expected
    );
    assert_eq!(competing_writer(&original).is_err(), retains_old);
    assert_eq!(
        competing_writer(&later).is_err(),
        matches!(barrier, WriteBarrier::Replace)
    );
    owner
}

#[cfg(windows)]
fn start_recording_with_open_write_gate(owner: &mut MachineOwner) {
    // Continue the write after a full sector so the command can settle it while
    // Paula still drives the write gate. The filler contains no further sectors.
    let (sector, program) = indexed_sector_write(0, &[0x93; 512], 8192);
    execute(
        owner,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: 0x2000,
            bytes: sector,
            restart_instruction: false,
        }),
    );
    let loop_pc = 0x10000 + program.len() as u32 - 2;
    load_guest_program(owner, program);
    let exchange = MachineOwner::new_video_exchange();
    let mut tick = 0;
    for fields in 0..=38 {
        run_field(owner, &exchange, &mut tick);
        let state = captured_state(owner);
        if state.cpu.instruction_pc() == loop_pc {
            break;
        }
        assert!(fields < 38, "The guest did not reach disk DMA setup");
    }
    run_field(owner, &exchange, &mut tick);
    let state = captured_state(owner);
    assert!(
        state.agnus.dskpt > 0x2440,
        "Paula transferred the full sector"
    );
    assert!(
        !state.floppy.pins.write_enable_high,
        "The write gate remains open"
    );
}
