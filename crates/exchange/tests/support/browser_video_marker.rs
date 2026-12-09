//! Read the guest marker and field boundary in the browser observation build.

use super::MachineOwner;

impl MachineOwner {
    pub(crate) fn video_marker(&self) -> (u32, bool) {
        (
            self.machine.cpu.state.d_long(2),
            self.machine.denise.frame_cursor.field_finished,
        )
    }
}
