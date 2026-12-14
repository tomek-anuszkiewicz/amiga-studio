//! Read picture publication state in browser verification builds.

use super::{FrameInfo, VideoExchange};

impl VideoExchange {
    pub(crate) fn observe_publication(&self) -> Result<(usize, Option<FrameInfo>), String> {
        let slots = self
            .slots
            .lock()
            .map_err(|_| "Picture storage is poisoned".to_string())?;
        Ok((slots.ready.len(), slots.last_publication))
    }
}
