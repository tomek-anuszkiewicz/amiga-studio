#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::reporting::resolve_results_dir;
use common::schema::SingleStepTest;
use common::singlestep_runner::is_cmpm_postinc_opcode;
use common::singlestep_runner::{run_test_file, run_test_file_filtered};

/// Executes a software-generated Tom Harte reference group.
fn run_test(name: &str) {
    let harte_path = format!("ref_src/SingleStepTests-680x0/68000/v1/{}.json", name);

    let harte_res = run_test_file(&harte_path, &resolve_results_dir()).unwrap_or_else(|err| {
        panic!(
            "Failed to open/parse Real 68k test '{}': {}",
            harte_path, err
        )
    });
    let (passed, failed) = harte_res;
    assert!(
        passed > 0,
        "No Real 68k tests passed for {} (total executed: {})",
        name,
        passed + failed
    );
    assert_eq!(
        failed,
        0,
        "Real 68k (Tom Harte) tests failed for {}: {}/{} failed",
        name,
        failed,
        passed + failed
    );
}

/// Executes a filtered software-generated Tom Harte reference group.
fn run_test_filtered<F>(name: &str, filter: F)
where
    F: Fn(&SingleStepTest) -> bool + Copy,
{
    let harte_path = format!("ref_src/SingleStepTests-680x0/68000/v1/{}.json", name);

    let harte_res = run_test_file_filtered(&harte_path, &resolve_results_dir(), "CMPM", filter)
        .unwrap_or_else(|err| {
            panic!(
                "Failed to open/parse Real 68k test '{}': {}",
                harte_path, err
            )
        });
    let (passed, failed) = harte_res;
    assert!(
        passed > 0,
        "No Real 68k tests passed for {} (total executed: {})",
        name,
        passed + failed
    );
    assert_eq!(
        failed,
        0,
        "Real 68k (Tom Harte) tests failed for {}: {}/{} failed",
        name,
        failed,
        passed + failed
    );
}

// ============================================================================
// System, Control Flow & Exceptions (Microcode Archetypes)
// ============================================================================

fn test_nop() {
    run_test("NOP");
}

fn test_rts() {
    run_test("RTS");
}

fn test_trap() {
    run_test("TRAP");
}

fn test_bcc() {
    run_test("Bcc");
}

fn test_bsr() {
    run_test("BSR");
}

fn test_jmp() {
    run_test("JMP");
}

fn test_jsr() {
    run_test("JSR");
}

fn test_pea() {
    run_test("PEA");
}

fn test_move_w() {
    run_test("MOVE.w");
}

fn test_move_q() {
    run_test("MOVE.q");
}

fn test_movea_w() {
    run_test("MOVEA.w");
}

fn test_movea_l() {
    run_test("MOVEA.l");
}

fn test_movem_w() {
    run_test("MOVEM.w");
}

fn test_movem_l() {
    run_test("MOVEM.l");
}

// ============================================================================
// Integer & Extended Arithmetic (ADD, ADDA, ADDX Archetypes)
// ============================================================================

fn test_add_b() {
    run_test("ADD.b");
}

fn test_add_w() {
    run_test("ADD.w");
}

fn test_add_l() {
    run_test("ADD.l");
}

fn test_adda_w() {
    run_test("ADDA.w");
}

fn test_adda_l() {
    run_test("ADDA.l");
}

fn test_addx_b() {
    run_test("ADDX.b");
}

fn test_addx_w() {
    run_test("ADDX.w");
}

fn test_addx_l() {
    run_test("ADDX.l");
}

fn test_sub_b() {
    run_test("SUB.b");
}

fn test_sub_w() {
    run_test("SUB.w");
}

fn test_sub_l() {
    run_test("SUB.l");
}

fn test_suba_w() {
    run_test("SUBA.w");
}

fn test_suba_l() {
    run_test("SUBA.l");
}

fn test_subx_b() {
    run_test("SUBX.b");
}

fn test_subx_w() {
    run_test("SUBX.w");
}

fn test_subx_l() {
    run_test("SUBX.l");
}

