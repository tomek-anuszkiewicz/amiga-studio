//! Pure machine snapshot values, independent of persistence formats and host I/O.

use crate::A500Machine;
use config::A500Config;
use cpu::CpuState;
use memory_bus::MemoryState;
use serde::{Deserialize, Serialize};

/// Machine progress with resident memory and display and a selectable disk representation.
pub type MachineProgress<Disk> = A500State<MemoryState, denise::Denise, Disk>;

/// Master state container representing a full Amiga 500 machine snapshot
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct A500State<
    Memory = MemoryState,
    Display = denise::Denise,
    Disk = floppy::FloppyController,
> {
    /// Captured keyboard reset level awaiting the next CCK.
    pub keyboard_reset_asserted: bool,
    pub disk_activity_generation: u64,
    /// Master monotonic Color Clock counter
    pub cck: u64,
    pub config: A500Config,
    pub cpu: CpuState,
    pub physical_memory: Memory,
    pub agnus: agnus::Agnus,
    pub denise: Display,
    pub paula: paula::Paula,
    pub cia_a: cia::Cia,
    pub cia_b: cia::Cia,
    pub floppy: Disk,
    pub keyboard: keyboard::Keyboard,
    pub game_ports: game_ports::GamePorts,
}

impl<Memory, Display, Disk> A500State<Memory, Display, Disk> {
    /// Converts the three component storage layouts used by file persistence.
    pub fn map_storage<M, V, F>(
        self,
        memory: impl FnOnce(Memory) -> M,
        display: impl FnOnce(Display) -> V,
        disk: impl FnOnce(Disk) -> F,
    ) -> A500State<M, V, F> {
        A500State {
            keyboard_reset_asserted: self.keyboard_reset_asserted,
            disk_activity_generation: self.disk_activity_generation,
            cck: self.cck,
            config: self.config,
            cpu: self.cpu,
            physical_memory: memory(self.physical_memory),
            agnus: self.agnus,
            denise: display(self.denise),
            paula: self.paula,
            cia_a: self.cia_a,
            cia_b: self.cia_b,
            floppy: disk(self.floppy),
            keyboard: self.keyboard,
            game_ports: self.game_ports,
        }
    }
}

impl A500Machine {
    /// Captures a pure machine snapshot without host I/O or preview encoding
    pub fn save_state(&self) -> A500State {
        self.capture_progress(
            self.floppy
                .with_track_storage(|drive| self.floppy.tracks(drive).clone()),
        )
    }

    /// Captures resident memory, ROM and display with the supplied disk storage.
    pub fn capture_progress<Disk>(&self, floppy: Disk) -> MachineProgress<Disk> {
        self.capture_with_storage(
            self.memory_bus.memory_snapshot(),
            self.memory_bus.denise.clone(),
            floppy,
        )
    }

    /// Captures the motherboard and unaffected components alongside the
    /// supplied storage representations.
    pub fn capture_with_storage<M, V, F>(
        &self,
        physical_memory: M,
        denise: V,
        floppy: F,
    ) -> A500State<M, V, F> {
        A500State {
            keyboard_reset_asserted: self.keyboard_reset_asserted,
            disk_activity_generation: self.disk_activity_generation,
            cck: self.cck,
            config: self.config.clone(),
            cpu: self.cpu.state.clone(),
            physical_memory,
            agnus: self.memory_bus.agnus.clone(),
            denise,
            paula: self.memory_bus.paula.clone(),
            cia_a: self.memory_bus.cia_a.clone(),
            cia_b: self.memory_bus.cia_b.clone(),
            floppy,
            keyboard: self.keyboard.clone(),
            game_ports: self.game_ports.clone(),
        }
    }

    /// Restores a complete machine state snapshot, adopting configuration and memory
    pub fn load_state(&mut self, state: &A500State) {
        self.load_owned_state(state.clone());
    }

    /// Installs an owned full snapshot without copying prepared media.
    pub fn load_owned_state(&mut self, state: A500State) {
        self.config = state.config;
        self.memory_bus.restore_memory(state.physical_memory);
        self.cck = state.cck;
        self.cpu.restore_state(state.cpu);
        // Battery time and register latches remain independent of snapshots.
        self.memory_bus.rtc.model = self.config.rtc();
        self.memory_bus.agnus = state.agnus;
        self.memory_bus.denise = state.denise;
        self.memory_bus.paula = state.paula;
        self.memory_bus.cia_a = state.cia_a;
        self.memory_bus.cia_b = state.cia_b;
        let mut floppy = floppy::ScheduledFloppy::from_state(state.floppy, self.cck);
        let pins = &self.memory_bus.cia_a.pins;
        floppy.restore_captured_drive_sense(pins.incoming_port_a.unwrap_or(pins.port_a_input));
        floppy.reuse_floppy_recording_observer(&mut self.floppy);
        self.floppy = floppy;
        self.keyboard = state.keyboard;
        self.game_ports = state.game_ports;
        self.keyboard_reset_asserted = state.keyboard_reset_asserted;
        self.disk_activity_generation = state.disk_activity_generation;

        // Signal levels and unconsumed output changes are serialized state.
        // Routing here would consume an event before its next modeled phase.
    }
}
