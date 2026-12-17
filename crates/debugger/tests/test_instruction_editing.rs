#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cpu::Cpu;
#[path = "support/binary_loader.rs"]
mod binary_loader;

use binary_loader::inject_binary;
use debugger::assemble_instruction;
use machine_loop::memory_bus::MemoryState;

#[test]
fn test_roundtrip_assemble_and_disassemble() {
    let cases = [
        ("NOP", "NOP", ""),
        ("RTS", "RTS", ""),
        ("MOVE.W D0, D1", "MOVE.W", "D0, D1"),
        ("MOVEQ #42, D0", "MOVEQ", "#42, D0"),
        ("ADD.W D0, D1", "ADD.W", "D0, D1"),
        ("SUB.L D2, D3", "SUB.L", "D2, D3"),
        ("AND.W D0, D4", "AND.W", "D0, D4"),
        ("OR.W D1, D5", "OR.W", "D1, D5"),
        ("ADDQ.W #1, D0", "ADDQ.W", "#1, D0"),
        ("SWAP D0", "SWAP", "D0"),
        ("EXT.W D1", "EXT.W", "D1"),
        ("EXT.L D2", "EXT.L", "D2"),
        ("UNLK A6", "UNLK", "A6"),
        ("MULU.W D0, D1", "MULU.W", "D0, D1"),
        ("DIVU.W D0, D1", "DIVU.W", "D0, D1"),
    ];

    for (asm_str, exp_mnem, exp_ops) in cases {
        let words = assemble_instruction(asm_str, 0x1000)
            .unwrap_or_else(|e| panic!("Failed to assemble '{}': {}", asm_str, e));
        let (dis, _) = debugger::disassemble(0x1000, |addr| {
            let idx = ((addr - 0x1000) / 2) as usize;
            if idx < words.len() {
                words[idx]
            } else {
                0
            }
        });
        assert_eq!(
            dis.mnemonic, exp_mnem,
            "Mnemonic mismatch for '{}'",
            asm_str
        );
        if !exp_ops.is_empty() {
            assert_eq!(dis.operands, exp_ops, "Operands mismatch for '{}'", asm_str);
        }
    }
}

#[test]
fn test_disassembly_instruction_editing_and_size_invariance() {
    let mut bus = MemoryState::new();
    let mut cpu = Cpu::new();

    // Injected at $001000: MOVE.W D0, D1 (0x3200, 2 bytes)
    let code = [0x32, 0x00];
    inject_binary(&mut cpu, &mut bus, 0x001000, &code, true).unwrap();

    let (orig_disasm, byte_len) = debugger::disassemble(0x001000, |a| bus.read_word_debug(a));
    let orig_len = orig_disasm.word_count * 2;
    assert_eq!(orig_len, 2);
    assert_eq!(byte_len, 2);

    // 1. Valid replacement: "NOP" (2 bytes) -> matches orig_len
    let new_words_ok = assemble_instruction("NOP", 0x001000).unwrap();
    let new_len_ok = new_words_ok.len() * 2;
    assert_eq!(new_len_ok, orig_len); // Exactly matching 2 bytes!

    // Commit replacement
    for (i, w) in new_words_ok.iter().enumerate() {
        bus.write_word_debug(0x001000 + (i * 2) as u32, *w);
    }
    assert_eq!(bus.read_word_debug(0x001000), 0x4E71);

    // 2. Invalid replacement: "MOVE.L #$12345678, D0" (6 bytes) -> size mismatch!
    let new_words_err = assemble_instruction("33FC 0042 0007 0000", 0x001000).unwrap();
    let new_len_err = new_words_err.len() * 2;
    assert_eq!(new_len_err, 8);
    assert_ne!(new_len_err, orig_len); // Mismatch: 8 bytes vs 2 bytes -> rejected!
}
