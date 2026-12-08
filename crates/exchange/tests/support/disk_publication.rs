//! Test control immediately before the final native publication check.

use super::{ClosedTrack, StorageFailure};

pub(super) fn authorize(track: &ClosedTrack) -> Result<(), StorageFailure> {
    if let Some((started, release)) = &track.publication {
        let closed = |error: String| StorageFailure::unpublished("Write disk recording", error);
        started
            .send_blocking(())
            .map_err(|error| closed(error.to_string()))?;
        release
            .recv_blocking()
            .map_err(|error| closed(error.to_string()))?;
    }
    track.authorize()
}
