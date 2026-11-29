//! An owned machine and Studio controls for headless diagnostic sessions.

use config::A500Config;
use machine_loop::{execution::Execution, floppy::FloppyRecording, A500Machine, A500State};
use physical_memory::PhysicalMemory;
use save_state::{ManualProgress, MediaSources, SaveState, SaveStateError, SourceImage};

use crate::loader::inject_binary;
use crate::studio::{Studio, StudioControl};

#[derive(Debug, Clone)]
pub struct DebuggerSession {
    pub machine: A500Machine,
    pub studio: Studio,
    pub execution: Execution,
    pub sources: MediaSources,
    quicksave: Option<(Box<A500State>, MediaSources)>,
}

impl DebuggerSession {
    pub fn from_config(config: A500Config) -> Self {
        Self {
            machine: A500Machine::new(config),
            studio: Studio::default(),
            execution: Execution::default(),
            sources: MediaSources::default(),
            quicksave: None,
        }
    }

    pub fn new() -> Self {
        Self::from_config(A500Config::default())
    }

    pub fn control(&mut self) -> StudioControl<'_> {
        self.studio.control(&mut self.machine, &mut self.execution)
    }

    pub fn at_frame_boundary(&self) -> bool {
        self.machine.denise.frame_cursor.field_finished
    }

    pub fn pause_pending(&self) -> bool {
        self.execution.running && self.execution.pause_at_field
    }

    pub fn toggle_run(&mut self) {
        if self.execution.running {
            self.control().request_pause();
        } else {
            self.control().run();
        }
    }

    pub fn reset(&mut self) {
        self.machine.reset();
        self.execution.reset_tracking(true);
        self.control().reset_tracking(true);
    }

    pub fn reset_warm(&mut self) {
        self.machine.reset_warm();
        self.execution.reset_tracking(false);
        self.control().reset_tracking(false);
    }

    pub fn take_floppy_recordings(&mut self) -> Vec<FloppyRecording> {
        self.execution.take_floppy_recordings(&mut self.machine)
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

    /// Installs a complete Kickstart image and boots its reset vectors, paused.
    /// Validation precedes every mutation, including reset and execution state.
    pub fn load_rom(&mut self, data: &[u8]) -> Result<(), physical_memory::KickstartSizeError> {
        physical_memory::validate_kickstart_size(data.len())?;
        self.load_named_rom(SourceImage {
            name: None,
            bytes: data.to_vec(),
        })
    }

    pub fn load_named_rom(
        &mut self,
        source: SourceImage,
    ) -> Result<(), physical_memory::KickstartSizeError> {
        save_state::launch::install_rom(&mut self.machine, &mut self.sources, source)?;
        self.execution.reset_tracking(true);
        self.control().reset_tracking(true);
        Ok(())
    }

    /// Saves the current machine state into an `A500State` snapshot
    pub fn save_state(&self) -> A500State {
        self.machine.save_state()
    }

    /// Restore a machine snapshot and synchronize Studio tracking.
    pub fn load_state(&mut self, state: &A500State) {
        self.machine.load_state(state);
        self.sources = MediaSources::default();
        self.finish_state_load();
    }

    fn finish_state_load(&mut self) {
        self.execution.clear_floppy_recordings();
        self.execution.reset_tracking(false);
        self.control().reset_tracking(false);
        self.control().synchronize_inspection();
    }

    /// Serializes machine state to pretty-printed JSON
    pub fn save_state_to_json(&self) -> Result<String, SaveStateError> {
        self.save_state_to_json_with_sources(&self.sources)
    }

    /// Exports using explicitly supplied bytes, including a previously patched ROM.
    pub fn save_state_to_json_with_sources(
        &self,
        sources: &MediaSources,
    ) -> Result<String, SaveStateError> {
        SaveState::capture(&self.machine, sources)?.to_json_pretty()
    }

    /// Restores a JSON snapshot using sources present in the current session.
    pub fn load_state_from_json(&mut self, json_str: &str) -> Result<(), SaveStateError> {
        self.load_state_from_json_with_sources(json_str, self.sources.clone())
    }

    /// Resolves named disks by locator and anonymous disks from their saved drives.
    pub fn load_state_from_json_with_sources(
        &mut self,
        json: &str,
        mut sources: MediaSources,
    ) -> Result<(), SaveStateError> {
        let saved = SaveState::from_json(json)?;
        let drives = saved.saved_drives();
        sources.disks = std::array::from_fn(|drive| {
            if !drives[drive].inserted {
                return None;
            }
            match drives[drive].locator {
                Some(locator) => {
                    let (earlier, from_target) = sources.disks.split_at(drive);
                    from_target
                        .iter()
                        .chain(earlier)
                        .flatten()
                        .find(|image| image.name.as_deref() == Some(locator))
                }
                None => sources.disks[drive]
                    .as_ref()
                    .filter(|image| image.name.is_none()),
            }
            .cloned()
        });
        if saved.synthetic_rom() {
            sources.rom = None;
        }
        let state = saved.restore(&sources)?;
        self.load_player_state(state, sources);
        Ok(())
    }

    /// Installs an already resolved player snapshot and keeps its source images.
    pub fn load_player_state(&mut self, state: Box<A500State>, sources: MediaSources) {
        self.machine.load_owned_state(*state);
        self.sources = sources;
        self.finish_state_load();
    }

    /// Capture Manual progress and the ROM source needed for later file export.
    pub fn capture_manual_progress(&self) -> Result<ManualProgress, SaveStateError> {
        ManualProgress::capture(&self.machine, &self.sources)
    }

    /// Replace the single in-memory quicksave with the current machine state.
    pub fn quick_save(&mut self) {
        self.quicksave = Some((Box::new(self.save_state()), self.sources.clone()));
    }

    /// Inspect the stored state without changing the running machine.
    pub fn quicksave(&self) -> Option<&A500State> {
        self.quicksave.as_ref().map(|(state, _)| state.as_ref())
    }

    /// Restore the in-memory quicksave. The caller controls whether to resume.
    pub fn quick_load(&mut self) -> Result<(), SaveStateError> {
        let (state, sources) = self
            .quicksave
            .as_ref()
            .ok_or_else(|| SaveStateError::CorruptedData("No quicksave is available".into()))?;
        self.machine.load_state(state);
        self.sources = sources.clone();
        self.finish_state_load();
        Ok(())
    }
}

impl Default for DebuggerSession {
    fn default() -> Self {
        Self::new()
    }
}
