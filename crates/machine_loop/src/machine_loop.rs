//! Amiga 500 Main Machine Loop & Subsystem Coordination
//!
//! Tier 0 top-level machine chassis that owns and coordinates all peer subsystems,
//! custom chips, coprocessors, and peripheral devices in a flat, decoupled structure.

pub use agnus;
pub use cia;
pub use config;
pub use config::cpu_bus::{BusResult, CpuBus};
pub use cpu;
pub use denise;
pub use floppy;
pub use game_ports;
pub use keyboard;
pub use memory_bus;
pub use memory_bus::MemoryBus;
pub use paula;
pub use physical_memory;
pub use physical_memory::PhysicalMemory;
pub use rtc;
pub mod emulator_loop;
pub mod state;
pub use state::{A500State, MachineProgress};
mod signals;

use config::{chip_ram::ChipRamAccess, A500Config};
use cpu::Cpu;
use memory_bus::{build_cpu_bank_map, CpuBankMap};

/// Top-level Amiga 500 machine struct orchestrating all subsystems
#[derive(Debug, Clone)]
pub struct A500Machine {
    /// Captured keyboard reset level awaiting the next CCK.
    pub keyboard_reset_asserted: bool,
    /// Observation baseline for cold, warm and guest resets; no wall-clock state.
    pub disk_activity_generation: u64,
    pub running: bool,
    pub pause_at_field: bool,
    pub instruction_started: bool,
    pub instructions: u64,
    pub config: A500Config,
    pub cpu: Cpu,
    pub physical_memory: PhysicalMemory,
    cpu_banks: CpuBankMap,
    /// Monotonic master 64-bit Color Clock counter (CCK)
    pub cck: u64,
    /// Real-Time Clock (OKI MSM6242B) at $DC0000..$DC003F
    pub rtc: rtc::RtcMsm6242b,

    // --- Custom Chipsets ---
    pub agnus: agnus::Agnus,
    pub denise: denise::Denise,
    pub paula: paula::Paula,
    pub cia_a: cia::Cia,
    pub cia_b: cia::Cia,

    // --- Peripherals & Controller Devices ---
    pub floppy: floppy::ScheduledFloppy,
    pub keyboard: keyboard::Keyboard,
    pub game_ports: game_ports::GamePorts,
}

impl A500Machine {
    /// Drains generated 44.1 kHz stereo PCM for a host consumer.
    pub fn read_audio_samples(&mut self, destination: &mut [paula::audio::StereoSample]) -> usize {
        self.paula.audio.read_samples(destination)
    }

    /// Drop buffered host PCM without changing audio synthesis.
    pub fn discard_audio_samples(&mut self) {
        self.paula.audio.discard_samples();
    }

