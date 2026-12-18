//! Read current machine state for a detached observation reply.

use super::MachineOwner;
use crate::commands::{HostObservation, HostValue, InputObservation};
use config::FLOPPY_DRIVE_COUNT;

impl MachineOwner {
    pub(super) fn observe(&mut self, observation: HostObservation) -> Result<HostValue, String> {
        let machine = &self.machine;
        match observation {
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
            HostObservation::DiskSettlement { drive } => self.observe_disk_settlement(drive),
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
            HostObservation::StartFloppyFrame => {
                self.start_floppy_frame_observation();
                Ok(HostValue::Done)
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
            HostObservation::FloppyFrame => self.observe_floppy_frame().map(HostValue::FloppyFrame),
            #[cfg(all(
                not(target_arch = "wasm32"),
                any(test, feature = "native-test-observation")
            ))]
            HostObservation::MachineState => Ok(HostValue::MachineState(
                crate::test_support::MachineObservation::new(machine.save_state()),
            )),
            HostObservation::Input { key } => {
                let ports = &machine.game_ports;
                Ok(HostValue::Input(InputObservation {
                    ciaa_port_a_inputs: ports.sample_ciaa_port_a_inputs(),
                    potgor: ports.potgor(),
                    direction_pins: ports.pins.direction_pins,
                    fire1_pressed: [ports.fire1_port1(), ports.fire1_port2()],
                    key_held: key.map(|code| machine.keyboard.is_key_held(code)),
                    caps_lock_active: machine.keyboard.caps_lock_active,
                }))
            }
            HostObservation::Execution {
                data_register,
                word_address,
            } => {
                if data_register >= cpu::state::REGISTER_COUNT {
                    return Err("Invalid CPU register index".into());
                }
                Ok(HostValue::Execution {
                    data_register: machine.cpu.state.d_long(data_register),
                    memory_word: word_address.map(|address| {
                        machine.memory_bus.read_storage_word_debug(
                            address & machine_loop::memory_bus::MASK_PHYSICAL_ADDRESS,
                        )
                    }),
                })
            }
            HostObservation::Drive { drive, expected } => {
                if drive >= FLOPPY_DRIVE_COUNT {
                    return Err("Invalid floppy drive index".into());
                }
                let drive = machine.floppy.drive(drive);
                let tracks_match = expected
                    .map(|disk| {
                        let expected = disk
                            .tracks
                            .into_iter()
                            .map(crate::media::PreparedTrack::into_core)
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok::<_, String>(drive.tracks().as_ref().is_some_and(|present| {
                            present.len() == expected.len()
                                && present
                                    .iter()
                                    .zip(&expected)
                                    .all(|(track, expected)| tracks_match(track, expected))
                        }))
                    })
                    .transpose()?;
                Ok(HostValue::Drive {
                    inserted: drive.disk_inserted,
                    tracks_match,
                })
            }
            #[cfg(feature = "fps-benchmark")]
            HostObservation::Fps(observation) => self.observe_fps(observation).map(HostValue::Fps),
        }
    }
}

pub(in crate::worker) fn tracks_match(
    track: &machine_loop::floppy::Track,
    expected: &machine_loop::floppy::Track,
) -> bool {
    if track.timing() != expected.timing() || !track.exceptional_positions().is_empty() {
        return false;
    }
    match (track.packed_cells(), expected.packed_cells()) {
        (None, None) => true,
        (Some((bits, actual)), Some((expected_bits, expected))) if bits == expected_bits => {
            let full_bytes = (bits / 8) as usize;
            let remaining_bits = bits % 8;
            actual[..full_bytes] == expected[..full_bytes]
                && (remaining_bits == 0
                    || (actual[full_bytes] ^ expected[full_bytes]) >> (8 - remaining_bits) == 0)
        }
        _ => false,
    }
}