// ============================================================================
// Logic Operations (NOT, AND, OR, EOR Archetypes)
// ============================================================================

fn test_not_b() {
    run_test("NOT.b");
}

fn test_not_w() {
    run_test("NOT.w");
}

fn test_not_l() {
    run_test("NOT.l");
}

fn test_and_b() {
    run_test("AND.b");
}

fn test_and_w() {
    run_test("AND.w");
}

fn test_and_l() {
    run_test("AND.l");
}

fn test_or_b() {
    run_test("OR.b");
}

fn test_or_w() {
    run_test("OR.w");
}

fn test_or_l() {
    run_test("OR.l");
}

fn test_eor_b() {
    run_test("EOR.b");
}

fn test_eor_w() {
    run_test("EOR.w");
}

fn test_eor_l() {
    run_test("EOR.l");
}

// ============================================================================
// Bit Manipulation (BSET Archetype)
// ============================================================================

fn test_bset() {
    run_test("BSET");
}

// ============================================================================
// Shifts & Rotates (ASL Archetype)
// ============================================================================

fn test_asl_b() {
    run_test("ASL.b");
}

fn test_asl_w() {
    run_test("ASL.w");
}

fn test_asl_l() {
    run_test("ASL.l");
}

// ============================================================================
// Comparisons (CMPM Archetype)
// NOTE (ROADMAP Batch 1.3): `CMP.<size>.json` contains both standard `CMP` and `CMPM`.
// Once standard `CMP`, `CMPA`, and `CMPI` are implemented, add `test_cmp_b`,
// `test_cmp_w`, and `test_cmp_l` for the full files while retaining or adjusting
// these `CMPM`-filtered tests.
// ============================================================================

fn test_cmpm_b() {
    run_test_filtered("CMP.b", |t| is_cmpm_postinc_opcode(t.initial.prefetch[0]));
}

fn test_cmpm_w() {
    run_test_filtered("CMP.w", |t| is_cmpm_postinc_opcode(t.initial.prefetch[0]));
}

fn test_cmpm_l() {
    run_test_filtered("CMP.l", |t| is_cmpm_postinc_opcode(t.initial.prefetch[0]));
}

fn test_cmp_b() {
    run_test("CMP.b");
}

fn test_cmp_w() {
    run_test("CMP.w");
}

fn test_cmp_l() {
    run_test("CMP.l");
}

fn test_cmpa_w() {
    run_test("CMPA.w");
}

fn test_cmpa_l() {
    run_test("CMPA.l");
}

// ============================================================================
// Test (TST Archetype)
// ============================================================================

fn test_tst_b() {
    run_test("TST.b");
}

fn test_tst_w() {
    run_test("TST.w");
}

fn test_tst_l() {
    run_test("TST.l");
}

// ============================================================================
// Shifts & Rotates (Batch 1.4: ASR, LSL, LSR, ROL, ROR, ROXL, ROXR)
// ============================================================================

fn test_asr_b() {
    run_test("ASR.b");
}

fn test_asr_w() {
    run_test("ASR.w");
}

fn test_asr_l() {
    run_test("ASR.l");
}

fn test_lsl_b() {
    run_test("LSL.b");
}

fn test_lsl_w() {
    run_test("LSL.w");
}

fn test_lsl_l() {
    run_test("LSL.l");
}

fn test_lsr_b() {
    run_test("LSR.b");
}

fn test_lsr_w() {
    run_test("LSR.w");
}

fn test_lsr_l() {
    run_test("LSR.l");
}

fn test_rol_b() {
    run_test("ROL.b");
}

fn test_rol_w() {
    run_test("ROL.w");
}

fn test_rol_l() {
    run_test("ROL.l");
}

fn test_ror_b() {
    run_test("ROR.b");
}

fn test_ror_w() {
    run_test("ROR.w");
}

fn test_ror_l() {
    run_test("ROR.l");
}

fn test_roxl_b() {
    run_test("ROXL.b");
}

fn test_roxl_w() {
    run_test("ROXL.w");
}

fn test_roxl_l() {
    run_test("ROXL.l");
}

