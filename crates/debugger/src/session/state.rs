//! Snapshot, JSON and quicksave persistence for a headless session.

use machine_loop::A500State;
use save_state::{MediaSources, SaveState, SaveStateError};

use super::DebuggerSession;

impl DebuggerSession {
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
        self.machine.reset_tracking(false);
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
