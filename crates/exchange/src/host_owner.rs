//! Complete machine ownership and host pacing, without thread or browser handles.

use crate::host_commands::{
    HostCommand, HostObservation, HostReply, HostRequest, HostStatus, HostValue, InputObservation,
    StorageFailure,
};
use crate::host_video::InterlacedPair;
use crate::machine_config::DeviceKind;
use crate::playback::Playback;
use crate::rtc_battery::RtcBattery;
use config::FLOPPY_DRIVE_COUNT;
use machine_loop::A500Machine;
use save_state::disk_image::tracks_match_adf;
use save_state::{launch, ManualProgress, MediaSources, SaveAssociation};

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
#[path = "../tests/support/browser_video_marker.rs"]
mod browser_video_marker;
mod disks;
#[cfg(feature = "fps-benchmark")]
mod fps;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/host_session.rs"]
mod host_session;
#[cfg(all(windows, feature = "native-app-tests"))]
#[path = "../tests/support/native_vigilante_observation.rs"]
mod native_vigilante_observation;
mod restore;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/test_host_input.rs"]
mod test_host_input;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/test_host_owner.rs"]
mod test_host_owner;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/test_host_owner_drive_activity.rs"]
mod test_host_owner_drive_activity;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/test_host_owner_video.rs"]
mod test_host_owner_video;
mod video;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/video_read.rs"]
mod video_read;
#[cfg(not(target_arch = "wasm32"))]
mod views;
use disks::PlayerDisks;
use restore::FileLoad;
use std::time::Duration;

#[derive(Debug)]
struct ManualQuickSave {
    progress: ManualProgress,
    association: SaveAssociation,
    read_only: [bool; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug)]
pub struct MachineOwner {
    machine: Box<A500Machine>,
    drive_sequences: [u64; FLOPPY_DRIVE_COUNT],
    drive_reset_sequence: u64,
    sources: MediaSources,
    #[cfg(not(target_arch = "wasm32"))]
    studio: views::StudioOwner,
    #[cfg(all(not(target_arch = "wasm32"), feature = "fps-benchmark"))]
    floppy_clock: std::time::Instant,
    #[cfg(feature = "fps-benchmark")]
    fps_peak: Option<fps::PeakMeasurement>,
    playback: Playback,
    #[cfg(all(windows, feature = "native-app-tests"))]
    vigilante_checkpoint: Option<native_vigilante_observation::Checkpoint>,
    generation: u64,
    publication: u64,
    pending_image: bool,
    present_image: bool,
    picture_requests: std::collections::VecDeque<u64>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub(crate) execution_gate: Option<crate::host_runtime::ExecutionGate>,
    pair: InterlacedPair,
    video_layout: Option<(u64, u64)>,
    shutdown: bool,
    manually_paused: bool,
    #[cfg(target_arch = "wasm32")]
    resume_after_overlap: Option<bool>,
    storage_exhausted: bool,
    storage_failures: Vec<StorageFailure>,
    #[cfg(not(target_arch = "wasm32"))]
    floppy_log: Option<async_channel::Sender<StorageFailure>>,
    revision: u64,
    association: SaveAssociation,
    manual_quicksave: Option<ManualQuickSave>,
    disks: PlayerDisks,
}

impl MachineOwner {
    pub(crate) fn capture_save(&self) -> Result<save_state::SaveState, String> {
        let mut saved = save_state::SaveState::capture(&self.machine, &self.sources)
            .map_err(|error| error.to_string())?;
        saved.header.timestamp = crate::host_clock::utc_now().max(0) as u64;
        saved.header.association = self.association.clone();
        saved.header.read_only = self.disks.read_only;
        Ok(saved)
    }

    pub(crate) fn set_startup_sources(&mut self, sources: MediaSources) {
        self.sources = sources;
    }

