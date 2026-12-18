//! An owned machine and Studio controls for headless diagnostic sessions.

use config::A500Config;
use machine_loop::memory_bus::MemoryState;
use machine_loop::{floppy::ChangedTrack, A500Machine, A500State};
use save_state::MediaSources;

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

    pub fn collect_changed_tracks(&mut self, fill: impl FnMut(ChangedTrack<'_>)) {
        self.machine.floppy.collect_changed_tracks(fill);
    }

    /// Direct reference to the machine's physical memory
    pub fn bus(&self) -> &MemoryState {
        &self.machine.memory_bus.memory
    }
}

impl Default for DebuggerSession {
    fn default() -> Self {
        Self::new()
    }
}