    /// Constructs a stack-allocated MemoryBus router spanning all subsystems
    pub fn memory_bus(&mut self) -> MemoryBus<'_> {
        self.cpu_and_bus().1
    }

    /// Borrow the CPU and its board wiring as disjoint parts of the machine.
    fn cpu_and_bus(&mut self) -> (&mut Cpu, MemoryBus<'_>) {
        (
            &mut self.cpu,
            MemoryBus {
                mem: &mut self.physical_memory,
                banks: &mut self.cpu_banks,
                agnus: &mut self.agnus,
                denise: &mut self.denise,
                paula: &mut self.paula,
                cia_a: &mut self.cia_a,
                cia_b: &mut self.cia_b,
                rtc: &mut self.rtc,
            },
        )
    }

    /// Creates and initializes a complete Amiga 500 machine, constructing all
    /// chips, coprocessors, and peripheral devices in a flat structure.
    pub fn new(config: A500Config) -> Self {
        let cpu = Cpu::new();
        let physical_memory = PhysicalMemory::from_config(config.clone());
        let cpu_banks = build_cpu_bank_map(&physical_memory);
        let agnus = agnus::Agnus::new(config.agnus_model());
        let mut denise = denise::Denise::new(config.denise_model());
        denise
            .frame_builder
            .set_video_standard(config.video_standard());
        let paula = paula::Paula::new(config.video_standard());
        let cia_a = cia::Cia::new();
        let cia_b = cia::Cia::new();
        let rtc = rtc::RtcMsm6242b::new(config.rtc());

        let floppy = floppy::ScheduledFloppy::new(config.video_standard());
        let keyboard = keyboard::Keyboard::new(config.video_standard().color_clock_hz());
        let game_ports = game_ports::GamePorts::new();

        let mut machine = Self {
            keyboard_reset_asserted: false,
            disk_activity_generation: 0,
            running: false,
            pause_at_field: false,
            instruction_started: false,
            instructions: 0,
            config,
            cpu,
            physical_memory,
            cpu_banks,
            cck: 0,
            rtc,
            agnus,
            denise,
            paula,
            cia_a,
            cia_b,
            floppy,
            keyboard,
            game_ports,
        };
        let (cpu, mut bus) = machine.cpu_and_bus();
        cpu.reset(&mut bus);
        machine.route_signal_pins_end_cck();
        machine.deliver_cpu_interrupt_pins();
        machine
    }

    /// Applies the motherboard overlay to CPU routing and physical inspection.
    pub fn set_boot_overlay(&mut self, enabled: bool) {
        self.memory_bus().set_boot_overlay(enabled);
    }

    /// Performs cold reset: zeroes RAM, resets all chips and devices to power-on defaults
    pub fn reset(&mut self) {
        self.keyboard_reset_asserted = false;
        self.disk_activity_generation = self.disk_activity_generation.wrapping_add(1);
        self.physical_memory.reset();
        self.set_boot_overlay(true);
        self.cck = 0;
        self.agnus.reset();
        self.denise.reset();
        self.paula.reset();
        self.cia_a.reset();
        self.cia_b.reset();
        self.floppy.reset();
        self.keyboard.reset();
        self.game_ports.reset();
        let (cpu, mut bus) = self.cpu_and_bus();
        cpu.reset(&mut bus);
        self.route_signal_pins_end_cck();
        self.deliver_cpu_interrupt_pins();
    }

    /// Performs warm reset: preserves RAM, re-engages overlay, restarts execution
    pub fn reset_warm(&mut self) {
        self.keyboard_reset_asserted = false;
        self.disk_activity_generation = self.disk_activity_generation.wrapping_add(1);
        self.physical_memory.reset_warm();
        self.set_boot_overlay(true);
        self.cck = 0;
        self.agnus.reset();
        self.denise.reset();
        self.paula.reset();
        self.cia_a.reset();
        self.cia_b.reset();
        self.floppy.reset();
        self.keyboard.reset();
        self.game_ports.reset();
        let (cpu, mut bus) = self.cpu_and_bus();
        cpu.reset_warm(&mut bus);
        self.route_signal_pins_end_cck();
        self.deliver_cpu_interrupt_pins();
    }

    /// Resets all external devices (custom chips, CIAs, peripherals, overlay)
    /// without modifying RAM or CPU registers/PC. Invoked by M68000 `RESET` instruction.
    fn reset_external_devices(&mut self) {
        self.keyboard_reset_asserted = false;
        self.disk_activity_generation = self.disk_activity_generation.wrapping_add(1);
        self.set_boot_overlay(true);
        self.agnus.reset();
        self.denise.reset();
        self.paula.reset();
        self.cia_a.reset();
        self.cia_b.reset();
        self.floppy.reset();
        self.floppy.rebase_cck(self.cck);
        self.game_ports.reset();
        self.route_signal_pins_end_cck();
        self.deliver_cpu_interrupt_pins();
    }

    /// Advances all peer custom chips, coprocessors, and peripheral subsystems by exactly 1 Color Clock (~280 ns),
    /// dispatching matured actions and arbitrating interrupts.
    pub fn step_subsystems_cck(&mut self) {
        self.cck = self.cck.wrapping_add(1);
        // Start of subsystem CCK: sample inputs before receiver work, even while waiting.
        self.sample_signal_pins_start_cck();
        // 1. Advance Agnus and deliver a granted Paula disk word to Chip RAM.
        let memory = self.physical_memory.chip_ram_for_dma();
        #[cfg(not(feature = "final"))]
        let memory = CheckedDmaChipRam {
            memory,
            granted: false,
            transferred: false,
        };
        step_agnus_and_disk(&mut self.agnus, &mut self.paula, memory);
        self.physical_memory.chip_ram_blocked = self.agnus.chip_ram_blocked;

        // 2. Step Denise using its delivered RGA input and local receiver state.
        self.denise.step_cck();

        // 3. Step Paula (steps audio, serial_port, and mutation pipeline)
        self.paula.step_cck();
        // Common register issue boundary: every receiver has completed this CCK.
        if let Some((reg, val)) = self.agnus.pending_copper_write {
            if self.memory_bus().write_custom_word(reg, val) {
                self.agnus.poll_copper_write();
            }
        }
        if let Some((plane, word)) = self.agnus.pending_bpl_dma {
            if self.denise.set_bpldat(plane as usize, word) {
                self.agnus.poll_bpl_dma();
            }
        }
        self.deliver_dma_register();

        // 4. Step drive mechanics using captured connector control levels.
        self.floppy.step_at(self.cck);

        // Keyboard and CIA communicate only through captured KCLK/KDAT levels.
        self.keyboard.step_cck();

        // 5. Step CIAs
        self.cia_a.step_cck();
        self.cia_b.step_cck();

        // 6. Route same-CCK outputs and capture pins for the next CCK input phase.
        self.route_signal_pins_end_cck();

        // 7. Central interrupt priority line (IPL 1-6) arbitration
        self.deliver_cpu_interrupt_pins();
    }

    /// Advances the entire machine by exactly 1 Color Clock (~280 ns).
    /// Returns `true` if the M68000 CPU completed an instruction on this Color Clock.
    pub fn step_cck(&mut self) -> bool {
        // Retain the previous capture before subsystem routing samples the source again.
        let keyboard_reset_asserted = self.keyboard_reset_asserted;
        // Advance the board before either CPU reset delivery or a CPU bus phase.
        self.step_subsystems_cck();

        // Hardware keyboard reset line (Ctrl-Amiga-Amiga).
        if keyboard_reset_asserted {
            self.keyboard.pins.reset_line_asserted = false;
            self.reset_warm();
            return false;
        }

        // Detect the guest RESET assertion edge across the CPU phase.
        let reset_was_asserted = self.cpu.state.is_reset_line_asserted();

        let (cpu, mut bus) = self.cpu_and_bus();
        let completed = cpu.step_cck(&mut bus);
        self.deliver_cpu_reset_pin(reset_was_asserted);
        completed
    }

    /// Advances the machine by a given number of Color Clocks
    pub fn step_cycles(&mut self, cck_count: u64) {
        for _ in 0..cck_count {
            self.step_cck();
        }
    }

    /// The guest can delay a beam transition or a CPU bus grant indefinitely.
    fn step_until(&mut self, done: impl Fn(&Self, bool) -> bool) {
        loop {
            let retired = self.step_cck();
            if done(self, retired) {
                return;
            }
        }
    }

    /// Executes Color Clocks until the current M68000 CPU instruction completes
    pub fn step_instruction(&mut self) {
        self.step_until(|machine, retired| {
            retired || machine.cpu.state.is_halted() || machine.cpu.state.is_stopped()
        });
    }

    /// Executes Color Clocks until the current horizontal scanline completes (beam advances to next line)
    pub fn step_line(&mut self) {
        let vpos = self.agnus.vpos;
        self.step_until(|machine, _| machine.agnus.vpos != vpos);
    }

    /// Executes Color Clocks until a full vertical video frame completes (VBlank transition)
    pub fn step_frame(&mut self) {
        if self.agnus.vpos == 0 {
            self.step_until(|machine, _| machine.agnus.vpos != 0);
        }
        self.step_until(|machine, _| machine.agnus.vpos == 0);
    }

    /// Test & Debugger helper: Sets CPU PC to `target_pc` and primes prefetch pipeline
    pub fn set_pc_and_prime_prefetch(&mut self, target_pc: u32) {
        let (cpu, mut bus) = self.cpu_and_bus();
        cpu.set_pc_and_prime_prefetch(target_pc, &mut bus);
    }
}

