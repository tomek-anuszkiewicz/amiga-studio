use super::*;
use exchange::machine_config::{VideoStandard, FLOPPY_DRIVE_COUNT};
use floppy_image::FORMATTED_DISK_BYTES;

fn request(kind: MediaReadKind, drive: usize, read_only: bool) -> ReadMedia {
    ReadMedia {
        request: 1,
        generation: 1,
        drive,
        disk_id: "disk".into(),
        video: VideoStandard::Pal,
        read_only,
        kind,
        error_context: String::new(),
    }
}

fn read(host: &GuiDiskHost, request: &ReadMedia) -> ReadResult {
    read_media(&host.state, &host.reservations, request, |_| {})
}

fn writer(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().write(true).open(path)?;
    #[cfg(unix)]
    file.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => io::ErrorKind::WouldBlock.into(),
        fs::TryLockError::Error(error) => error,
    })?;
    Ok(file)
}

#[test]
fn protecting_a_mount_preserves_its_reservation_when_the_path_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let moved = directory.path().join("original.adf");
    let original = vec![0xA5; FORMATTED_DISK_BYTES];
    let replacement = vec![0x5A; FORMATTED_DISK_BYTES];
    fs::write(&path, &original).unwrap();
    let host = GuiDiskHost::default();
    let source = disk_file(path.clone());
    let (_, binding, _) = read(&host, &request(MediaReadKind::Open { source }, 0, false)).unwrap();
    let binding = binding.unwrap();
    assert!(binding.writable);
    assert!(writer(&path).is_err());

    fs::rename(&path, &moved).unwrap();
    let refresh = MediaReadKind::Refresh {
        binding: binding.id,
    };
    assert!(read(&host, &request(refresh.clone(), 0, false)).is_err());

    fs::write(&path, &replacement).unwrap();
    assert!(read(&host, &request(refresh.clone(), 0, false))
        .unwrap_err()
        .contains("different file identity"));
    let (disk, protected, _) = read(&host, &request(refresh, 0, true)).unwrap();
    assert!(disk.is_none(), "The live track contents can remain mounted");
    let protected = protected.unwrap();
    assert!(!protected.writable);
    assert_eq!(protected.physical_id, binding.physical_id);
    assert_eq!(protected.source, binding.source);
    host.state.lock().unwrap().remove(binding.id);
    assert!(
        writer(&moved).is_err(),
        "Protection released the original reservation"
    );
    assert_eq!(fs::read(&moved).unwrap(), original);
    assert_eq!(fs::read(&path).unwrap(), replacement);
    host.state.lock().unwrap().remove(protected.id);
    drop(writer(&moved).unwrap());
}

#[test]
fn validates_an_unmounted_relocation_without_holding_a_file_reservation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("moved.adf");
    let host = GuiDiskHost::default();
    let source = disk_file(path.clone());
    let request = request(
        MediaReadKind::ValidateRelocation { source },
        FLOPPY_DRIVE_COUNT,
        true,
    );
    assert!(read(&host, &request).is_err());
    fs::write(&path, [0; 9]).unwrap();
    assert_eq!(
        read(&host, &request).unwrap_err(),
        "Unsupported ADF length: 9 bytes"
    );
    fs::write(&path, vec![0; FORMATTED_DISK_BYTES]).unwrap();
    assert_eq!(read(&host, &request).unwrap(), (None, None, None));
    drop(writer(&path).unwrap());
}

fn mounted_disk(host: &GuiDiskHost, path: &Path, mount_id: u64) -> Result<MountAccepted, String> {
    let source = disk_file(path.to_owned());
    let request = request(MediaReadKind::Open { source }, 0, false);
    let (_, binding, _) = read(host, &request)
        .map_err(|error| format!("Could not mount {}: {error}", path.display()))?;
    let binding = binding.ok_or_else(|| format!("No binding for {}", path.display()))?;
    let mount = MountAccepted {
        mount_id,
        binding: binding.id,
        drive: request.drive,
        disk_id: binding.name,
    };
    host.state
        .lock()
        .map_err(|error| {
            format!(
                "Could not register the mount for {}: {error}",
                path.display()
            )
        })?
        .bindings
        .get_mut(&mount.binding)
        .ok_or_else(|| format!("Could not find the mount binding for {}", path.display()))?
        .mount = Some(mount.clone());
    Ok(mount)
}

fn recording(mount: &MountAccepted, sequence: u64, image: &[u8]) -> Result<CompletedTrack, String> {
    let tracks = floppy_image::prepare_tracks(image, floppy_image::VideoStandard::Pal)?;
    let Some(floppy_image::PreparedTrack::Sector { packed_bits }) = tracks.first() else {
        return Err("Expected an ordinary sector-backed fixture".into());
    };
    Ok(exchange::test_support::completed_track(
        mount.clone(),
        sequence,
        0,
        VideoStandard::Pal.color_clock_hz(),
        packed_bits.clone(),
        Vec::new(),
    ))
}

