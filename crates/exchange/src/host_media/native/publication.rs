use super::{ClosedTrack, StorageFailure};

pub(super) fn authorize(track: &ClosedTrack) -> Result<(), StorageFailure> {
    track.authorize()
}
