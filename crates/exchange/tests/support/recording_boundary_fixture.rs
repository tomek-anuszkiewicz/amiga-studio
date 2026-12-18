//! Physical test writes for the worker settlement and picture boundary.

#![allow(clippy::unwrap_used)]

use super::MachineOwner;
use crate::commands::CompletedTrack;
use crate::media::{DiskBinding, DiskBindingId, DiskSource, PreparedDisk, PreparedTrack};
use config::floppy_geometry::nominal_turn_cck;
use machine_loop::floppy::{FloppyInputs, ScheduledFloppy, TRACKS_PER_DISK};
use std::ops::RangeInclusive;

const CLOCK_HZ: u32 = config::VideoStandard::Pal.color_clock_hz();
const TURN_CCK: u32 = nominal_turn_cck(CLOCK_HZ);

impl MachineOwner {
    pub(crate) fn mount_ordered_recording_fixture(&mut self) {
        self.mount_ordered_recording_drive(0);
    }

    pub(crate) fn mount_ordered_recording_drive(&mut self, drive: usize) {
        if drive == 1 {
            self.machine
                .floppy
                .set_connections([true, true, false, false])
                .unwrap();
        }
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
        tracks[1] = PreparedTrack::Sector {
            clock_hz: CLOCK_HZ,
            packed_bits: vec![0; bits.div_ceil(8) as usize],
        };
        self.mount_recording_fixture(drive, tracks);
    }

    pub(crate) fn mount_raw_recording_fixture(&mut self) {
        let mut tracks = vec![PreparedTrack::Empty; TRACKS_PER_DISK];
        tracks[..2].fill(PreparedTrack::Raw {
            bit_count: 7,
            packed_bits: vec![0x80],
        });
        self.mount_recording_fixture(0, tracks);
    }

    fn mount_recording_fixture(&mut self, drive: usize, tracks: Vec<PreparedTrack>) {
        let (disk, name) = if drive == 0 {
            ("source-id", "original.adf")
        } else {
            ("control-id", "control.adf")
        };
        let binding = drive as u64 + 1;
        self.mount_disk_source(
            drive,
            Some(disk.into()),
            None,
            false,
            Some(PreparedDisk { tracks, name: None }),
            Some(DiskBinding {
                id: DiskBindingId(binding),
                source: DiskSource(binding),
                physical_id: binding,
                writable: true,
                name: name.into(),
            }),
        )
        .unwrap();
    }

    pub(crate) fn pending_recording_tracks(&self) -> usize {
        self.machine.floppy.pending_track_count().unwrap()
    }

    pub(crate) fn collect_fixture_tracks(&mut self) {
        self.collect_disk_writes();
    }

    pub(crate) fn ready_fixture_tracks(&self) -> &[CompletedTrack] {
        &self.disks.ready
    }

    pub(crate) fn recording_gate_open(&self) -> bool {
        !self.machine.floppy.pins.write_enable_high
    }

    pub(crate) fn live_recording_impulses(&self, surface: usize) -> Vec<u32> {
        let track = &self.machine.floppy.tracks(0).as_ref().unwrap()[surface];
        (0..TURN_CCK)
            .filter(|&tick| track.pulse_at(tick, CLOCK_HZ))
            .collect()
    }

    pub(crate) fn index_before_recording(&mut self, drive: usize) {
        let clock = self.machine.cck;
        let floppy = &mut self.machine.floppy;
        // Drive selection latches the motor level delivered on the preceding CCK.
        floppy.capture_inputs(FloppyInputs {
            control: 0x7f,
            write_enable_high: true,
            write_data_high: true,
        });
        floppy.step_cck();
        step(floppy, drive, 0, false, false);
        assert!((0..=CLOCK_HZ.div_ceil(2)).any(|_| {
            floppy.step_cck();
            floppy.drive(drive).is_ready()
        }));
        assert!((0..=TURN_CCK).any(|_| {
            let released = floppy.pins.index_high;
            floppy.step_cck();
            released && !floppy.pins.index_high
        }));
        floppy.rebase_cck(clock);
    }

    pub(crate) fn record_fixture_pulse(
        &mut self,
        drive: usize,
        surface: usize,
        ticks: RangeInclusive<u32>,
        pulse: u32,
    ) {
        let floppy = &mut self.machine.floppy;
        for tick in ticks {
            step(floppy, drive, surface, true, tick == pulse);
        }
        floppy.rebase_cck(self.machine.cck);
    }

    pub(crate) fn close_fixture_gate(&mut self, drive: usize, surface: usize) {
        let floppy = &mut self.machine.floppy;
        step(floppy, drive, surface, false, false);
        floppy.rebase_cck(self.machine.cck);
    }

    pub(crate) fn close_two_ordered_recordings(&mut self) {
        self.index_before_recording(0);
        self.record_fixture_pulse(0, 0, 1..=12, 11);
        self.close_fixture_gate(0, 0);
        self.record_fixture_pulse(0, 0, 14..=24, 23);
        self.close_fixture_gate(0, 0);
    }
}

fn step(floppy: &mut ScheduledFloppy, drive: usize, surface: usize, gate: bool, pulse: bool) {
    let side = if surface == 0 { 4 } else { 0 };
    floppy.capture_inputs(FloppyInputs {
        control: (0x7b | side) & !(1 << (drive + 3)),
        write_enable_high: !gate,
        write_data_high: !pulse,
    });
    floppy.step_cck();
}
