#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cpu::micro::ea;
use cpu::CpuState;

#[test]
fn test_addressing_modes_and_a7_byte_quirk() {
    let mut state = CpuState::default();
    state.set_a_long(0, 0x001000);
    state.set_a_long(7, 0x002000); // SP

    // (A0)+ with Byte size increments by 1
    ea::ea_calc_src_pi_b(&mut state, 0, 0);
    assert_eq!(state.micro().ea_addr, 0x001000);
    assert_eq!(state.a_long(0), 0x001001);

    // -(A0) with Byte size decrements by 1
    ea::ea_calc_src_pd_b(&mut state, 0, 0);
    assert_eq!(state.micro().ea_addr, 0x001000);
    assert_eq!(state.a_long(0), 0x001000);

    // CRITICAL QUIRK: (A7)+ with Byte size MUST adjust by 2 (preserving word alignment)!
    ea::ea_calc_src_pi_b(&mut state, 7, 0);
    assert_eq!(state.micro().ea_addr, 0x002000);
    assert_eq!(state.a_long(7), 0x002002);

    // -(A7) with Byte size MUST adjust by 2!
    ea::ea_calc_src_pd_b(&mut state, 7, 0);
    assert_eq!(state.micro().ea_addr, 0x002000);
    assert_eq!(state.a_long(7), 0x002000);
}

#[test]
fn test_indexed_addressing_mode() {
    let mut state = CpuState::default();
    state.set_a_long(1, 0x004000);
    state.set_d_long(2, 0x0000_0020); // Index +32

    // Brief extension word: D2.L, disp8 = -4 (0xFC)
    // Bit 15: 0 (Data reg), Bits 14-12: 010 (D2), Bit 11: 1 (Long), Bits 7-0: 0xFC (-4)
    let ext = (0 << 15) | (2 << 12) | (1 << 11) | ((-4i8 as u8) as u16);
    state.set_prefetch(ext);
    ea::ea_calc_src_idx_an(&mut state, 1, 0);
    assert_eq!(state.micro().ea_addr, 0x004000 + 32 - 4);
}
