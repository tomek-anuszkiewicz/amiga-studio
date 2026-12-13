//! Prepared media validation at the drive boundary.

#[path = "support/prepared_disk.rs"]
mod prepared_disk;

use machine_loop::floppy::Track;
use prepared_disk::marked_tracks;
use save_state::machine::PreparedDisk;

#[test]
fn preparation_rejects_a_track_count_outside_the_drive_geometry() -> Result<(), String> {
    let mut tracks = marked_tracks(0x86)?;
    tracks.resize(166, Track::silent());
    let rejected = PreparedDisk::from_tracks(tracks, Some("surplus tracks".into()));
    assert_eq!(
        rejected.unwrap_err(),
        "Expected 160 floppy surfaces, got 166"
    );
    Ok(())
}