fn target(host: &GuiDiskHost, track: &CompletedTrack) -> Result<Publication, String> {
    host.state
        .lock()
        .map_err(|error| format!("Could not read the publication registry: {error}"))?
        .publication_for(track)
        .map(|(_, target)| target)
        .ok_or_else(|| {
            format!(
                "No publication target for recording {} on {}",
                track.sequence(),
                track.name()
            )
        })
}

#[test]
fn the_replaced_file_stays_reserved_after_atomic_publication_and_read_only_selection(
) -> Result<(), String> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let original = vec![0x11; FORMATTED_DISK_BYTES];
    let mut expected = original.clone();
    expected[..512].fill(0x93);
    fs::write(&path, &original).unwrap();
    let host = GuiDiskHost::default();
    let mounted = mounted_disk(&host, &path, 1)?;
    let track = recording(&mounted, 1, &expected)?;
    target(&host, &track)?.publish(&track).unwrap();
    assert_eq!(fs::read(&path).unwrap(), expected);
    assert!(writer(&path).is_err(), "The new file lost its reservation");

    let refresh = MediaReadKind::Refresh {
        binding: mounted.binding,
    };
    let (_, protected, _) = read(&host, &request(refresh.clone(), 0, true)).unwrap();
    let protected = protected.unwrap();
    assert!(!protected.writable);
    host.state.lock().unwrap().remove(mounted.binding);
    assert!(
        writer(&path).is_err(),
        "Read-only selection released the file"
    );
    let (fresh, writable, _) = read(
        &host,
        &request(
            MediaReadKind::Refresh {
                binding: protected.id,
            },
            0,
            false,
        ),
    )
    .unwrap();
    assert!(writable.as_ref().unwrap().writable);
    assert_eq!(
        writable.as_ref().unwrap().physical_id,
        protected.physical_id
    );
    assert_eq!(
        fresh,
        Some(
            crate::disk_storage::prepare_disk(
                &expected,
                VideoStandard::Pal,
                path.to_str().map(str::to_owned),
            )
            .unwrap()
        )
    );

    host.state.lock().unwrap().remove(protected.id);
    host.state.lock().unwrap().remove(writable.unwrap().id);
    drop(writer(&path).unwrap());
    Ok(())
}

#[test]
fn a_late_recording_cannot_write_to_a_replacement_mount() -> Result<(), String> {
    let directory = tempfile::tempdir().unwrap();
    let original_path = directory.path().join("original.adf");
    let replacement_path = directory.path().join("replacement.adf");
    let original = vec![0x11; FORMATTED_DISK_BYTES];
    let mut first_update = original.clone();
    first_update[..512].fill(0x93);
    let replacement = vec![0x77; FORMATTED_DISK_BYTES];
    fs::write(&original_path, &original).unwrap();
    fs::write(&replacement_path, &replacement).unwrap();

    let (observed, publications) = async_channel::bounded(2);
    let host = GuiDiskHost::default().with_publication_observer(Box::new(move |track| {
        observed.try_send(track.sequence()).unwrap();
        Ok(())
    }));
    let original_mount = mounted_disk(&host, &original_path, 1)?;
    let first_track = recording(&original_mount, 1, &first_update)?;
    target(&host, &first_track)?.publish(&first_track).unwrap();
    let late_track = recording(&original_mount, 2, &original)?;
    let delayed_target = target(&host, &late_track)?;
    host.state.lock().unwrap().remove(original_mount.binding);
    let replacement_mount = mounted_disk(&host, &replacement_path, 2)?;
    assert_eq!(replacement_mount.drive, original_mount.drive);
    assert_ne!(replacement_mount.binding, original_mount.binding);

    assert!(host
        .state
        .lock()
        .unwrap()
        .publication_for(&late_track)
        .is_none());
    let failure = delayed_target.publish(&late_track).unwrap_err();
    assert_eq!(
        failure.outcome,
        exchange::commands::StorageOutcome::NotPublished
    );
    assert_eq!(
        failure.cause,
        "The original disk mount is no longer authorized"
    );
    assert_eq!(fs::read(&original_path).unwrap(), first_update);
    assert_eq!(fs::read(&replacement_path).unwrap(), replacement);
    assert_eq!(publications.try_recv().unwrap(), 1);
    assert_eq!(
        publications.try_recv(),
        Err(async_channel::TryRecvError::Empty)
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn a_second_complete_track_can_publish_both_guest_changes_after_a_failed_rename(
) -> Result<(), String> {
    use std::os::windows::fs::OpenOptionsExt;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("first.adf");
    let original = vec![0x11; FORMATTED_DISK_BYTES];
    let mut first = original.clone();
    first[..512].fill(0x93);
    let mut second = first.clone();
    second[512..1024].fill(0x36);
    fs::write(&path, &original).unwrap();

    let host = GuiDiskHost::default();
    let mounted = mounted_disk(&host, &path, 1)?;
    const SHARE_READ_WRITE: u32 = 3;
    let blocking = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ_WRITE)
        .open(&path)
        .unwrap();
    let first_track = recording(&mounted, 1, &first)?;
    let failure = target(&host, &first_track)?
        .publish(&first_track)
        .unwrap_err();
    assert_eq!(failure.operation, "Publish disk recording");
    assert_eq!(
        failure.outcome,
        exchange::commands::StorageOutcome::NotPublished
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    drop(blocking);

    let second_track = recording(&mounted, 2, &second)?;
    assert_eq!(second_track.drive(), 0);
    assert_eq!(second_track.name(), "first.adf");
    target(&host, &second_track)?
        .publish(&second_track)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), second);
    assert!(writer(&path).is_err());
    Ok(())
}