    fn with_machine(
        mut machine: Box<A500Machine>,
        #[cfg(not(target_arch = "wasm32"))] studio: impl FnOnce() -> views::StudioOwner,
    ) -> Self {
        let generation = 1;
        let disks = PlayerDisks::new(&machine);
        machine.floppy.enable_floppy_recording_observer();
        let video_layout = Some((generation, machine.denise.frame_builder.layout));
        Self {
            machine,
            drive_sequences: [0; FLOPPY_DRIVE_COUNT],
            drive_reset_sequence: 0,
            sources: MediaSources::default(),
            playback: Playback::default(),
            #[cfg(all(windows, feature = "native-app-tests"))]
            vigilante_checkpoint: None,
            #[cfg(feature = "fps-benchmark")]
            fps_peak: None,
            generation,
            publication: 0,
            pending_image: false,
            present_image: false,
            picture_requests: Default::default(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
            execution_gate: None,
            video_layout,
            pair: InterlacedPair::default(),
            shutdown: false,
            manually_paused: false,
            #[cfg(target_arch = "wasm32")]
            resume_after_overlap: None,
            storage_exhausted: false,
            storage_failures: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            floppy_log: None,
            revision: 0,
            association: SaveAssociation::default(),
            manual_quicksave: None,
            disks,
            #[cfg(not(target_arch = "wasm32"))]
            studio: studio(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "fps-benchmark"))]
            floppy_clock: std::time::Instant::now(),
        }
    }

    fn gameplay_enabled(&self) -> bool {
        self.continuous_run()
            && !self.machine.pause_at_field
            && !self.shutdown
            && !self.machine.cpu.state.is_halted()
            && !self.view_switch_pending()
    }

    fn run(&mut self) {
        if self.storage_exhausted {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(resume) = &mut self.resume_after_overlap {
            *resume = true;
            return;
        }
        self.manually_paused = false;
        if !self.machine.running {
            self.machine.discard_audio_samples();
            self.start_execution();
        }
    }

    fn pause(&mut self) {
        #[cfg(target_arch = "wasm32")]
        if let Some(resume) = &mut self.resume_after_overlap {
            *resume = false;
        }
        self.release_gameplay();
        self.request_execution_pause();
    }

    fn suspend_for_storage(&mut self) {
        self.storage_exhausted = true;
        self.machine.stop();
        self.release_gameplay();
    }

    pub(crate) fn report_storage_failure(&mut self, failure: StorageFailure) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(log) = &self.floppy_log {
            let _ = log.try_send(failure.clone());
        }
        if failure.space_exhausted && !self.storage_exhausted {
            self.suspend_for_storage();
        }
        self.storage_failures.push(failure);
    }

    pub fn take_storage_reports(&mut self) -> Vec<StorageFailure> {
        std::mem::take(&mut self.storage_failures)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn attach_floppy_log(&mut self, log: async_channel::Sender<StorageFailure>) {
        for failure in &self.storage_failures {
            let _ = log.try_send(failure.clone());
        }
        self.floppy_log = Some(log);
    }

    fn release_gameplay(&mut self) {
        self.playback.collected_input.clear();
        self.playback.input.release(&mut self.machine);
    }

    fn reset(&mut self, cold: bool) {
        if cold {
            self.machine.reset();
        } else {
            self.machine.reset_warm();
        }
        self.reset_tracking(cold);
    }

    fn reset_tracking(&mut self, cold: bool) {
        self.reset_drive_activity();
        self.machine.reset_tracking(cold);
        self.reset_view_tracking(cold);
    }

    fn reset_drive_activity(&mut self) {
        self.drive_reset_sequence = self.drive_reset_sequence.wrapping_add(1);
        self.drive_sequences.fill(0);
    }

    fn collect_drive_activity(&mut self) {
        for (sequence, active) in self
            .drive_sequences
            .iter_mut()
            .zip(self.machine.floppy.take_activity())
        {
            if active {
                *sequence = sequence.wrapping_add(1);
            }
        }
    }

    pub fn status(&self) -> HostStatus {
        HostStatus {
            revision: self.revision,
            generation: self.generation,
            #[cfg(not(target_arch = "wasm32"))]
            view: self.studio.view,
            #[cfg(not(target_arch = "wasm32"))]
            view_epoch: self.studio.view_epoch,
            #[cfg(not(target_arch = "wasm32"))]
            switch_pending: self.view_switch_pending(),
            cck: self.machine.cck,
            input_deliveries: self.playback.input_deliveries,
            last_input_cck: self.playback.last_input_cck,
            input_poll_seconds: f64::from(self.machine.agnus.field_ccks())
                / f64::from(self.machine.config.video_standard().color_clock_hz())
                / f64::from(crate::host_input::DELIVERIES_PER_FIELD),
            field_number: self.machine.denise.frame_builder.frame_number,
            publication: self.publication,
            running: self.machine.running,
            manually_paused: self.manually_paused,
            continuous_run: self.continuous_run(),
            pause_pending: self.machine.running && self.machine.pause_at_field,
            speed: self.playback.speed(),
            fps: self.playback.fps(),
            #[cfg(feature = "fps-benchmark")]
            fps_peak_ready: self.fps_peak.as_ref().is_some_and(|peak| !peak.observing()),
            battery: RtcBattery::from_core(self.machine.rtc.battery_data()),
            rtc_time: self.machine.rtc.time(),
            shutdown: self.shutdown,
            halted: self.machine.cpu.state.is_halted(),
            stopped: self.machine.cpu.state.is_stopped(),
            storage_exhausted: self.storage_exhausted,
            ports: launch::port_kinds(&self.machine.game_ports).map(DeviceKind::from_core),
            drive_reset_sequence: self.drive_reset_sequence,
            drives: std::array::from_fn(|index| {
                let drive = self.machine.floppy.drive(index);
                crate::host_commands::DriveStatus {
                    connected: drive.connected,
                    inserted: drive.disk_inserted,
                    read_only: self.disks.read_only[index],
                    write_source: self.disks.write_source(index),
                    write_access: self.disks.write_access(index),
                    write_failed: self.disks.write_failed[index],
                    activity_sequence: self.drive_sequences[index],
                }
            }),
            has_quicksave: self.manual_quicksave.is_some(),
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub fn execute(&mut self, request: HostRequest) -> HostReply {
        let mut errors = Vec::new();
        let prepared = if request.generation == self.generation
            && !self.storage_exhausted
            && self.check_view_request(&request).is_ok()
        {
            self.plan_adf_reads(&request.command)
                .and_then(|reads| reads.read_on_host(&mut errors))
        } else {
            Ok(Default::default())
        };
        let mut reply = self.execute_prepared(request, prepared);
        crate::host_media::append_preparation_failures(&mut reply, errors);
        reply
    }

    pub(crate) fn cancel_media_request(&mut self, request: HostRequest) -> HostReply {
        self.release_disk_settlement(&request.command);
        HostReply {
            id: request.id,
            status: self.status(),
            value: Ok(HostValue::MediaPreparationCanceled),
        }
    }

    pub(crate) fn execute_prepared(
        &mut self,
        request: HostRequest,
        prepared: Result<crate::host_media::PreparedAdfs, String>,
    ) -> HostReply {
        let id = request.id;
        let was_running = self.machine.running;
        let step = self.track_explicit_step(&request.command);
        let observing = matches!(
            &request.command,
            HostCommand::Observe(_) | HostCommand::CurrentPicture { .. }
        );
        let explicit_picture = matches!(&request.command, HostCommand::CurrentPicture { .. });
        let restore = request.command.restores_picture();
        let visual_edit = request.command.refreshes_stopped_picture();
        let before = self.status();
        let value = if request.generation != self.generation
            && !matches!(&request.command, HostCommand::SuspendForStorage)
        {
            self.release_disk_settlement(&request.command);
            Err("Command belongs to an obsolete runtime generation".into())
        } else {
            self.execute_current(request, prepared)
        };
        let after = self.status();
        let invalidated = after.running
            || after.generation != before.generation
            || after.cck != before.cck
            || (visual_edit && value.is_ok());
        #[cfg(not(target_arch = "wasm32"))]
        let invalidated =
            invalidated || after.view_epoch != before.view_epoch || after.switch_pending;
        if value.is_ok() && (explicit_picture || restore) {
            if restore {
                self.cancel_picture_request();
            }
            if self.picture_requests.is_empty() {
                self.pending_image = true;
                self.present_image = true;
            }
            self.picture_requests.push_back(id);
        } else if (was_running && !after.running)
            || (!self.picture_requests.is_empty() && invalidated)
        {
            self.cancel_picture_request();
        }
        let advanced_while_paused = self.finish_explicit_step(step, value.is_ok());
        if (was_running && !self.machine.running) || advanced_while_paused {
            self.collect_drive_activity();
        }
        if !self.machine.running {
            self.collect_disk_writes();
        }
        if !observing && !self.machine.running {
            self.playback.reset_timing();
        }
        HostReply {
            id,
            status: self.status(),
            value,
        }
    }

    fn execute_current(
        &mut self,
        request: HostRequest,
        prepared: Result<crate::host_media::PreparedAdfs, String>,
    ) -> Result<HostValue, String> {
        self.check_view_request(&request)?;
        if let HostCommand::CurrentPicture { cck } = &request.command {
            let stale =
                self.machine.running || *cck != self.machine.cck || self.view_switch_pending();
            #[cfg(not(target_arch = "wasm32"))]
            let stale = stale || request.view_epoch != self.studio.view_epoch;
            return if stale {
                Err("The requested stopped picture is obsolete".into())
            } else {
                Ok(HostValue::Done)
            };
        }
        let may_settle_storage = matches!(
            &request.command,
            HostCommand::Shutdown
                | HostCommand::Observe(_)
                | HostCommand::SupplyUtc(_)
                | HostCommand::Pause
                | HostCommand::PauseForNavigation
                | HostCommand::SuspendForStorage
        );
        if self.storage_exhausted && !may_settle_storage {
            self.release_disk_settlement(&request.command);
            return Err("Storage space is exhausted".into());
        }
        let advances_revision = !matches!(
            &request.command,
            HostCommand::Observe(_) | HostCommand::SupplyUtc(_)
        );
        let advances_revision =
            advances_revision && !matches!(&request.command, HostCommand::SaveSnapshot);
        if advances_revision && !Self::observes_stopped_machine(&request.command) {
            self.revision = self.revision.wrapping_add(1);
        }
        self.check_disk_barrier(&request.command)?;
        self.release_disk_settlement(&request.command);
        if self.storage_exhausted && !may_settle_storage {
            return Err("Storage space is exhausted".into());
        }
        self.apply(request.command, prepared?)
    }

    fn observe(&self, observation: HostObservation) -> Result<HostValue, String> {
        let machine = &self.machine;
        match observation {
            #[cfg(all(
                not(target_arch = "wasm32"),
                any(test, feature = "native-test-observation")
            ))]
            HostObservation::MachineState => Ok(HostValue::MachineState(
                crate::test_support::MachineObservation::new(machine.save_state()),
            )),
            HostObservation::Input { key } => {
                let ports = &machine.game_ports;
                Ok(HostValue::Input(InputObservation {
                    ciaa_port_a_inputs: ports.sample_ciaa_port_a_inputs(),
                    potgor: ports.potgor(),
                    direction_pins: ports.pins.direction_pins,
                    fire1_pressed: [ports.fire1_port1(), ports.fire1_port2()],
                    key_held: key.map(|code| machine.keyboard.is_key_held(code)),
                    caps_lock_active: machine.keyboard.caps_lock_active,
                }))
            }
            HostObservation::Execution {
                data_register,
                word_address,
            } => {
                if data_register >= cpu::state::REGISTER_COUNT {
                    return Err("Invalid CPU register index".into());
                }
                Ok(HostValue::Execution {
                    data_register: machine.cpu.state.d_long(data_register),
                    memory_word: word_address.map(|address| {
                        machine
                            .physical_memory
                            .read_word_debug(address & physical_memory::MASK_PHYSICAL_ADDRESS)
                    }),
                })
            }
            HostObservation::Drive {
                drive,
                expected_adf,
            } => {
                if drive >= FLOPPY_DRIVE_COUNT {
                    return Err("Invalid floppy drive index".into());
                }
                let drive = machine.floppy.drive(drive);
                let tracks_match = expected_adf
                    .map(|adf| {
                        tracks_match_adf(&drive, &adf).ok_or_else(|| "Invalid ADF size".to_string())
                    })
                    .transpose()?;
                Ok(HostValue::Drive {
                    inserted: drive.disk_inserted,
                    tracks_match,
                })
            }
            #[cfg(feature = "fps-benchmark")]
            HostObservation::Fps(observation) => self.observe_fps(observation).map(HostValue::Fps),
        }
    }

    pub fn collect_input(&mut self, event: crate::host_input::HostInputEvent) {
        if self.gameplay_enabled() {
            if let crate::host_input::HostInputEvent::ReleaseMouse { port } = event {
                self.playback.input.pending.discard_mouse(port);
            }
            self.playback.collected_input.push(event);
        }
    }

    fn new_generation(&mut self) {
        #[cfg(feature = "fps-benchmark")]
        {
            self.fps_peak = None;
        }
        self.release_gameplay();
        self.generation = self.generation.wrapping_add(1);
        self.pair = InterlacedPair::default();
        self.cancel_picture_request();
        self.playback.reset_timing();
    }

    fn cancel_picture_request(&mut self) {
        self.picture_requests.clear();
        self.video_layout = None;
        self.pending_image = false;
        self.present_image = false;
    }

    pub(super) fn release_previous_pixels(&mut self) {
        self.machine.denise.frame_builder.resolve_pixels();
    }

    pub(super) fn has_requested_picture(&self) -> bool {
        !self.picture_requests.is_empty()
    }

    pub(super) fn awaiting_picture(&self, id: u64) -> bool {
        self.picture_requests.front() == Some(&id)
    }

    fn apply(
        &mut self,
        command: HostCommand,
        mut opened: crate::host_media::PreparedAdfs,
    ) -> Result<HostValue, String> {
        match command {
            HostCommand::CurrentPicture { .. } => return Ok(HostValue::Done),
            HostCommand::Run => self.run(),
            HostCommand::Pause => {
                self.manually_paused = true;
                self.pause();
            }
            HostCommand::PauseForNavigation => self.pause(),
            HostCommand::SuspendForStorage => self.suspend_for_storage(),
            #[cfg(feature = "fps-benchmark")]
            HostCommand::Fps(command) => return self.apply_fps(command).map(HostValue::Fps),
            HostCommand::Slower => self.playback.slower(),
            HostCommand::Faster => self.playback.faster(),
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::SwitchView(view) => self.switch_view(view)?,
            HostCommand::Reset => {
                self.reset(true);
                self.new_generation();
            }
            HostCommand::ResetWarm => {
                self.reset(false);
                self.new_generation();
            }
            HostCommand::ResetPlayer(startup) => {
                if let Some(startup) = startup {
                    self.restore_startup_disks(startup, &mut opened)?;
                }
                self.reset(true);
                self.new_generation();
                self.run();
                return Ok(HostValue::PlayerReset(self.association.mounted.clone()));
            }
            HostCommand::SupplyUtc(utc) => self.machine.rtc.supply_host_utc(utc),
            HostCommand::LoadRtcBattery(battery) => {
                self.machine.rtc.load_battery(battery.into_core())
            }
            HostCommand::Shutdown => {
                self.machine.stop();
                self.release_gameplay();
                self.release_disk_bindings();
                self.shutdown = true;
            }
            HostCommand::SaveSnapshot => {
                return self
                    .capture_save()?
                    .to_json()
                    .map(HostValue::Snapshot)
                    .map_err(|error| error.to_string());
            }
            HostCommand::RestorePlayer {
                json,
                media,
                game_id,
                ports,
                resume,
            } => {
                return self.restore_player_file(
                    &json,
                    media,
                    game_id.as_deref(),
                    ports,
                    resume,
                    FileLoad::SavedProgress,
                    &mut opened,
                );
            }
            HostCommand::LoadPlayerQuick {
                json,
                media,
                game_id,
                ports,
            } => {
                return self.restore_player_file(
                    &json,
                    media,
                    Some(&game_id),
                    ports,
                    true,
                    FileLoad::Quick,
                    &mut opened,
                );
            }
            HostCommand::QuickSave => {
                self.manual_quicksave = Some(ManualQuickSave {
                    progress: ManualProgress::capture(&self.machine, &self.sources)
                        .map_err(|error| error.to_string())?,
                    association: self.association.clone(),
                    read_only: self.disks.read_only,
                });
            }
            HostCommand::QuickLoad { media, ports } => {
                return self.restore_manual_quicksave(media, ports, &mut opened);
            }
            HostCommand::Launch {
                mut setup,
                association,
                rom_name,
                mut disk_names,
                disk_files,
                read_only,
            } => {
                let display_names = disk_names.clone();
                let bindings = self.resolve_launch_media(
                    &mut setup,
                    &association,
                    &mut disk_names,
                    &disk_files,
                    &mut opened,
                )?;
                for (drive, id) in association.mounted.iter().enumerate() {
                    if let Some(id) = id {
                        if setup.disks[drive].is_none() {
                            return Err(format!("ADF for DF{drive} ({id}) is unavailable"));
                        }
                    }
                }
                let mut replacement = setup.into_core().prepare_with_disk_names(&display_names)?;
                replacement.sources.name_images(rom_name, disk_names);
                replacement
                    .machine
                    .floppy
                    .reuse_floppy_recording_observer(&mut self.machine.floppy);
                replacement
                    .machine
                    .rtc
                    .supply_host_utc(crate::host_clock::utc_now());
                replacement
                    .machine
                    .rtc
                    .load_battery(self.machine.rtc.battery_data());
                self.machine = replacement.machine;
                self.sources = replacement.sources;
                self.reset_drive_activity();
                self.clear_debugger();
                self.run();
                self.association = association.into_core();
                self.manual_quicksave = None;
                self.new_generation();
                self.disks.read_only = read_only;
                self.disks.managed = [true; config::FLOPPY_DRIVE_COUNT];
                self.start_disk_bindings(bindings, replacement.disk_formats);
            }
            HostCommand::MountDisk {
                drive,
                bytes,
                disk_id,
                name,
                file,
                read_only,
            } => {
                let opened = opened.drives.get_mut(drive).and_then(Option::take);
                self.mount_player_disk(drive, bytes, disk_id, name, file, read_only, opened)?;
            }
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::MountLibraryDisk {
                drive,
                disk_id,
                name,
                ..
            } => {
                let opened = opened.drives.get_mut(drive).and_then(Option::take);
                self.mount_library_disk(drive, disk_id, name.as_deref(), opened)?;
            }
            HostCommand::SetDiskReadOnly { drive, read_only } => self.set_disk_read_only(
                drive,
                read_only,
                opened.drives.get_mut(drive).and_then(Option::take),
            )?,
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RelocateLibraryDisks {
                game_id,
                disk_files,
            } => {
                self.relocate_library_disks(&game_id, &disk_files, opened.relocations)?;
            }
            HostCommand::ReconfigurePorts(ports) => {
                if self.machine.running {
                    return Err("Pause execution before changing the ports".into());
                }
                self.new_generation();
                launch::reconcile_ports(&mut self.machine, ports.map(DeviceKind::into_core));
            }
            HostCommand::Observe(observation) => return self.observe(observation),
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::Studio(command) => return self.apply_paused_command(command),
        }
        Ok(HostValue::Done)
    }

    /// Runs due bounded work, preserving Playback's selected-image batch policy.
    pub fn advance(&mut self, now: f64, elapsed: impl Fn() -> f64) {
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
        if self
            .execution_gate
            .as_ref()
            .is_some_and(|gate| !gate.is_open())
        {
            return;
        }
        if self.machine.running && !self.shutdown {
            let previous_field = self.machine.denise.frame_builder.frame_number;
            let slice = self.advance_playback(now, &elapsed);
            #[cfg(feature = "fps-benchmark")]
            if self.machine.denise.frame_builder.frame_number != previous_field
                && self.fps_peak.as_ref().is_some_and(|peak| peak.observing())
            {
                let boundary = Duration::try_from_secs_f64(now + elapsed())
                    .map_err(|error| format!("Invalid field completion time: {error}"));
                if let Some(peak) = &mut self.fps_peak {
                    peak.record(&self.machine, boundary);
                }
            }
            self.present_image |= slice;
            let frame = &self.machine.denise.frame_builder;
            if frame.frame_number != previous_field {
                if let Some(field) = frame.completed_field {
                    let compatible = field.layout == frame.layout && field.uniform;
                    self.pending_image = if compatible && field.interlaced {
                        self.pair
                            .finish(frame.frame_number, field.layout, field.odd)
                    } else {
                        self.pair = InterlacedPair::default();
                        compatible
                    };
                }
            }
            if !self.machine.running {
                self.cancel_picture_request();
            }
            if self.playback.reset_seen {
                self.reset_drive_activity();
            }
            if self.machine.denise.frame_builder.frame_number != previous_field
                || !self.machine.running
            {
                self.collect_drive_activity();
                self.collect_disk_writes();
            }
            if self.playback.reset_seen {
                if self.view_switch_pending() {
                    self.machine.stop();
                }
                self.new_generation();
            }
            if !self.machine.running {
                self.release_gameplay();
                self.complete_view_switch();
            }
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn advance_game(&mut self, now: f64, elapsed: impl Fn() -> f64) -> bool {
        #[cfg(all(windows, feature = "native-app-tests"))]
        if self.vigilante_checkpoint.is_some() {
            return self.advance_to_vigilante_checkpoint(now, elapsed);
        }
        self.playback
            .advance(now, &mut self.machine, elapsed, A500Machine::run_slice)
    }

    pub fn next_delay(&self, now: f64) -> Option<Duration> {
        if self.picture_requests.is_empty() && (self.pending_image || self.present_image) {
            return Some(Duration::ZERO);
        }
        if !self.machine.running || self.shutdown {
            None
        } else {
            Some(
                self.playback
                    .worker_delay(now, self.machine.config.video_standard()),
            )
        }
    }
}