fn test_roxr_b() {
    run_test("ROXR.b");
}

fn test_roxr_w() {
    run_test("ROXR.w");
}

fn test_roxr_l() {
    run_test("ROXR.l");
}

// ============================================================================
// Bit Manipulation (Batch 1.5: BSET, BTST, BCLR, BCHG)
// ============================================================================

fn test_btst() {
    run_test("BTST");
}

fn test_bclr() {
    run_test("BCLR");
}

fn test_bchg() {
    run_test("BCHG");
}

// ============================================================================
// Moves (Batch 1.6: MOVE.B, MOVE.W, MOVE.L)
// ============================================================================

fn test_move_b() {
    run_test("MOVE.b");
}

fn test_move_l() {
    run_test("MOVE.l");
}

// ============================================================================
// Multiplications & Divisions (Batch 1.7: MULU, MULS, DIVU, DIVS)
// ============================================================================

fn test_mulu() {
    run_test("MULU");
}

fn test_muls() {
    run_test("MULS");
}

fn test_divu() {
    run_test("DIVU");
}

fn test_divs() {
    run_test("DIVS");
}

// ============================================================================
// BCD & Math Extensions (Batch 1.8: CLR, NEG, NEGX, EXT, ABCD, SBCD, NBCD)
// ============================================================================

fn test_clr_b() {
    run_test("CLR.b");
}

fn test_clr_w() {
    run_test("CLR.w");
}

fn test_clr_l() {
    run_test("CLR.l");
}

fn test_neg_b() {
    run_test("NEG.b");
}

fn test_neg_w() {
    run_test("NEG.w");
}

fn test_neg_l() {
    run_test("NEG.l");
}

fn test_negx_b() {
    run_test("NEGX.b");
}

fn test_negx_w() {
    run_test("NEGX.w");
}

fn test_negx_l() {
    run_test("NEGX.l");
}

fn test_ext_w() {
    run_test("EXT.w");
}

fn test_ext_l() {
    run_test("EXT.l");
}

fn test_abcd() {
    run_test("ABCD");
}

fn test_sbcd() {
    run_test("SBCD");
}

fn test_nbcd() {
    run_test("NBCD");
}

// ============================================================================
// Looping & Conditional Setting (Batch 1.9: DBcc, Scc)
// ============================================================================

fn test_dbcc() {
    run_test("DBcc");
}

fn test_scc() {
    run_test("Scc");
}

// ============================================================================
// Stack & Frame Control (Batch 1.10: SWAP, EXG, LINK, UNLK, LEA, CHK)
// ============================================================================

fn test_swap() {
    run_test("SWAP");
}

fn test_exg() {
    run_test("EXG");
}

fn test_link() {
    run_test("LINK");
}

fn test_unlink() {
    run_test("UNLINK");
}

fn test_lea() {
    run_test("LEA");
}

fn test_chk() {
    run_test("CHK");
}

// ============================================================================
// Privileged & Atomic Hardware Ops (Batch 1.11)
// ============================================================================

fn test_move_to_ccr() {
    run_test("MOVEtoCCR");
}

fn test_move_to_sr() {
    run_test("MOVEtoSR");
}

fn test_move_from_sr() {
    run_test("MOVEfromSR");
}

fn test_move_to_usp() {
    run_test("MOVEtoUSP");
}

fn test_move_from_usp() {
    run_test("MOVEfromUSP");
}

fn test_stop() {
    use common::test_memory_bus::TestMemoryBus;
    use cpu::Cpu;

    let mut cpu = Cpu::new();
    let mut bus = TestMemoryBus::new_flat();
    cpu.state.set_supervisor(true);
    cpu.state.set_sr(0x2700);
    cpu.state.set_ir(0x4E72); // STOP #$2000
    cpu.state.set_prefetch(0x2000);

    cpu.step_instruction(&mut bus.cpu_bus());
    assert!(cpu.state.is_stopped());
    assert_eq!(cpu.state.sr(), 0x2000);
}

fn test_reset() {
    run_test("RESET");
}

fn test_tas() {
    run_test("TAS");
}

