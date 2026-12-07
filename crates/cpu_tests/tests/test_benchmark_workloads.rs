#![allow(dead_code)]

#[path = "../benches/bench_instructions/cli.rs"]
mod cli;
#[path = "../benches/bench_instructions/inventory.rs"]
mod inventory;
#[path = "../benches/bench_instructions/runner/workload_source.rs"]
mod workload_source;

#[test]
fn decoder_inventory_separates_legal_encodings_from_decode_exceptions() {
    let counts = inventory::decoder_inventory();
    assert_eq!(counts.legal_encodings + counts.decode_exceptions, 65_536);
    assert!(counts.legal_encodings > 0);
    assert!(!std::ptr::eq(
        cpu::OPCODE_DESCRIPTOR_TABLE[0x4E71].steps,
        &cpu::micro::STEPS_DECODE_EXCEPTION[..]
    ));
    assert!(std::ptr::eq(
        cpu::OPCODE_DESCRIPTOR_TABLE[0xFFFF].steps,
        &cpu::micro::STEPS_DECODE_EXCEPTION[..]
    ));
}

#[test]
fn default_add_workload_renders_each_target_and_helper_before_the_end_marker(
) -> Result<(), Box<dyn std::error::Error>> {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../../benchmarks/m68k/config.json"))?;
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../../benchmarks/m68k/add/add_w_d1_d0/case.json"
    ))?;
    let source = include_str!("../../../benchmarks/m68k/add/add_w_d1_d0/program.s");
    let target_count = config["instruction_count"]
        .as_u64()
        .ok_or("benchmark configuration needs an instruction count")?;
    let targets_per_repeat = case["instructions_per_loop"]
        .as_u64()
        .ok_or("ADD case needs an instruction count per repeat")?;
    assert_eq!(target_count, 100_000);
    assert_eq!(targets_per_repeat, 4);
    let repetitions = usize::try_from(target_count / targets_per_repeat)?;

    let rendered = workload_source::render(source, repetitions)?;
    let (_, program) = rendered.split_once("entry:").ok_or("missing entry label")?;
    let mut lines = program.lines().skip(1).map(str::trim);
    let repeated_instructions = [
        "add.w d0,d1",
        "move.l d6,d7",
        "add.w d2,d3",
        "move.l d6,d7",
        "add.w d4,d5",
        "move.l d6,d7",
        "add.w d0,d1",
        "move.l d6,d7",
    ];
    for _ in 0..repetitions {
        for expected in repeated_instructions {
            assert_eq!(lines.next(), Some(expected));
        }
    }
    assert_eq!(lines.next(), Some("dc.b \"M68K_END_MARKER!\""));
    assert_eq!(lines.next(), None);
    Ok(())
}
