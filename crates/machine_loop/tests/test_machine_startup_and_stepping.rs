#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use config::custom_reg;
use config::A500Config;
use machine_loop::A500Machine;

#[test]
fn test_machine_creation_and_stepping() {
    let config = A500Config::default();
    let mut machine = A500Machine::new(config);

    assert_eq!(machine.cck, 0);
    assert_eq!(machine.memory_bus.paula.pending_interrupt_level(), 0);
    assert_eq!(machine.cpu.state.pc(), 4);
    assert!(!machine.cpu.state.is_halted());

    // Step 10 Color Clocks
    machine.step_cycles(10);
    assert_eq!(machine.cck, 10);
}

#[test]
fn test_machine_interrupt_arbitration() {
    let config = A500Config::default();
    let mut machine = A500Machine::new(config);

    assert_eq!(machine.memory_bus.paula.pending_interrupt_level(), 0);

    // Unmask Level 2 (PORTS) and Level 6 (EXTER) with master INTEN in Paula INTENA
    // 0x8000 (SET) | 0x4000 (INTEN) | 0x2000 (EXTER) | 0x0008 (PORTS) = 0xE008
    machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_INTENA, 0xE008);
    machine.step_cycles(2);

    // Trigger CIA-A interrupt -> IPL 2
    machine.memory_bus.cia_a.set_icr(0x81); // Enable Timer A IRQ
    machine.memory_bus.cia_a.set_talo(1);
    machine.memory_bus.cia_a.set_tahi(0);
    machine.memory_bus.cia_a.set_cra(0x01); // Start Timer A
    machine.step_cycles(15);
    assert!(machine.memory_bus.cia_a.irq_pending());
    assert_eq!(machine.memory_bus.paula.pending_interrupt_level(), 2);

    // Trigger CIA-B interrupt -> IPL 6 (higher priority than Level 2)
    machine.memory_bus.cia_b.set_icr(0x81);
    machine.memory_bus.cia_b.set_talo(1);
    machine.memory_bus.cia_b.set_tahi(0);
    machine.memory_bus.cia_b.set_cra(0x01);
    machine.step_cycles(15);
    assert!(machine.memory_bus.cia_b.irq_pending());
    assert_eq!(machine.memory_bus.paula.pending_interrupt_level(), 6);
}

#[test]
fn test_machine_cold_and_warm_reset() {
    let config = A500Config::default();
    let mut machine = A500Machine::new(config);

    // 1. Simulate running machine: disengage boot overlay, alter RAM, advance clocks, alter chip registers
    machine.set_boot_overlay(false);
    machine.step_cycles(500);
    assert_eq!(machine.cck, 500);
    machine.memory_bus.agnus.dma.write_dmacon(0x8200); // Enable DMA
    machine.memory_bus.paula.set_intena(0x8080); // Enable Audio 0 IRQ
    machine.memory_bus.paula.step_cck();
    machine.memory_bus.memory.write_byte_debug(0x001000, 0x42);
    assert_eq!(machine.memory_bus.memory.read_byte_debug(0x001000), 0x42);

    // 2. Perform warm reset: preserves RAM, re-engages boot overlay, resets CCK to 0, resets chips
    machine.reset_warm();
    assert_eq!(machine.cck, 0);
    assert_eq!(machine.memory_bus.agnus.dma.dmacon, 0x0000);
    assert_eq!(machine.memory_bus.paula.interrupts.intena, 0x0000);
    assert!(machine.memory_bus.memory.is_low_memory_overlay_active());
    // Disengage overlay to inspect physical Chip RAM
    machine.set_boot_overlay(false);
    assert_eq!(machine.memory_bus.memory.read_byte_debug(0x001000), 0x42); // Preserved!

    // 3. Perform cold reset: zeroes RAM, re-engages boot overlay, resets CCK to 0, resets chips
    machine.reset();
    assert_eq!(machine.cck, 0);
    assert_eq!(machine.memory_bus.agnus.dma.dmacon, 0x0000);
    assert_eq!(machine.memory_bus.paula.interrupts.intena, 0x0000);
    assert!(machine.memory_bus.memory.is_low_memory_overlay_active());
    machine.set_boot_overlay(false);
    assert_eq!(machine.memory_bus.memory.read_byte_debug(0x001000), 0x00); // Zeroed!
}

#[test]
fn test_machine_game_ports_routing() {
    let config = A500Config::default();
    let mut machine = A500Machine::new(config);

    // Initial state: Port 1 = Mouse, Port 2 = Joystick
    assert!(!machine.game_ports.fire1_port1());
    assert!(!machine.game_ports.fire1_port2());

    // Host input events routed directly to game_ports
    machine.game_ports.set_mouse_buttons(0, true, false, true);
    assert!(machine.game_ports.fire1_port1());
    assert_eq!(machine.game_ports.potgor() & (1 << 8), 0); // Middle button pulled low

    machine
        .game_ports
        .set_joystick(1, [true, false, false, false, true, false]);
    assert!(machine.game_ports.fire1_port2());
    machine.step_subsystems_cck();
    assert_eq!(machine.memory_bus.denise.joy1dat(), 0x0100); // Up direction set in bit 8

    // Reset restores defaults
    machine.reset();
    assert!(!machine.game_ports.fire1_port1());
    assert!(!machine.game_ports.fire1_port2());
}

#[test]
fn test_machine_step_line() {
    let config = A500Config::default();
    let mut machine = A500Machine::new(config);

    assert_eq!(machine.cck, 0);
    assert_eq!(machine.memory_bus.agnus.vpos, 0);

    machine.step_line();
    assert_eq!(machine.memory_bus.agnus.vpos, 1);
    assert_eq!(machine.cck, 227);

    machine.step_line();
    assert_eq!(machine.memory_bus.agnus.vpos, 2);
    assert_eq!(machine.cck, 454);
}

#[test]
fn test_machine_step_frame() {
    let config = A500Config::default();
    let mut machine = A500Machine::new(config);

    assert_eq!(machine.cck, 0);
    machine.step_frame();

    // Standard PAL frame has 312 lines of 227 CCKs = 70,824 CCKs
    assert_eq!(machine.cck, 70_824);
}
