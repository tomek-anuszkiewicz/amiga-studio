//! CIA and keyboard fixtures for native drive activity tests.

use crate::test_support::binary_fixture::LoadBinaryFixture;
use debugger::DebuggerSession;
use machine_loop::A500Machine;
use physical_memory::{AddressBus, BusResult};

const CIA_B_PRB: u32 = 0xbfd100;
const CIA_B_DDRB: u32 = 0xbfd300;

#[derive(Clone, Copy, Debug)]
pub enum DriveActivityFixture {
    PendingSeek,
    SelectedEmpty,
    PendingDeselection,
    SeekBeforeGuestReset,
    SeekBeforeKeyboardReset,
}

impl DriveActivityFixture {
    /// Captures the fixture with the same save format used by the running test.
    pub fn save(self) -> Result<String, String> {
        self.session()?
            .save_state_to_json()
            .map_err(|error| error.to_string())
    }

    pub(crate) fn session(self) -> Result<DebuggerSession, String> {
        let mut session = DebuggerSession::new();
        self.prepare(&mut session)?;
        Ok(session)
    }

    pub(crate) fn prepare(self, session: &mut DebuggerSession) -> Result<(), String> {
        match self {
            Self::SelectedEmpty | Self::PendingDeselection => {
                let machine = &mut session.machine;
                write_controls(machine, &[0x7f, 0x77]);
                machine.step_cycles(2);
                let drive = machine.floppy.drive(0);
                assert!(drive.selected && drive.motor_on && !drive.disk_inserted);
                if matches!(self, Self::PendingDeselection) {
                    // This CIA write has yet to reach the drive on the connector.
                    write_cia(machine, CIA_B_PRB, 0x7f);
                }
            }
            Self::PendingSeek | Self::SeekBeforeGuestReset | Self::SeekBeforeKeyboardReset => {
                prepare_pending_seek(session)?;
                if !matches!(self, Self::PendingSeek) {
                    // NOP, RESET, then an idle loop. Keyboard reset reaches the
                    // motherboard one clock after its pin is already asserted.
                    session
                        .load_binary(0x1000, &[0x4e, 0x71, 0x4e, 0x70, 0x60, 0xfe], true)
                        .map_err(|error| error.to_string())?;
                    session.machine.keyboard.pins.reset_line_asserted =
                        matches!(self, Self::SeekBeforeKeyboardReset);
                    session.machine.keyboard_reset_asserted = false;
                }
            }
        }
        Ok(())
    }
}

#[cfg(feature = "native-test-observation")]
impl super::NativeFixture {
    pub fn drive_activity(mut self, fixture: DriveActivityFixture) -> Self {
        self.drive_activity = Some(fixture);
        self
    }
}

fn prepare_pending_seek(session: &mut DebuggerSession) -> Result<(), String> {
    // Let the CPU execute an idle loop while the no-ROM fixture writes CIA-B.
    session
        .load_binary(0x1000, &[0x60, 0xfe], true)
        .map_err(|error| error.to_string())?;
    let machine = &mut session.machine;
    write_controls(machine, &[0xf5, 0xf4]);
    machine.step_cycles(10);
    write_cia(machine, CIA_B_PRB, 0xf5);
    for _ in 0..10 {
        let pins = &machine.floppy.pins;
        if pins.incoming.is_some_and(|pins| pins.control == 0xf5) {
            assert_eq!(pins.control_input, 0xf4);
            return Ok(());
        }
        machine.step_cck();
    }
    Err("STEP release was not captured".into())
}

fn write_controls(machine: &mut A500Machine, controls: &[u8]) {
    write_cia(machine, CIA_B_PRB, 0xff);
    machine.step_cck();
    write_cia(machine, CIA_B_DDRB, 0xff);
    machine.step_cck();
    for &control in controls {
        write_cia(machine, CIA_B_PRB, control);
        machine.step_cck();
    }
}

fn write_cia(machine: &mut A500Machine, address: u32, value: u8) {
    while !matches!(
        machine.memory_bus().write_byte(address, value),
        BusResult::Ready(())
    ) {
        machine.step_cck();
    }
}
