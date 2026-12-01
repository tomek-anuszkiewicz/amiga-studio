//! Complete machine ownership and host pacing, without thread or browser handles.

use crate::host_commands::{
    HostCommand, HostObservation, HostReply, HostRequest, HostStatus, HostValue, InputObservation,
    RestoreMedia, ViewMode,
};
use crate::host_video::{FrameInfo, InterlacedPair, VideoExchange, VideoExchangeError};
use crate::playback::Playback;
use config::FLOPPY_DRIVE_COUNT;
use debugger::studio::Studio;
use debugger::DebuggerSession;
use machine_loop::{paula::audio::StereoSample, A500Machine, A500State};
use save_state::{launch, ManualProgress, MediaSources, SaveAssociation, SaveState, SavedDrive};

mod disks;
mod views;
use disks::PlayerDisks;
pub use disks::{select_manual_disks, DiskChoice};
use std::time::Duration;

#[derive(Debug)]
struct ManualQuickSave {
    progress: ManualProgress,
    association: SaveAssociation,
    read_only: [bool; FLOPPY_DRIVE_COUNT],
}

enum PlayerProgress<'a> {
    File(SaveState),
    Manual(&'a ManualQuickSave),
}

impl PlayerProgress<'_> {
    fn disk_references(&self) -> ([SavedDrive<'_>; FLOPPY_DRIVE_COUNT], &SaveAssociation) {
        match self {
            Self::File(saved) => (saved.saved_drives(), &saved.header.association),
            Self::Manual(saved) => (saved.progress.saved_drives(), &saved.association),
        }
    }
}