#[cfg(windows)]
fn change_file_access(path: &Path, args: [&str; 2]) -> Result<(), String> {
    let result = std::process::Command::new("icacls")
        .arg(path)
        .args(args)
        .output()
        .map_err(|error| format!("Could not run icacls for {}: {error}", path.display()))?;
    assert!(
        result.status.success(),
        "icacls {args:?} failed for {} ({}): {}{}",
        path.display(),
        result.status,
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr),
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn denying_data_writes_keeps_the_file_readable_but_refuses_publication_and_writable_mounts(
) -> Result<(), String> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let original = vec![0x11; FORMATTED_DISK_BYTES];
    let mut update = original.clone();
    update[..512].fill(0x93);
    fs::write(&path, &original).unwrap();
    let host = GuiDiskHost::default();
    let mounted = mounted_disk(&host, &path, 1)?;

    // Keep both read and delete rights while denying writes to Everyone.
    change_file_access(&path, ["/deny", "*S-1-1-0:(WD,AD)"])?;
    assert!(!fs::metadata(&path).unwrap().permissions().readonly());
    let track = recording(&mounted, 1, &update)?;
    let publication = target(&host, &track)?;
    let failure = publication.publish(&track).unwrap_err();
    assert_eq!(
        failure.outcome,
        exchange::commands::StorageOutcome::NotPublished
    );
    assert!(!publication.writable.load(Ordering::Acquire));
    assert_eq!(fs::read(&path).unwrap(), original);

    let (_, protected, _) = read(
        &host,
        &request(
            MediaReadKind::Refresh {
                binding: mounted.binding,
            },
            0,
            true,
        ),
    )
    .unwrap();
    let protected = protected.unwrap();
    host.state.lock().unwrap().remove(mounted.binding);
    assert!(!protected.writable);
    assert!(read(
        &host,
        &request(
            MediaReadKind::Refresh {
                binding: protected.id
            },
            0,
            false
        ),
    )
    .is_err());

    let source = disk_file(path.clone());
    let open = MediaReadKind::Open { source };
    host.state.lock().unwrap().remove(protected.id);
    assert!(read(&host, &request(open.clone(), 0, false)).is_err());
    let (disk, read_only, _) = read(&host, &request(open, 0, true)).unwrap();
    assert!(disk.is_some() && !read_only.unwrap().writable);
    assert_eq!(fs::read(&path).unwrap(), original);
    change_file_access(&path, ["/remove:d", "*S-1-1-0"])?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn denying_read_access_prevents_publication_and_keeps_the_original_reservation(
) -> Result<(), String> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let original = vec![0x11; FORMATTED_DISK_BYTES];
    let mut update = original.clone();
    update[..512].fill(0x93);
    fs::write(&path, &original).unwrap();
    let host = GuiDiskHost::default();
    let mounted = mounted_disk(&host, &path, 1)?;
    let track = recording(&mounted, 1, &update)?;

    change_file_access(&path, ["/deny", "*S-1-1-0:(RD)"])?;
    assert_eq!(
        File::open(&path).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    let publication = target(&host, &track)?;
    let failure = publication.publish(&track).unwrap_err();
    change_file_access(&path, ["/remove:d", "*S-1-1-0"])?;
    assert_eq!(
        failure.outcome,
        exchange::commands::StorageOutcome::NotPublished
    );
    assert!(!publication.writable.load(Ordering::Acquire));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(writer(&path).is_err());
    host.state.lock().unwrap().remove(mounted.binding);
    drop(writer(&path).unwrap());
    Ok(())
}
