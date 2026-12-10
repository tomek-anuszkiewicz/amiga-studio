//! Read the guest marker and field boundary in the browser observation build.

use super::MachineOwner;

impl MachineOwner {
    pub(crate) fn video_marker(&self) -> (u32, u32, u32, bool) {
        (
            self.machine.cpu.state.d_long(0),
            self.machine.cpu.state.d_long(2),
            self.machine.cpu.state.d_long(3),
            self.machine.denise.frame_cursor.field_finished,
        )
    }

    pub(crate) fn df0_disk_id(&self) -> Option<&str> {
        self.association.mounted[0].as_deref()
    }

    pub(crate) fn guest_disk_read_buffer(&self) -> Vec<u8> {
        // The valid-sector browser fixture reads 1,082 bytes at $5000.
        (0x5000..0x5000 + 1082)
            .map(|address| self.machine.physical_memory.read_chip_byte_debug(address))
            .collect()
    }
}