struct PreparedRestore {
    state: Box<A500State>,
    sources: MediaSources,
    bindings: [Option<crate::host_media::BoundAdf>; FLOPPY_DRIVE_COUNT],
    association: SaveAssociation,
    read_only: [bool; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileLoad {
    Start,
    Explicit,
    Quick,
}

#[derive(Debug)]
pub struct MachineOwner {
    machine: Box<A500Machine>,
    drive_sequences: [u64; FLOPPY_DRIVE_COUNT],
    drive_reset_sequence: u64,
    sources: MediaSources,
    studio: Option<Box<Studio>>,
    view: ViewMode,
    view_epoch: u64,
    pending_view: Option<ViewMode>,
    playback: Playback,
    generation: u64,
    publication: u64,
    pending_image: bool,
    present_image: bool,
    pair: InterlacedPair,
    video_layout: (u64, u64),
    shutdown: bool,
    revision: u64,
    association: SaveAssociation,
    manual_quicksave: Option<ManualQuickSave>,
    disks: PlayerDisks,
}

impl MachineOwner {
    pub fn video_storage_len(&self) -> usize {
        self.machine.denise.frame_builder.storage_len()
    }

    pub fn new(mut machine: Box<A500Machine>, view: ViewMode) -> Self {
        let generation = 1;
        let disks = PlayerDisks::new(&machine);
        machine.floppy.enable_floppy_recording_observer();
        let video_layout = (generation, machine.denise.frame_builder.layout);
        Self {
            machine,
            drive_sequences: [0; FLOPPY_DRIVE_COUNT],
            drive_reset_sequence: 0,
            sources: MediaSources::default(),
            studio: None,
            view,
            view_epoch: 0,
            pending_view: None,
            playback: Playback::default(),
            generation,
            publication: 0,
            pending_image: true,
            present_image: true,
            video_layout,
            pair: InterlacedPair::default(),
            shutdown: false,
            revision: 0,
            association: SaveAssociation::default(),
            manual_quicksave: None,
            disks,
        }
    }

    /// Adopt a configured headless fixture or inspector session without restoring its state.
    pub fn from_debugger(session: DebuggerSession, view: ViewMode) -> Self {
        let mut owner = Self::new(Box::new(session.machine), view);
        owner.sources = session.sources;
        owner.studio = Some(Box::new(session.studio));
        if view == ViewMode::ScreenOnly {
            owner.studio_control().detach();
        }
        owner.pending_image = !owner.machine.running;
        owner.present_image = owner.pending_image;
        owner
    }

    fn gameplay_enabled(&self) -> bool {
        self.continuous_run()
            && !self.machine.pause_at_field
            && self.pending_view.is_none()
            && !self.shutdown
            && !self.machine.cpu.state.is_halted()
    }

    fn continuous_run(&self) -> bool {
        self.machine.running
            && (self.view == ViewMode::ScreenOnly
                || !self.studio.as_deref().is_some_and(Studio::stepping))
    }

    pub fn read_audio_samples(&mut self, destination: &mut [StereoSample]) -> usize {
        if self.gameplay_enabled() {
            self.machine.read_audio_samples(destination)
        } else {
            0
        }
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
        if let Some(studio) = &mut self.studio {
            studio.control(&mut self.machine).reset_tracking(cold);
        }
        self.complete_view_switch();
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
            view: self.view,
            view_epoch: self.view_epoch,
            switch_pending: self.pending_view.is_some(),
            cck: self.machine.cck,
            input_deliveries: self.playback.input_deliveries,
            last_input_cck: self.playback.last_input_cck,
            input_poll_seconds: f64::from(self.machine.agnus.field_ccks())
                / f64::from(self.machine.config.video_standard().color_clock_hz())
                / f64::from(crate::host_input::DELIVERIES_PER_FIELD),
            field_number: self.machine.denise.frame_builder.frame_number,
            publication: self.publication,
            running: self.machine.running,
            continuous_run: self.continuous_run(),
            pause_pending: self.machine.running && self.machine.pause_at_field,
            speed: self.playback.speed(),
            fps: self.playback.fps(),
            battery: self.machine.rtc.battery_data(),
            rtc_time: self.machine.rtc.time(),
            shutdown: self.shutdown,
            halted: self.machine.cpu.state.is_halted(),
            stopped: self.machine.cpu.state.is_stopped(),
            ports: launch::port_kinds(&self.machine.game_ports),
            drive_reset_sequence: self.drive_reset_sequence,
            drives: std::array::from_fn(|index| {
                let drive = self.machine.floppy.drive(index);
                crate::host_commands::DriveStatus {
                    connected: drive.connected,
                    inserted: drive.disk_inserted,
                    read_only: self.disks.read_only[index],
                    write_access: self.disks.write_access(index),
                    write_conflict: self.disks.write_conflict(index),
                    write_failed: self.disks.error(index).is_some(),
                    activity_sequence: self.drive_sequences[index],
                }
            }),
            has_quicksave: self.manual_quicksave.is_some(),
        }
    }

    pub fn execute(&mut self, request: HostRequest) -> HostReply {
        let was_running = self.machine.running;
        let cck = self.machine.cck;
        let reset_generation = self.machine.disk_activity_generation;
        let explicit_step = matches!(
            request.command,
            HostCommand::StepInstruction | HostCommand::StepCck
        );
        let observing = matches!(&request.command, HostCommand::Observe(_));
        let value = if request.generation != self.generation {
            Err("Command belongs to an obsolete runtime generation".into())
        } else if request.command.studio_only()
            && (self.view != ViewMode::Developer
                || self.pending_view.is_some()
                || request.view_epoch != self.view_epoch)
        {
            Err("Studio command belongs to an inactive view".into())
        } else if let HostCommand::Observe(observation) = request.command {
            self.observe(observation)
        } else {
            if !matches!(
                &request.command,
                HostCommand::SupplyUtc(_)
                    | HostCommand::Inspect
                    | HostCommand::ReadCpu
                    | HostCommand::ReadMemory { .. }
                    | HostCommand::SaveSnapshot
            ) {
                self.revision = self.revision.wrapping_add(1);
            }
            self.check_disk_barrier(&request.command)
                .and_then(|()| self.apply(request.command))
        };
        if explicit_step
            && value.is_ok()
            && self.machine.disk_activity_generation != reset_generation
        {
            self.reset_drive_activity();
        }
        if (was_running && !self.machine.running)
            || (explicit_step && value.is_ok() && self.machine.cck != cck)
        {
            self.collect_drive_activity();
        }
        self.collect_disk_writes();
        self.service_disk_writes();
        if !observing && !self.machine.running {
            self.playback.reset_timing();
        }
        HostReply {
            id: request.id,
            status: self.status(),
            value,
        }
    }

    fn observe(&self, observation: HostObservation) -> Result<HostValue, String> {
        let machine = &self.machine;
        match observation {
            #[cfg(not(target_arch = "wasm32"))]
            HostObservation::MachineState => {
                Ok(HostValue::MachineState(Box::new(machine.save_state())))
            }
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
                        drive
                            .tracks_match_adf(&adf)
                            .ok_or_else(|| "Invalid ADF size".to_string())
                    })
                    .transpose()?;
                Ok(HostValue::Drive {
                    inserted: drive.disk_inserted,
                    tracks_match,
                })
            }
            #[cfg(feature = "game-fps-benchmark")]
            HostObservation::MixedSceneBoot => {
                Ok(crate::game_fps::observe_boot(&machine.physical_memory))
            }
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
        self.release_gameplay();
        self.generation = self.generation.wrapping_add(1);
        self.pair = InterlacedPair::default();
        self.pending_image = !self.machine.running;
        self.present_image = self.pending_image;
        self.playback.reset_timing();
    }

    fn finish_user_load(&mut self, ports: [launch::DeviceKind; 2]) {
        self.new_generation();
        launch::reconcile_ports(&mut self.machine, ports);
    }

    fn file_save_for_restore(
        &self,
        json: &str,
        game_id: Option<&str>,
        kind: FileLoad,
    ) -> Result<SaveState, String> {
        let saved = SaveState::from_json(json).map_err(|error| error.to_string())?;
        if saved.header.association.game_id.as_deref() != game_id
            || (kind == FileLoad::Quick && self.association.game_id.as_deref() != game_id)
        {
            return Err("This save belongs to a different game".into());
        }
        Ok(saved)
    }

    fn manual_save_for_restore(&self) -> Result<&ManualQuickSave, String> {
        let saved = self
            .manual_quicksave
            .as_ref()
            .ok_or("No quicksave is available")?;
        if self.association.game_id.is_some()
            && self.association.game_id != saved.association.game_id
        {
            return Err("This save belongs to a different game".into());
        }
        Ok(saved)
    }

    fn prepare_player_restore(
        &self,
        saved: PlayerProgress<'_>,
        candidates: &RestoreMedia,
    ) -> Result<PreparedRestore, String> {
        let read_only = match &saved {
            PlayerProgress::File(saved) => saved.header.read_only,
            PlayerProgress::Manual(saved) => saved.read_only,
        };
        let (drives, association) = saved.disk_references();
        let mut association = association.clone();
        let (disks, bindings) = self.resolve_player_disks(
            drives,
            &mut association,
            candidates,
            matches!(&saved, PlayerProgress::Manual(_)),
        )?;
        let mut sources = MediaSources { rom: None, disks };
        let state = match saved {
            PlayerProgress::File(saved) => {
                if !saved.synthetic_rom() {
                    let mut roms = candidates.roms.iter().chain(&self.sources.rom);
                    sources.rom = roms
                        .clone()
                        .find(|image| saved.rom_matches(&image.bytes))
                        .or_else(|| roms.next())
                        .cloned();
                }
                saved.restore(&sources)
            }
            PlayerProgress::Manual(saved) => {
                sources.rom = saved.progress.rom_source().cloned();
                saved.progress.restore(&sources)
            }
        }
        .map_err(|error| error.to_string())?;
        Ok(PreparedRestore {
            state,
            sources,
            bindings,
            association,
            read_only,
        })
    }

    fn install_player_restore(
        &mut self,
        restore: PreparedRestore,
        ports: [launch::DeviceKind; 2],
        resume: bool,
        keep_sources: bool,
    ) -> HostValue {
        self.machine.load_owned_state(*restore.state);
        self.sources = restore.sources;
        self.reset_tracking(false);
        if self.view == ViewMode::Developer {
            self.studio_control().synchronize_inspection();
        }
        self.association = restore.association;
        self.disks.read_only = restore.read_only;
        self.disks.managed = [true; FLOPPY_DRIVE_COUNT];
        if keep_sources {
            self.install_disk_bindings(restore.bindings);
        } else {
            self.start_disk_bindings(restore.bindings);
        }
        self.finish_user_load(ports);
        if resume {
            self.run();
        }
        HostValue::PlayerRestored(self.association.clone())
    }

    fn restore_player_file(
        &mut self,
        json: &str,
        media: RestoreMedia,
        game_id: Option<&str>,
        ports: [launch::DeviceKind; 2],
        resume: bool,
        kind: FileLoad,
    ) -> Result<HostValue, String> {
        let saved = self.file_save_for_restore(json, game_id, kind)?;
        let mut restore = self.prepare_player_restore(PlayerProgress::File(saved), &media)?;
        if kind == FileLoad::Start {
            restore.read_only = [true; FLOPPY_DRIVE_COUNT];
        }
        let keep_sources = kind == FileLoad::Quick
            || (self.association.game_id.is_none() && restore.association.game_id.is_none());
        Ok(self.install_player_restore(restore, ports, resume, keep_sources))
    }

    fn apply(&mut self, command: HostCommand) -> Result<HostValue, String> {
        match command {
            HostCommand::Run => self.run(),
            HostCommand::Pause => self.pause(),
            HostCommand::Slower => self.playback.slower(),
            HostCommand::Faster => self.playback.faster(),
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
                    self.restore_startup_disks(startup)?;
                }
                self.reset(true);
                self.new_generation();
                self.run();
                return Ok(HostValue::PlayerReset(self.association.mounted.clone()));
            }
            HostCommand::SupplyUtc(utc) => self.machine.rtc.supply_host_utc(utc),
            HostCommand::LoadRtcBattery(battery) => self.machine.rtc.load_battery(battery),
            HostCommand::Shutdown => {
                self.machine.stop();
                self.release_gameplay();
                self.shutdown = true;
            }
            HostCommand::SaveSnapshot => {
                let mut saved = save_state::SaveState::capture(&self.machine, &self.sources)
                    .map_err(|error| error.to_string())?;
                saved.header.timestamp = crate::host_clock::utc_now().max(0) as u64;
                saved.header.association = self.association.clone();
                saved.header.read_only = self.disks.read_only;
                return saved
                    .to_json()
                    .map(HostValue::Snapshot)
                    .map_err(|e| e.to_string());
            }
            HostCommand::RestorePlayer {
                json,
                media,
                game_id,
                ports,
                resume,
                start,
            } => {
                let kind = if start {
                    FileLoad::Start
                } else {
                    FileLoad::Explicit
                };
                return self.restore_player_file(
                    &json,
                    media,
                    game_id.as_deref(),
                    ports,
                    resume,
                    kind,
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
                let saved = self.manual_save_for_restore()?;
                let restore = self.prepare_player_restore(PlayerProgress::Manual(saved), &media)?;
                let keep_sources = restore.association.game_id == self.association.game_id;
                return Ok(self.install_player_restore(restore, ports, true, keep_sources));
            }
            HostCommand::Launch {
                mut setup,
                association,
                rom_name,
                mut disk_names,
                disk_files,
            } => {
                let display_names = disk_names.clone();
                let bindings = self.resolve_launch_media(
                    &mut setup,
                    &association,
                    &mut disk_names,
                    &disk_files,
                )?;
                for (drive, id) in association.mounted.iter().enumerate() {
                    if let Some(id) = id {
                        if setup.disks[drive].is_none() {
                            return Err(format!("ADF for DF{drive} ({id}) is unavailable"));
                        }
                    }
                }
                let mut replacement = setup.prepare_with_disk_names(&display_names)?;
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
                self.studio = None;
                self.run();
                self.association = association;
                self.manual_quicksave = None;
                self.new_generation();
                self.disks.read_only = [true; config::FLOPPY_DRIVE_COUNT];
                self.disks.managed = [true; config::FLOPPY_DRIVE_COUNT];
                self.start_disk_bindings(bindings);
            }
            HostCommand::MountDisk {
                drive,
                bytes,
                disk_id,
                name,
                file,
            } => self.mount_player_disk(drive, bytes, disk_id, name, file)?,
            HostCommand::SetDiskReadOnly { drive, read_only } => {
                self.set_disk_read_only(drive, read_only)?
            }
            HostCommand::RetryDiskWrite { drive } => self.retry_disk_write(drive)?,
            HostCommand::DiscardDiskWrite { drive } => self.discard_disk_write(drive)?,
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RelocateLibraryDisks {
                game_id,
                disk_files,
            } => {
                self.relocate_library_disks(&game_id, &disk_files)?;
            }
            HostCommand::ReconfigurePorts(ports) => {
                if self.machine.running {
                    return Err("Pause execution before changing the ports".into());
                }
                self.new_generation();
                launch::reconcile_ports(&mut self.machine, ports);
            }
            paused => {
                if self.machine.running {
                    return Err("Pause execution before inspecting or editing the machine".into());
                }
                return self.apply_studio(paused);
            }
        }
        Ok(HostValue::Done)
    }

    /// Runs due bounded work, preserving Playback's selected-image batch policy.
    pub fn advance(&mut self, now: f64, elapsed: impl Fn() -> f64) {
        self.service_disk_writes();
        if self.machine.running
            && !self.pending_image
            && !self.shutdown
            && !self.disks.waiting_for_write()
        {
            let previous_field = self.machine.denise.frame_builder.frame_number;
            let slice = match self.view {
                ViewMode::ScreenOnly => {
                    self.playback
                        .advance(now, &mut self.machine, elapsed, A500Machine::run_slice)
                }
                ViewMode::Developer => {
                    let studio = self.studio.get_or_insert_with(Box::default);
                    self.playback
                        .advance(now, &mut self.machine, elapsed, |machine, budget| {
                            studio.control(machine).run_playback_slice(budget)
                        })
                }
            };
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
                self.pending_image = true;
                self.present_image = true;
            }
            if self.playback.reset_seen {
                self.reset_drive_activity();
            }
            if self.machine.denise.frame_builder.frame_number != previous_field
                || !self.machine.running
            {
                self.collect_drive_activity();
            }
            self.collect_disk_writes();
            self.service_disk_writes();
            if self.playback.reset_seen {
                if self.pending_view.is_some() {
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

    /// Captures the finished raster before the next slice can draw over it.
    /// Only scheduled pictures and explicit stopped inspections reach the GUI.
    pub fn publish(&mut self, exchange: &VideoExchange) -> Result<bool, VideoExchangeError> {
        let complete = self.machine.denise.frame_cursor.field_finished;
        let frame = &mut self.machine.denise.frame_builder;
        let layout = (self.generation, frame.layout);
        if self.video_layout != layout {
            if !exchange.try_invalidate()? {
                return Ok(false);
            }
            self.video_layout = layout;
        }
        if self.pending_image {
            let finished = frame.completed_field.filter(|_| complete);
            let info = FrameInfo {
                width: frame.width as usize,
                height: frame.height as usize,
                row_stride: frame.row_stride(),
                field_number: frame.frame_number,
                publication: 0,
                cck: self.machine.cck,
                generation: self.generation,
                interlaced: finished.map_or(frame.interlaced, |field| field.interlaced),
                field_odd: finished.map_or(frame.field_odd, |field| field.odd),
                complete,
            };
            // Release the preceding picture before claiming either reusable slot.
            frame.resolve_pixels();
            if !exchange.try_stage(info, frame.layout, |spare, matches| {
                frame.exchange_buffer(spare, matches)
            })? {
                return Ok(false);
            }
            self.pending_image = false;
        }
        if self.present_image {
            let next = self.publication.wrapping_add(1);
            if let Some(published) = exchange.try_present(self.generation, frame.layout, next)? {
                self.present_image = false;
                if published {
                    self.publication = next;
                    self.revision = self.revision.wrapping_add(1);
                }
                return Ok(published);
            }
        }
        Ok(false)
    }

    pub fn next_delay(&self, now: f64) -> Option<Duration> {
        if self.pending_image || self.present_image {
            return Some(Duration::ZERO);
        }
        if !self.machine.running || self.shutdown || self.disks.waiting_for_write() {
            None
        } else {
            Some(
                self.playback
                    .worker_delay(now, self.machine.config.video_standard()),
            )
        }
    }
}
