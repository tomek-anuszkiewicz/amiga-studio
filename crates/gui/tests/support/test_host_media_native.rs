#![allow(clippy::unwrap_used)]

use super::{commit_file, BoundAdf, DiskFile, DiskReads, FloppyRecording};
use crate::host_commands::{StorageFailure, StorageOutcome};
use save_state::disk_image::RecordedSector;
use std::fs;
use std::path::Path;

#[test]
fn missing_destination_at_final_check_releases_write_access() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let moved = directory.path().join("moved.adf");
    let original = vec![0x11; 901_120];
    fs::write(&path, &original).unwrap();
    let (binding, failure) = commit_with_changed_destination(&path, |destination| {
        fs::rename(destination, &moved).unwrap();
    });
    assert_eq!(failure.operation, "Write disk recording");
    assert_eq!(failure.outcome, StorageOutcome::NotPublished);
    assert!(!path.try_exists().unwrap());
    assert_eq!(fs::read(&moved).unwrap(), original);
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    assert_writer_released(&binding, &moved);
}

#[test]
fn different_destination_at_final_check_releases_write_access_without_overwriting_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mounted.adf");
    let moved = directory.path().join("moved.adf");
    let sentinel = directory.path().join("sentinel.adf");
    let original = vec![0x11; 901_120];
    let substitute = vec![0x67; 901_120];
    fs::write(&path, &original).unwrap();
    fs::write(&sentinel, &substitute).unwrap();
    let (binding, failure) = commit_with_changed_destination(&path, |destination| {
        fs::rename(destination, &moved).unwrap();
        fs::rename(&sentinel, destination).unwrap();
    });
    assert_eq!(failure.operation, "Write disk recording");
    assert_eq!(failure.outcome, StorageOutcome::NotPublished);
    assert_eq!(
        failure.cause,
        "The mounted file was replaced before publishing the update"
    );
    assert_eq!(fs::read(&moved).unwrap(), original);
    assert_eq!(fs::read(&path).unwrap(), substitute);
    assert!(!sentinel.try_exists().unwrap());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    assert_writer_released(&binding, &moved);
}

fn commit_with_changed_destination(
    path: &Path,
    change: impl FnOnce(&Path),
) -> (BoundAdf, StorageFailure) {
    let mut binding = DiskReads::default()
        .open(&DiskFile::Native(path.to_owned()), true)
        .unwrap()
        .binding;
    let recording = FloppyRecording {
        drive: 0,
        sectors: vec![RecordedSector {
            track: 0,
            sector: 0,
            data: [0x93; 512],
        }],
        raw: None,
    };

    let failure = commit_file(&mut binding, &recording, change).unwrap_err();
    (binding, failure)
}

fn assert_writer_released(binding: &BoundAdf, moved: &Path) {
    assert!(
        !binding.writable,
        "The mounted file is no longer at its path"
    );
    assert!(binding.write_handle.is_none());
    DiskReads::default()
        .open(&DiskFile::Native(moved.to_owned()), true)
        .unwrap();
}
