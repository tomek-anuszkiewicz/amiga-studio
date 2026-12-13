#![allow(dead_code)]

use machine_loop::floppy::{Track, TRACKS_PER_DISK};
use save_state::machine::PreparedDisk;

pub fn marked_tracks(marker: u8) -> Result<Vec<Track>, String> {
    let mut tracks = vec![Track::silent(); TRACKS_PER_DISK];
    tracks[0] = Track::from_packed_revolution(8, vec![marker])?;
    Ok(tracks)
}

pub fn prepared(marker: u8, locator: Option<&str>) -> Result<PreparedDisk, String> {
    PreparedDisk::from_tracks(marked_tracks(marker)?, locator.map(str::to_owned))
}
