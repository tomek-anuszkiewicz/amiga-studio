use super::super::super as cli;
use super::super::{measure_series, Fixture, ProgramMeasurement};
use super::{
    RoundTrip, END_MARKER, EXPECTED_COUNTS, FAST_RAM_BASE, GUARD, PACKET_START, RESTORED_START,
    ROUND_TRIP_CASE_ID, SOURCE_START, STACK_TOP,
};

const PACKETS: &str =
    include_str!("../../../../benchmarks/cpu_workloads/rle_roundtrip/packets.hex");

fn early_exit_fixture(workload: &RoundTrip) -> Result<Fixture, String> {
    // BRA.S jumps over ILLEGAL and reaches an intact end marker.
    let mut image = vec![0x60, 0x02, 0x4A, 0xFC];
    image.extend_from_slice(END_MARKER);
    workload.initialize(image, FAST_RAM_BASE, FAST_RAM_BASE + 4)
}

#[test]
fn workload_cli_selects_only_the_round_trip() -> Result<(), String> {
    let parse = |option, case, duration, series| {
        cli::parse(&[option, case, duration, series, "report.json", "--bench"].map(str::to_owned))
    };
    assert!(matches!(
        parse("--measure-workload", ROUND_TRIP_CASE_ID, "5", "2")?,
        cli::Command::MeasureRoundTrip(5, 2, path) if path == std::path::Path::new("report.json")
    ));
    assert!(parse("--measure-workload", "add/add_w_d1_d0", "5", "2").is_err());
    assert!(parse("--measure-workload", ROUND_TRIP_CASE_ID, "0", "2").is_err());
    assert!(parse("--measure-workload", ROUND_TRIP_CASE_ID, "5", "0").is_err());
    assert!(matches!(
        parse("--measure-case", "add/add_w_d1_d0", "5", "2")?,
        cli::Command::MeasureCase(id, 5, 2, _) if id == "add/add_w_d1_d0"
    ));
    Ok(())
}

#[test]
fn peak_cpu_cli_prepares_and_measures_the_same_round_trip_case() -> Result<(), String> {
    let parse =
        |option, case| cli::parse(&[option, case, "case results", "--bench"].map(str::to_owned));
    for (option, measure) in [("--prepare-peak", false), ("--measure-peak", true)] {
        assert!(matches!(
            parse(option, ROUND_TRIP_CASE_ID)?,
            cli::Command::Peak(request)
                if request.measure == measure
                    && request.case == ROUND_TRIP_CASE_ID
                    && request.directory == std::path::Path::new("case results")
        ));
        assert!(parse(option, "add/add_w_d1_d0").is_err());
    }
    Ok(())
}

#[test]
fn packet_fixture_expands_literal_and_repeat_boundaries() -> Result<(), String> {
    let workload = RoundTrip::from_packets(PACKETS)?;
    assert_eq!(workload.source.len(), 434);
    assert_eq!(workload.packets.len(), 168);
    assert_eq!(workload.checksum, 0x314F);
    assert_eq!(
        &workload.source[0..16],
        &[
            0xD6, 0xD6, 0xD6, 0xD6, 0xD6, 0x10, 0x23, 0x37, 0x40, 0x56, 0x68, 0x79, 0x82, 0x91,
            0xAF, 0xC0
        ]
    );
    assert_eq!(&workload.source[149..280], &[0xA3; 131]);
    assert_eq!(&workload.source[431..], &[0xFB, 6, 6]);
    assert!(RoundTrip::from_packets("03 11 22").is_err());
    assert!(RoundTrip::from_packets("83 11 22").is_err());
    assert!(RoundTrip::from_packets("# no bytes").is_err());
    Ok(())
}

