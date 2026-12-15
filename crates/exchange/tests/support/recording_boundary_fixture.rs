//! Physical test writes for the worker settlement and picture boundary.

#![allow(clippy::unwrap_used)]

use super::MachineOwner;
use crate::media::{DiskBinding, DiskBindingId, DiskSource, PreparedDisk, PreparedTrack};
use config::floppy_geometry::nominal_turn_cck;
use machine_loop::floppy::{FloppyInputs, ScheduledFloppy, TRACKS_PER_DISK};

const CLOCK_HZ: u32 = config::VideoStandard::Pal.color_clock_hz();
const TURN_CCK: u32 = nominal_turn_cck(CLOCK_HZ);

impl MachineOwner {
    pub(crate) fn mount_ordered_recording_fixture(&mut self) {
        let bits = config::floppy_geometry::UniformTrackGrid::new(CLOCK_HZ).bit_count();
        let mut packed_bits = vec![0; bits.div_ceil(8) as usize];
        for bit in [0, bits - 8, bits - 1] {
            packed_bits[(bit / 8) as usize] |= 0x80 >> (bit % 8);
        }
        let mut tracks = vec![PreparedTrack::Empty; TRACKS_PER_DISK];
        tracks[0] = PreparedTrack::Sector {
            clock_hz: CLOCK_HZ,
            packed_bits,
        };
        self.mount_recording_fixture(tracks);
    }

    pub(crate) fn mount_raw_recording_fixture(&mut self) {
        let mut tracks = vec![PreparedTrack::Empty; TRACKS_PER_DISK];
        tracks[..2].fill(PreparedTrack::Raw {
            bit_count: 7,
            packed_bits: vec![0x80],
        });
        self.mount_recording_fixture(tracks);
    }

    fn mount_recording_fixture(&mut self, tracks: Vec<PreparedTrack>) {
        self.mount_disk_source(
            0,
            Some("source-id".into()),
            None,
            false,
            Some(PreparedDisk { tracks, name: None }),
            Some(DiskBinding {
                id: DiskBindingId(1),
                source: DiskSource(1),
                physical_id: 1,
                writable: true,
                name: "original.adf".into(),
            }),
        )
        .unwrap();
    }

    pub(crate) fn live_recording_gates(&self) -> usize {
        self.machine.floppy.recording_storage().unwrap().gates
    }

    pub(crate) fn recording_gate_open(&self) -> bool {
        !self.machine.floppy.pins.write_enable_high
    }

    pub(crate) fn live_recording_impulses(&self, surface: usize) -> Vec<u32> {
        self.machine.floppy.tracks(0).as_ref().unwrap()[surface].impulse_positions(CLOCK_HZ)
    }

    pub(crate) fn close_two_ordered_recordings(&mut self) {
        fn step(floppy: &mut ScheduledFloppy, gate: bool, pulse: bool) {
            floppy.capture_inputs(FloppyInputs {
                control: 0x77,
                write_enable_high: !gate,
                write_data_high: !pulse,
            });
            floppy.step_cck();
        }
        let clock = self.machine.cck;
        let floppy = &mut self.machine.floppy;
        // Drive selection latches the motor level delivered on the preceding CCK.
        floppy.capture_inputs(FloppyInputs {
            control: 0x7f,
            write_enable_high: true,
            write_data_high: true,
        });
        floppy.step_cck();
        step(floppy, false, false);
        assert!((0..=CLOCK_HZ.div_ceil(2)).any(|_| {
            floppy.step_cck();
            floppy.drive(0).is_ready()
        }));
        assert!((0..=TURN_CCK).any(|_| {
            let released = floppy.pins.index_high;
            floppy.step_cck();
            released && !floppy.pins.index_high
        }));
        // Replace the first sector pulse at CCK 8 with a pulse at CCK 11.
        // The second gate adds CCK 23 without touching the previous gate.
        for tick in 1..=12 {
            step(floppy, true, tick == 11);
        }
        step(floppy, false, false);
        for tick in 14..=24 {
            step(floppy, true, tick == 23);
        }
        step(floppy, false, false);
        floppy.rebase_cck(clock);
    }
}
