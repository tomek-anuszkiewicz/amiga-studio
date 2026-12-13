//! Picture storage shared by native worker tests and GUI fixtures.

use super::MachineOwner;
use crate::video::VideoExchange;
use machine_loop::denise::frame_builder::FRAME_BUFFER_CAPACITY;

impl MachineOwner {
    pub(crate) fn new_video_exchange() -> VideoExchange {
        VideoExchange::new(vec![0; FRAME_BUFFER_CAPACITY])
    }
}
