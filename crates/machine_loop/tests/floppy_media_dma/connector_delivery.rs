use super::{
    advance_drive_clock, align_to_index, collect_tracks, common, A500Machine, A500State,
    VideoStandard,
};
use config::cia_reg::cia_b::REGISTER_PRB;

const BOTH: u8 = 0x67;
const DF0: u8 = 0x77;
const OPEN_TICKS: u64 = 21;

fn capture_deselection_and_write_gate() -> A500Machine {
    let standard = VideoStandard::Pal;
    let mut m = A500Machine::new(config::A500Config::standard_1mb(standard));
    m.cpu.state.set_stopped(true);
    let raw = floppy::Track::from_packed_revolution(100_000, vec![0xff; 12_500]).unwrap();
    let silent = floppy::Track::silent();
    let mut tracks = vec![silent; 160];
    tracks[0] = raw;
    m.floppy
        .set_connections([true, true, false, false])
        .unwrap();
    for index in 0..2 {
        m.floppy
            .drive_mut(index)
            .insert_disk(floppy::FloppyDisk::from_tracks(tracks.clone()).unwrap());
    }
    m.floppy.enable_floppy_recording_observer();
    common::cia::configure_drive_control_outputs(&mut m);
    common::cia::write_byte(&mut m, REGISTER_PRB, 0x7f);
    common::cia::write_byte(&mut m, REGISTER_PRB, BOTH);
    m.step_cycles(2);
    advance_drive_clock(&mut m, standard.color_clock_hz().div_ceil(2));
    assert!(m.floppy.drive(0).is_ready() && m.floppy.drive(1).is_ready());

    // Park the motherboard one CCK before the CIA's write takes effect.
    // Align both drives so their first raw transition after INDEX is due at N+1.
    common::cia::accept_write(&mut m, REGISTER_PRB, DF0);
    align_to_index(&mut m, standard);
    advance_drive_clock(&mut m, 6);
    for select in [DF0, 0x6f] {
        let mut separate = m.floppy.clone();
        separate.capture_inputs(floppy::FloppyInputs {
            control: select,
            write_data_high: true,
            write_enable_high: true,
        });
        separate.step_cck();
        assert!(separate.pins.read_data_high);
        separate.step_cck();
        assert!(!separate.pins.read_data_high);
    }

    // Supply Paula's output levels at their source. The motherboard captures
    // them along with the CIA's completed write at the end of N.
    m.floppy.take_activity();
    m.memory_bus.paula.pins.disk_write_enable = true;
    m.step_cck();
    assert_eq!(m.floppy.pins.control_input, BOTH);
    assert!(m.floppy.pins.write_enable_high && m.floppy.pins.read_data_high);
    assert!(m.floppy.drive(0).selected && m.floppy.drive(1).selected);
    assert_eq!(
        m.floppy.pins.incoming,
        Some(floppy::FloppyInputs {
            control: DF0,
            write_enable_high: false,
            write_data_high: true,
        })
    );
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    m
}

fn observe_delivery(m: &mut A500Machine, repeated_writes: bool) -> Vec<(u64, bool, bool)> {
    let recovery = (u64::from(VideoStandard::Pal.color_clock_hz()) * 1_200).div_ceil(1_000_000);
    // Tick 1 is angular tick 8 from INDEX. Gate closure starts the full recovery delay.
    let eligible = 7 + OPEN_TICKS + 1 + recovery;
    // The first accepted sample places the old bits on the local PAL grid.
    const TURN: u64 = 709_379;
    const CELLS: u64 = 101_339;
    let first_cell = (eligible - 1) * CELLS / TURN + 1;
    let first_read = (first_cell * TURN).div_ceil(CELLS) - 7;
    let mut edges = Vec::new();
    let mut levels = (true, true);
    for tick in 1..=first_read + 2 {
        // The pulse captured on tick 1 arrives on tick 2, one CCK beyond
        // the original bit boundary. High data erases the other positions.
        m.memory_bus.paula.pins.disk_write_high = tick != 1;
        m.memory_bus.paula.pins.disk_write_enable = tick < OPEN_TICKS;
        if repeated_writes && (tick == 4 || tick == 14) {
            assert!(m.memory_bus.cia_b.set_prb(DF0));
        }
        m.step_cck();
        assert!(m.floppy.drive(0).selected && !m.floppy.drive(1).selected);
        assert_eq!(
            m.floppy.pins.write_enable_high,
            tick > OPEN_TICKS,
            "gate at {tick}"
        );
        assert_eq!(
            m.floppy.pins.write_data_high,
            tick != 2,
            "write data at {tick}"
        );
        assert_eq!(
            m.floppy.pins.read_data_high,
            tick != first_read,
            "read at {tick}"
        );
        assert_eq!(
            m.floppy.take_activity(),
            [
                tick <= OPEN_TICKS || tick == first_read,
                false,
                false,
                false
            ]
        );
        let next = (
            m.floppy.pins.write_enable_high,
            m.floppy.pins.read_data_high,
        );
        if next != levels {
            edges.push((tick, next.0, next.1));
            levels = next;
        }
    }
    edges
}

#[test]
fn simultaneous_selection_and_gate_delivery_survives_clone_and_full_snapshot() {
    let mut original = capture_deselection_and_write_gate();
    let original_df1 = original.floppy.tracks(1).clone();
    let mut duplicate = original.clone();
    let mut repeated = original.clone();
    let saved: A500State =
        serde_json::from_slice(&serde_json::to_vec(&original.save_state()).unwrap()).unwrap();
    assert!(saved.floppy.drives[0].selected && saved.floppy.drives[1].selected);
    assert!(saved.floppy.pins.write_enable_high);
    let mut restored = A500Machine::new(saved.config.clone());
    restored.floppy.enable_floppy_recording_observer();
    restored.load_owned_state(saved);

    let edges = observe_delivery(&mut original, false);
    assert_eq!(edges.len(), 4);
    assert_eq!(observe_delivery(&mut duplicate, false), edges);
    assert_eq!(observe_delivery(&mut repeated, true), edges);
    assert_eq!(observe_delivery(&mut restored, false), edges);
    let records = collect_tracks(&mut original);
    assert_eq!(records.len(), 1);
    let (drive, surface, track) = &records[0];
    assert_eq!((*drive, *surface), (0, 0));
    assert_eq!(track.exceptional_positions(), [9]);
    assert_eq!(
        (8..=7 + OPEN_TICKS as u32)
            .filter(|&position| track.pulse_at(position, VideoStandard::Pal.color_clock_hz()))
            .collect::<Vec<_>>(),
        [9]
    );
    for m in [&mut duplicate, &mut repeated, &mut restored] {
        assert_eq!(collect_tracks(m), records);
        assert!(m.floppy == original.floppy);
    }
    assert_eq!(original.floppy.tracks(1), &original_df1);
    assert_ne!(original.floppy.tracks(0), &original_df1);
    // Read the same physical positions after one turn, separately for each
    // drive. DF0 retains the new pulse and resumes at its normalized boundary.
    for (index, select) in [(0, DF0), (1, 0x6f)] {
        let mut m = original.clone();
        common::cia::write_byte(&mut m, REGISTER_PRB, select);
        m.step_cycles(2);
        align_to_index(&mut m, VideoStandard::Pal);
        let mut pulses = Vec::new();
        for angle in 1..=31 {
            m.step_cck();
            if !m.floppy.pins.read_data_high {
                pulses.push(angle);
            }
        }
        assert_eq!(
            pulses,
            if index == 0 {
                vec![9, 29]
            } else {
                vec![8, 15, 22, 29]
            }
        );
    }
}
