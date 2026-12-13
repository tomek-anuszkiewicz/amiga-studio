//! Snapshot, JSON and quicksave persistence for a headless session.

use machine_loop::A500State;
use save_state::{MediaSources, RestoreSources, SaveState, SaveStateError};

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

    /// Exports using explicitly supplied sources, including a previously patched ROM.
    pub fn save_state_to_json_with_sources(
        &self,
        sources: &MediaSources,
    ) -> Result<String, SaveStateError> {
        SaveState::capture(&self.machine, sources)?.to_json_pretty()
    }

    /// Restores a JSON snapshot with the current ROM source. For saves with
    /// mounted disks, supply prepared candidates via `load_state_from_json_with_sources`.
    pub fn load_state_from_json(&mut self, json_str: &str) -> Result<(), SaveStateError> {
        self.load_state_from_json_with_sources(
            json_str,
            RestoreSources {
                rom: self.sources.rom.clone(),
                ..RestoreSources::default()
            },
        )
    }

    /// Resolves prepared named disks by locator and anonymous disks by their saved drive.
    pub fn load_state_from_json_with_sources(
        &mut self,
        json: &str,
        mut sources: RestoreSources,
    ) -> Result<(), SaveStateError> {
        let saved = SaveState::from_json(json)?;
        let drives = saved.saved_drives();
        let candidates: [_; config::FLOPPY_DRIVE_COUNT] = std::array::from_fn(|drive| {
            if !drives[drive].inserted {
                return None;
            }
            match drives[drive].locator {
                Some(locator) => {
                    let indices = drive..sources.disks.len();
                    indices.chain(0..drive).find(|&index| {
                        sources.disks[index]
                            .as_ref()
                            .is_some_and(|disk| disk.locator() == Some(locator))
                    })
                }
                None => sources.disks[drive]
                    .as_ref()
                    .filter(|disk| disk.locator().is_none())
                    .map(|_| drive),
            }
        });
        sources.disks = std::array::from_fn(|drive| {
            let index = candidates[drive]?;
            if candidates[drive + 1..].contains(&Some(index)) {
                sources.disks[index].clone()
            } else {
                sources.disks[index].take()
            }
        });
        if saved.synthetic_rom() {
            sources.rom = None;
        }
        let media = sources.media_sources();
        let state = saved.restore(sources)?;
        self.load_player_state(state, media);
        Ok(())
    }

    /// Installs an already resolved player snapshot and records its source identities.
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
