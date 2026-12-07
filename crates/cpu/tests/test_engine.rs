#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cpu::Cpu;

#[test]
fn test_micro_state_initial_and_reset() {
    let mut cpu = Cpu::new();
    assert_eq!(cpu.state.micro().micro_step, 0);
    assert_eq!(cpu.state.micro().clocks_remaining, 0);

    cpu.state.micro_mut().micro_step = 2;
    cpu.state.micro_mut().clocks_remaining = 4;
    cpu.state.micro_mut().reset();
    assert_eq!(cpu.state.micro().micro_step, 0);
    assert_eq!(cpu.state.micro().clocks_remaining, 0);
}
