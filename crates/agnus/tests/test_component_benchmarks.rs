#[path = "../benches/bench_agnus/bench_agnus_workloads.rs"]
mod bench_agnus_workloads;

use bench_agnus_workloads::{Case, Fixture, Work};

fn check_case(case: Case, units: usize, ccks: usize, reads: usize, writes: usize, moves: usize) {
    let expected = Work {
        units,
        ccks,
        reads,
        writes,
        moves,
    };
    let fixture = Fixture::new(case);
    assert_eq!(case.expected_work(), expected);
    assert_eq!(fixture.replay(), Ok(expected));

    let mut trial = fixture.trial();
    for _ in 0..2 {
        fixture.reset_trial(&mut trial);
        let observed = trial.run_batch(expected);
        assert_eq!(observed, expected);
        assert_eq!(fixture.validate_trial(&mut trial, observed), Ok(()));
    }
}

#[test]
fn held_source_writes_every_destination_word_and_finishes_after_the_drain() {
    check_case(Case::Constant, 1024, 2050, 0, 1024, 0);
}

#[test]
fn xor_reads_two_sources_and_masked_copy_reads_three() {
    check_case(Case::Xor, 1024, 3074, 2048, 1024, 0);
    check_case(Case::MaskedCopy, 1024, 4098, 3072, 1024, 0);
}

#[test]
fn both_fill_modes_honor_edges_cross_word_carry_and_row_reset() {
    check_case(Case::InclusiveFill, 1024, 3074, 1024, 1024, 0);
    check_case(Case::ExclusiveFill, 1024, 3074, 1024, 1024, 0);
}

#[test]
fn combined_edges_fill_the_expected_spans_without_extra_transfers() {
    check_case(Case::XorFill, 1024, 3074, 2048, 1024, 0);
    check_case(Case::MaskedFill, 1024, 4098, 3072, 1024, 0);
}

#[test]
fn plain_and_filled_pairs_follow_the_same_descending_transfer_addresses() {
    for (plain, filled) in [
        (Case::Xor, Case::XorFill),
        (Case::MaskedCopy, Case::MaskedFill),
    ] {
        let plain_addresses = Fixture::new(plain).replay_transfer_addresses();
        let filled_addresses = Fixture::new(filled).replay_transfer_addresses();
        assert_eq!(
            plain_addresses.first(),
            Some(&0x09fe),
            "first A read for {}",
            plain.id()
        );
        assert_eq!(
            plain_addresses.last(),
            Some(&0x1000),
            "last D write for {}",
            plain.id()
        );
        assert!(
            plain_addresses == filled_addresses,
            "{} and {} used different transfer addresses",
            plain.id(),
            filled.id()
        );
    }
}

#[test]
fn sloping_lines_cross_word_and_row_boundaries_with_one_read_and_write_per_pixel() {
    check_case(Case::LineDownRight, 449, 1797, 449, 449, 0);
    check_case(Case::LineUpLeft, 449, 1797, 449, 449, 0);
}

#[test]
fn copper_fetches_two_words_per_move_and_emits_the_program_in_order() {
    check_case(Case::CopperMoves, 512, 0, 1024, 0, 512);
}

#[test]
fn dropped_last_write_fails_even_when_the_engine_and_transfer_count_finish() {
    let fixture = Fixture::new(Case::Constant);
    let (observed, validation) = fixture.run_missing_last_write();
    assert_eq!(observed, Case::Constant.expected_work());
    assert_eq!(
        validation.as_ref().map_err(String::as_str),
        Err("RAM byte at 0x17fe: observed 0x6d, expected 0xa5")
    );
}

#[test]
fn line_validation_rejects_missing_pixels_even_when_step_and_grant_counts_match() {
    for (case, expected_error) in [
        (
            Case::LineDownRight,
            "RAM byte at 0x3579: observed 0x69, expected 0x6d",
        ),
        (
            Case::LineUpLeft,
            "RAM byte at 0x0658: observed 0x6c, expected 0x6d",
        ),
    ] {
        let fixture = Fixture::new(case);
        let (observed, validation) = fixture.run_missing_last_write();
        assert_eq!(observed, case.expected_work());
        assert_eq!(
            validation.as_ref().map_err(String::as_str),
            Err(expected_error)
        );
    }
}

#[test]
fn separately_measured_variants_have_stable_identities_and_units() {
    assert_eq!(
        Case::ALL.map(|case| (case.id(), case.variant(), case.fixture_id(), case.unit())),
        [
            (
                "BLT-01",
                "held-a",
                "blitter-held-a-8x128-v1",
                "destination_word"
            ),
            ("BLT-02", "xor", "blitter-xor-8x128-v2", "destination_word"),
            (
                "BLT-03",
                "masked-copy",
                "blitter-masked-copy-8x128-v2",
                "destination_word"
            ),
            (
                "BLT-04-inclusive",
                "inclusive",
                "blitter-edge-fill-8x128-inclusive-v1",
                "destination_word"
            ),
            (
                "BLT-04-exclusive",
                "exclusive",
                "blitter-edge-fill-8x128-exclusive-v1",
                "destination_word"
            ),
            (
                "BLT-05",
                "xor-inclusive",
                "blitter-xor-fill-8x128-v1",
                "destination_word"
            ),
            (
                "BLT-06",
                "masked-copy-inclusive",
                "blitter-masked-fill-8x128-v1",
                "destination_word"
            ),
            (
                "BLT-07-down-right",
                "horizontal-down-right",
                "blitter-line-down-right-449-v1",
                "line_pixel"
            ),
            (
                "BLT-07-up-left",
                "vertical-up-left",
                "blitter-line-up-left-449-v1",
                "line_pixel"
            ),
            (
                "COP-01",
                "palette-moves",
                "copper-palette-moves-512-v1",
                "move"
            ),
        ]
    );
}