fn test_rte() {
    run_test("RTE");
}

fn test_rtr() {
    run_test("RTR");
}

fn test_trapv() {
    run_test("TRAPV");
}

fn test_andi_to_ccr() {
    run_test("ANDItoCCR");
}

fn test_andi_to_sr() {
    run_test("ANDItoSR");
}

fn test_ori_to_ccr() {
    run_test("ORItoCCR");
}

fn test_ori_to_sr() {
    run_test("ORItoSR");
}

fn test_eori_to_ccr() {
    run_test("EORItoCCR");
}

fn test_eori_to_sr() {
    run_test("EORItoSR");
}

// Both MOVEP reference files were previously absent from the SingleStep suite.
fn test_movep_w() {
    run_test("MOVEP.w");
}

fn test_movep_l() {
    run_test("MOVEP.l");
}

/// Runs every selected group before finalizing reports and asserting the result.
#[test]
fn test_singlestep() {
    common::singlestep_suite::run_suite(&[
        (stringify!(test_nop), test_nop),
        (stringify!(test_rts), test_rts),
        (stringify!(test_trap), test_trap),
        (stringify!(test_bcc), test_bcc),
        (stringify!(test_bsr), test_bsr),
        (stringify!(test_jmp), test_jmp),
        (stringify!(test_jsr), test_jsr),
        (stringify!(test_pea), test_pea),
        (stringify!(test_move_w), test_move_w),
        (stringify!(test_move_q), test_move_q),
        (stringify!(test_movea_w), test_movea_w),
        (stringify!(test_movea_l), test_movea_l),
        (stringify!(test_movem_w), test_movem_w),
        (stringify!(test_movem_l), test_movem_l),
        (stringify!(test_add_b), test_add_b),
        (stringify!(test_add_w), test_add_w),
        (stringify!(test_add_l), test_add_l),
        (stringify!(test_adda_w), test_adda_w),
        (stringify!(test_adda_l), test_adda_l),
        (stringify!(test_addx_b), test_addx_b),
        (stringify!(test_addx_w), test_addx_w),
        (stringify!(test_addx_l), test_addx_l),
        (stringify!(test_sub_b), test_sub_b),
        (stringify!(test_sub_w), test_sub_w),
        (stringify!(test_sub_l), test_sub_l),
        (stringify!(test_suba_w), test_suba_w),
        (stringify!(test_suba_l), test_suba_l),
        (stringify!(test_subx_b), test_subx_b),
        (stringify!(test_subx_w), test_subx_w),
        (stringify!(test_subx_l), test_subx_l),
        (stringify!(test_not_b), test_not_b),
        (stringify!(test_not_w), test_not_w),
        (stringify!(test_not_l), test_not_l),
        (stringify!(test_and_b), test_and_b),
        (stringify!(test_and_w), test_and_w),
        (stringify!(test_and_l), test_and_l),
        (stringify!(test_or_b), test_or_b),
        (stringify!(test_or_w), test_or_w),
        (stringify!(test_or_l), test_or_l),
        (stringify!(test_eor_b), test_eor_b),
        (stringify!(test_eor_w), test_eor_w),
        (stringify!(test_eor_l), test_eor_l),
        (stringify!(test_bset), test_bset),
        (stringify!(test_asl_b), test_asl_b),
        (stringify!(test_asl_w), test_asl_w),
        (stringify!(test_asl_l), test_asl_l),
        (stringify!(test_cmpm_b), test_cmpm_b),
        (stringify!(test_cmpm_w), test_cmpm_w),
        (stringify!(test_cmpm_l), test_cmpm_l),
        (stringify!(test_cmp_b), test_cmp_b),
        (stringify!(test_cmp_w), test_cmp_w),
        (stringify!(test_cmp_l), test_cmp_l),
        (stringify!(test_cmpa_w), test_cmpa_w),
        (stringify!(test_cmpa_l), test_cmpa_l),
        (stringify!(test_tst_b), test_tst_b),
        (stringify!(test_tst_w), test_tst_w),
        (stringify!(test_tst_l), test_tst_l),
        (stringify!(test_asr_b), test_asr_b),
        (stringify!(test_asr_w), test_asr_w),
        (stringify!(test_asr_l), test_asr_l),
        (stringify!(test_lsl_b), test_lsl_b),
        (stringify!(test_lsl_w), test_lsl_w),
        (stringify!(test_lsl_l), test_lsl_l),
        (stringify!(test_lsr_b), test_lsr_b),
        (stringify!(test_lsr_w), test_lsr_w),
        (stringify!(test_lsr_l), test_lsr_l),
        (stringify!(test_rol_b), test_rol_b),
        (stringify!(test_rol_w), test_rol_w),
        (stringify!(test_rol_l), test_rol_l),
        (stringify!(test_ror_b), test_ror_b),
        (stringify!(test_ror_w), test_ror_w),
        (stringify!(test_ror_l), test_ror_l),
        (stringify!(test_roxl_b), test_roxl_b),
        (stringify!(test_roxl_w), test_roxl_w),
        (stringify!(test_roxl_l), test_roxl_l),
        (stringify!(test_roxr_b), test_roxr_b),
        (stringify!(test_roxr_w), test_roxr_w),
        (stringify!(test_roxr_l), test_roxr_l),
        (stringify!(test_btst), test_btst),
        (stringify!(test_bclr), test_bclr),
        (stringify!(test_bchg), test_bchg),
        (stringify!(test_move_b), test_move_b),
        (stringify!(test_move_l), test_move_l),
        (stringify!(test_mulu), test_mulu),
        (stringify!(test_muls), test_muls),
        (stringify!(test_divu), test_divu),
        (stringify!(test_divs), test_divs),
        (stringify!(test_clr_b), test_clr_b),
        (stringify!(test_clr_w), test_clr_w),
        (stringify!(test_clr_l), test_clr_l),
        (stringify!(test_neg_b), test_neg_b),
        (stringify!(test_neg_w), test_neg_w),
        (stringify!(test_neg_l), test_neg_l),
        (stringify!(test_negx_b), test_negx_b),
        (stringify!(test_negx_w), test_negx_w),
        (stringify!(test_negx_l), test_negx_l),
        (stringify!(test_ext_w), test_ext_w),
        (stringify!(test_ext_l), test_ext_l),
        (stringify!(test_abcd), test_abcd),
        (stringify!(test_sbcd), test_sbcd),
        (stringify!(test_nbcd), test_nbcd),
        (stringify!(test_dbcc), test_dbcc),
        (stringify!(test_scc), test_scc),
        (stringify!(test_swap), test_swap),
        (stringify!(test_exg), test_exg),
        (stringify!(test_link), test_link),
        (stringify!(test_unlink), test_unlink),
        (stringify!(test_lea), test_lea),
        (stringify!(test_chk), test_chk),
        (stringify!(test_move_to_ccr), test_move_to_ccr),
        (stringify!(test_move_to_sr), test_move_to_sr),
        (stringify!(test_move_from_sr), test_move_from_sr),
        (stringify!(test_move_to_usp), test_move_to_usp),
        (stringify!(test_move_from_usp), test_move_from_usp),
        (stringify!(test_stop), test_stop),
        (stringify!(test_reset), test_reset),
        (stringify!(test_tas), test_tas),
        (stringify!(test_rte), test_rte),
        (stringify!(test_rtr), test_rtr),
        (stringify!(test_trapv), test_trapv),
        (stringify!(test_andi_to_ccr), test_andi_to_ccr),
        (stringify!(test_andi_to_sr), test_andi_to_sr),
        (stringify!(test_ori_to_ccr), test_ori_to_ccr),
        (stringify!(test_ori_to_sr), test_ori_to_sr),
        (stringify!(test_eori_to_ccr), test_eori_to_ccr),
        (stringify!(test_eori_to_sr), test_eori_to_sr),
        (stringify!(test_movep_w), test_movep_w),
        (stringify!(test_movep_l), test_movep_l),
    ])
    .expect("SingleStep verification failed; reports and diagnostics contain the group results");
}