fn step_agnus_and_disk(
    agnus: &mut agnus::Agnus,
    paula: &mut paula::Paula,
    mut memory: impl ChipRamAccess,
) {
    agnus.step_cck(&mut memory);
    if let Some(address) = agnus.pending_dsk_dma_slot {
        if let Some(word) = paula.disk_dma_word() {
            memory.write_chip_word(address, word);
            paula.take_disk_dma_word();
            agnus.complete_disk_read();
        }
        agnus.pending_dsk_dma_slot = None;
    }
}

#[cfg(not(feature = "final"))]
struct CheckedDmaChipRam<'a> {
    memory: physical_memory::ChipRam<'a>,
    granted: bool,
    transferred: bool,
}

#[cfg(not(feature = "final"))]
impl CheckedDmaChipRam<'_> {
    fn admit_word(&mut self, operation: &str, address: u32) {
        if !self.granted {
            config::fatal_emulation_error(format_args!(
                "Chip RAM DMA word {operation} at {address:#x} without a DMA grant"
            ));
        }
        if self.transferred {
            config::fatal_emulation_error(format_args!(
                "Chip RAM DMA word {operation} at {address:#x}: second DMA transfer in the same CCK"
            ));
        }
        self.transferred = true;
    }
}

#[cfg(not(feature = "final"))]
impl ChipRamAccess for CheckedDmaChipRam<'_> {
    fn report_dma_grant(&mut self, granted: bool) {
        self.granted = granted;
    }

    fn read_chip_word(&mut self, address: u32) -> u16 {
        self.admit_word("read", address);
        self.memory.read_chip_word(address)
    }

    fn write_chip_word(&mut self, address: u32, value: u16) {
        self.admit_word("write", address);
        self.memory.write_chip_word(address, value);
    }
}
