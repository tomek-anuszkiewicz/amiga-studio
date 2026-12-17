#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use debugger::disassemble;
use machine_loop::memory_bus::MemoryState;

#[test]
fn test_disassembler_primitives() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    // 1. NOP ($4E71)
    bus.write_word_debug(0x001000, 0x4E71);
    let (disasm, bytes) = disassemble(0x001000, |a| bus.read_word_debug(a));
    assert_eq!(disasm.mnemonic, "NOP");
    assert_eq!(bytes, 2);

    // 2. MOVE.W D0, D1 ($3200)
    bus.write_word_debug(0x001002, 0x3200);
    let (disasm, bytes) = disassemble(0x001002, |a| bus.read_word_debug(a));
    assert_eq!(disasm.mnemonic, "MOVE.W");
    assert_eq!(disasm.operands, "D0, D1");
    assert_eq!(bytes, 2);

    // 3. BRA $001000 ($60FA -> displacement -6)
    bus.write_word_debug(0x001004, 0x60FA);
    let (disasm, bytes) = disassemble(0x001004, |a| bus.read_word_debug(a));
    assert_eq!(disasm.mnemonic, "BRA");
    assert_eq!(disasm.operands, "$001000");
    assert_eq!(bytes, 2);
}