#[test]
fn round_trip_rejects_reaching_the_marker_without_the_guest_work() -> Result<(), String> {
    let workload = RoundTrip::from_packets(PACKETS)?;
    let fixture = early_exit_fixture(&workload)?;
    let mut measurement = ProgramMeasurement::new(&fixture);
    let error = measure_series(&fixture, &mut measurement, 0, |cpu, bus, counts| {
        workload.validate_program(&fixture, cpu, bus, counts)
    })
    .err()
    .ok_or("timing accepted a branch straight to the end marker")?;
    assert_eq!(measurement.cpu.state.instruction_pc(), fixture.program_end);
    assert!(error.starts_with("compressed packets differs at offset 0:"));
    assert!(measurement.counts.is_none());
    Ok(())
}

#[test]
fn cpu_roundtrip_checks_exact_outputs_guards_state_and_work_counts() -> Result<(), String> {
    let workload = RoundTrip::from_packets(PACKETS)?;
    let fixture = early_exit_fixture(&workload)?;
    let mut cpu = fixture.initial_cpu.clone();
    let mut bus = fixture.initial_bus.memory_snapshot();
    cpu.set_pc_and_prime_prefetch(fixture.program_end, &mut bus.cpu_bus());
    cpu.state.set_d_long(0, workload.source.len() as u32);
    cpu.state.set_d_long(1, workload.packets.len() as u32);
    cpu.state.set_d_long(2, u32::from(workload.checksum));
    cpu.state.set_a_long(0, workload.packet_end());
    cpu.state.set_a_long(1, workload.restored_end());
    cpu.state.set_a_long(5, workload.packet_end());
    cpu.state.set_a_long(6, workload.restored_end());
    for (start, bytes) in [
        (PACKET_START, workload.packets.as_slice()),
        (RESTORED_START, workload.source.as_slice()),
    ] {
        for (offset, &byte) in bytes.iter().enumerate() {
            bus.write_byte_debug(start + offset as u32, byte);
        }
    }
    workload.validate(&fixture, &cpu, &bus, EXPECTED_COUNTS)?;

    for (address, expected_error) in [
        (SOURCE_START + 9, "source block differs at offset 9:"),
        (
            workload.packet_end() - 1,
            "compressed packets differs at offset",
        ),
        (
            workload.restored_end() - 1,
            "restored block differs at offset",
        ),
        (workload.packet_end(), "packet suffix guard changed"),
        (RESTORED_START - 1, "restored prefix guard changed"),
        (workload.restored_end(), "restored suffix guard changed"),
        (STACK_TOP, "stack suffix guard changed"),
        (fixture.program_end, "end marker differs at offset 0:"),
    ] {
        let original = bus.read_byte_debug(address);
        bus.write_byte_debug(address, !original);
        let error = workload
            .validate(&fixture, &cpu, &bus, EXPECTED_COUNTS)
            .expect_err("corrupt guest output was accepted");
        assert!(error.starts_with(expected_error), "{error}");
        bus.write_byte_debug(address, original);
    }
    assert_eq!(bus.read_byte_debug(workload.packet_end()), GUARD);

    cpu.state.set_d_long(2, u32::from(!workload.checksum));
    assert_eq!(
        workload
            .validate(&fixture, &cpu, &bus, EXPECTED_COUNTS)
            .as_ref()
            .map_err(String::as_str),
        Err("guest returned the wrong restored block checksum")
    );
    cpu.state.set_d_long(2, u32::from(workload.checksum));
    for counts in [
        super::ExecutionCounts {
            clocks: EXPECTED_COUNTS.clocks + 4,
            ..EXPECTED_COUNTS
        },
        super::ExecutionCounts {
            total: EXPECTED_COUNTS.total + 1,
            ..EXPECTED_COUNTS
        },
    ] {
        let error = workload
            .validate(&fixture, &cpu, &bus, counts)
            .expect_err("changed guest work count was accepted");
        assert!(error.starts_with("expected ExecutionCounts"), "{error}");
    }
    workload.validate(&fixture, &cpu, &bus, EXPECTED_COUNTS)
}
