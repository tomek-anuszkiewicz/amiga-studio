//! An owned machine and Studio controls for headless diagnostic sessions.

use config::A500Config;
use machine_loop::{floppy::MagneticRecordings, A500Machine, A500State};
use physical_memory::PhysicalMemory;
use save_state::{MediaSources, SourceImage};

use crate::loader::inject_binary;
use crate::studio::{Studio, StudioControl};

mod state;

#[derive(Debug, Clone)]
pub struct DebuggerSession {
    pub machine: A500Machine,
    pub studio: Studio,
    pub sources: MediaSources,
    quicksave: Option<(Box<A500State>, MediaSources)>,
}

impl DebuggerSession {
    pub fn from_config(config: A500Config) -> Self {
        Self {
            machine: A500Machine::new(config),
            studio: Studio::default(),
            sources: MediaSources::default(),
            quicksave: None,
        }
    }

    pub fn new() -> Self {
        Self::from_config(A500Config::default())
    }

    pub fn control(&mut self) -> StudioControl<'_> {
        self.studio.control(&mut self.machine)
    }

    pub fn pause_pending(&self) -> bool {
        self.machine.running && self.machine.pause_at_field
    }

    pub fn toggle_run(&mut self) {
        if self.machine.running {
            self.control().request_pause();
        } else {
            self.control().run();
        }
    }

    pub fn reset(&mut self) {
        self.machine.reset();
        self.machine.reset_tracking(true);
        self.control().reset_tracking(true);
    }

    pub fn reset_warm(&mut self) {
        self.machine.reset_warm();
        self.machine.reset_tracking(false);
        self.control().reset_tracking(false);
    }

    pub fn take_floppy_recordings(&mut self) -> MagneticRecordings {
        self.machine.floppy.take_floppy_recordings()
    }

    /// Direct reference to the machine's physical memory
    #[inline]
    pub fn bus(&self) -> &PhysicalMemory {
        &self.machine.physical_memory
    }

    /// Loads binary data into memory and optionally sets PC & primes prefetch
    pub fn load_binary(
        &mut self,
        target_addr: u32,
        data: &[u8],
        auto_prime: bool,
    ) -> Result<usize, physical_memory::KickstartSizeError> {
        let result = inject_binary(
            &mut self.machine.cpu,
            &mut self.machine.physical_memory,
            target_addr,
            data,
            auto_prime,
        );
        if result.is_ok() {
            if auto_prime {
                self.control().invalidate_instruction_tracking();
            }
            if target_addr & physical_memory::MASK_PHYSICAL_ADDRESS
                == config::address_map::KICKSTART_BASE
                && self.machine.physical_memory.kickstart_rom() == data
            {
                self.sources.rom = Some(SourceImage {
                    name: None,
                    bytes: data.to_vec(),
                });
            }
        }
        result
    }
}

impl Default for DebuggerSession {
    fn default() -> Self {
        Self::new()
    }
}
