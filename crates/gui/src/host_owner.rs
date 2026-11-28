//! Complete machine ownership and host pacing, without thread or browser handles.

use crate::host_commands::{
    HistoryCommand, HostCommand, HostObservation, HostReply, HostRequest, HostStatus, HostValue,
    InputObservation, RestoreMedia, MAX_INSPECTION_BYTES,
};
use crate::host_video::{FrameInfo, InterlacedPair, VideoExchange, VideoExchangeError};
use crate::layout::left_dock::registers::EditRegister;
use crate::playback::Playback;
use config::FLOPPY_DRIVE_COUNT;
use debugger::{A500State, DebuggerSession, MediaSources, SaveAssociation, SaveState, SavedDrive};

mod disks;
use disks::PlayerDisks;
use std::time::Duration;

#[derive(Debug)]
struct ManualQuickSave {
    progress: debugger::ManualProgress,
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
    session: Box<DebuggerSession>,
    playback: Playback,
    generation: u64,
    publication: u64,
    pending_image: bool,
    present_image: bool,
    pair: InterlacedPair,
    video_layout: (u64, u64),
    shutdown: bool,
    revision: u64,
    association: debugger::SaveAssociation,
    manual_quicksave: Option<ManualQuickSave>,
    disks: PlayerDisks,
}

impl MachineOwner {
    pub fn video_storage_len(&self) -> usize {
        self.session.machine.denise.frame_builder.storage_len()
    }

    pub fn new(mut session: Box<DebuggerSession>) -> Self {
        let generation = 1;
        let disks = PlayerDisks::new(&session);
        session.machine.floppy.enable_floppy_recording_observer();
        let inspect = !session.is_running;
        let video_layout = (generation, session.machine.denise.frame_builder.layout);
        Self {
            session,
            playback: Playback::default(),
            generation,
            publication: 0,
            pending_image: inspect,
            present_image: inspect,
            video_layout,
            pair: InterlacedPair::default(),
            shutdown: false,
            revision: 0,
            association: debugger::SaveAssociation::default(),
            manual_quicksave: None,
            disks,
        }
    }

    pub fn status(&self) -> HostStatus {
        HostStatus {
            revision: self.revision,
            generation: self.generation,
            cck: self.session.machine.cck,
            input_deliveries: self.playback.input_deliveries,
            last_input_cck: self.playback.last_input_cck,
            input_poll_seconds: f64::from(self.session.machine.agnus.field_ccks())
                / f64::from(
                    self.session
                        .machine
                        .config
                        .video_standard()
                        .color_clock_hz(),
                )
                / f64::from(crate::host_input::DELIVERIES_PER_FIELD),
            field_number: self.session.machine.denise.frame_builder.frame_number,
            publication: self.publication,
            running: self.session.is_running,
            continuous_run: self.session.continuous_run(),
            pause_pending: self.session.pause_pending(),
            speed: self.playback.speed(),
            fps: self.playback.fps(),
            battery: self.session.machine.rtc.battery_data(),
            rtc_time: self.session.machine.rtc.time(),
            shutdown: self.shutdown,
            halted: self.session.machine.cpu.state.is_halted(),
            stopped: self.session.machine.cpu.state.is_stopped(),
            ports: debugger::launch::port_kinds(&self.session),
            drive_reset_sequence: self.session.machine.disk_activity_generation,
            drives: std::array::from_fn(|index| {
                let drive = &self.session.machine.floppy.drives[index];
                crate::host_commands::DriveStatus {
                    connected: drive.connected,
                    inserted: drive.disk_inserted,
                    read_only: self.disks.read_only[index],
                    write_access: self.disks.write_access(index),
                    write_conflict: self.disks.write_conflict(index),
                    write_failed: self.disks.error(index).is_some(),
                    activity_sequence: self.session.machine.paula.disk_activity.sequences[index],
                    sustained_activity: drive.connected && drive.selected && drive.motor_on,
                }
            }),
            has_quicksave: self.manual_quicksave.is_some(),
        }
    }

    pub fn execute(&mut self, request: HostRequest) -> HostReply {
        let observing = matches!(&request.command, HostCommand::Observe(_));
        if !matches!(
            &request.command,
            HostCommand::SupplyUtc(_)
                | HostCommand::Inspect
                | HostCommand::ReadCpu
                | HostCommand::ReadMemory { .. }
                | HostCommand::SaveSnapshot
                | HostCommand::Observe(_)
        ) {
            self.revision = self.revision.wrapping_add(1);
        }
        let value = if request.generation != self.generation {
            Err("Command belongs to an obsolete runtime generation".into())
        } else if let HostCommand::Observe(observation) = request.command {
            self.observe(observation)
        } else {
            self.check_disk_barrier(&request.command)
                .and_then(|()| self.apply(request.command))
        };
        self.collect_disk_writes();
        self.service_disk_writes();
        if !observing && !self.session.is_running {
            self.playback.reset_timing();
        }
        HostReply {
            id: request.id,
            status: self.status(),
            value,
        }
    }

    fn observe(&self, observation: HostObservation) -> Result<HostValue, String> {
        let machine = &self.session.machine;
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
                let drive = machine
                    .floppy
                    .drives
                    .get(drive)
                    .ok_or_else(|| "Invalid floppy drive index".to_string())?;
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
        if self.session.is_running && !self.session.pause_pending() {
            if let crate::host_input::HostInputEvent::ReleaseMouse { port } = event {
                self.playback.input.pending.discard_mouse(port);
            }
            self.playback.collected_input.push(event);
        }
    }

    fn new_generation(&mut self) {
        self.playback.collected_input.clear();
        self.playback.input.release(&mut self.session);
        self.generation = self.generation.wrapping_add(1);
        self.pair = InterlacedPair::default();
        self.pending_image = !self.session.is_running;
        self.present_image = self.pending_image;
        self.playback.reset_timing();
    }

    fn finish_user_load(&mut self, ports: [debugger::launch::DeviceKind; 2]) {
        self.new_generation();
        debugger::launch::reconcile_ports(&mut self.session, ports);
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
                    let mut roms = candidates
                        .roms
                        .iter()
                        .chain(&self.session.file_sources().rom);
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
        ports: [debugger::launch::DeviceKind; 2],
        resume: bool,
        keep_sources: bool,
    ) -> HostValue {
        self.session
            .load_player_state(restore.state, restore.sources);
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
            self.session.toggle_run();
        }
        HostValue::PlayerRestored(self.association.clone())
    }

    fn restore_player_file(
        &mut self,
        json: &str,
        media: RestoreMedia,
        game_id: Option<&str>,
        ports: [debugger::launch::DeviceKind; 2],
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
            HostCommand::Run => {
                if !self.session.is_running {
                    self.session.toggle_run();
                }
            }
            HostCommand::Pause => {
                self.playback.collected_input.clear();
                self.playback.input.release(&mut self.session);
                let running = self.session.is_running;
                self.session.request_pause();
                if running && !self.session.is_running {
                    self.pending_image = true;
                    self.present_image = true;
                }
            }
            HostCommand::Slower => self.playback.slower(),
            HostCommand::Faster => self.playback.faster(),
            HostCommand::SetDebuggerEnabled(enabled) => self.session.set_debugger_enabled(enabled),
            HostCommand::Reset => {
                self.session.reset();
                self.new_generation();
            }
            HostCommand::ResetWarm => {
                self.session.reset_warm();
                self.new_generation();
            }
            HostCommand::ResetPlayer(startup) => {
                if let Some(startup) = startup {
                    self.restore_startup_disks(startup)?;
                }
                self.session.reset();
                self.new_generation();
                self.session.toggle_run();
                return Ok(HostValue::PlayerReset(self.association.mounted.clone()));
            }
            HostCommand::SupplyUtc(utc) => self.session.machine.rtc.supply_host_utc(utc),
            HostCommand::LoadRtcBattery(battery) => self.session.machine.rtc.load_battery(battery),
            HostCommand::Shutdown => {
                self.session.is_running = false;
                self.shutdown = true;
            }
            HostCommand::SaveSnapshot => {
                let mut saved = debugger::SaveState::capture(
                    &self.session.machine,
                    self.session.file_sources(),
                )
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
                    progress: self
                        .session
                        .capture_manual_progress()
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
                replacement.name_file_sources(rom_name, disk_names);
                replacement
                    .machine
                    .floppy
                    .reuse_floppy_recording_observer(&mut self.session.machine.floppy);
                replacement
                    .machine
                    .rtc
                    .supply_host_utc(crate::host_clock::utc_now());
                replacement
                    .machine
                    .rtc
                    .load_battery(self.session.machine.rtc.battery_data());
                replacement.set_debugger_enabled(false);
                replacement.toggle_run();
                self.session = replacement;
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
            paused => {
                if self.session.is_running {
                    return Err("Pause execution before inspecting or editing the machine".into());
                }
                return self.apply_paused(paused);
            }
        }
        Ok(HostValue::Done)
    }

    fn apply_paused(&mut self, command: HostCommand) -> Result<HostValue, String> {
        match command {
            HostCommand::ReconfigurePorts(ports) => {
                self.new_generation();
                debugger::launch::reconcile_ports(&mut self.session, ports);
            }
            HostCommand::Inspect => {
                return Ok(HostValue::Inspection(Box::new(
                    crate::host_inspection::HostInspection::capture(&self.session),
                )));
            }
            HostCommand::History(command) => {
                if !matches!(
                    command,
                    HistoryCommand::ToggleRecording | HistoryCommand::Capacity(_)
                ) {
                    self.pair = InterlacedPair::default();
                }
                match command {
                    HistoryCommand::Backward => self.session.step_backward(),
                    HistoryCommand::Forward => self.session.step_forward(),
                    HistoryCommand::BackwardField => self.session.step_backward_frame(),
                    HistoryCommand::ForwardField => self.session.step_forward_frame(),
                    HistoryCommand::Live => self.session.jump_to_live_head(),
                    HistoryCommand::Index(index) => self.session.scrub_to_frame(index),
                    HistoryCommand::Cck(cck) => self.session.jump_to_cck(cck),
                    HistoryCommand::ToggleRecording => {
                        self.session.temporal.toggle_recording();
                    }
                    HistoryCommand::Capacity(capacity) => {
                        self.session.temporal.set_capacity(capacity)
                    }
                }
            }
            HostCommand::ClearTrace => self.session.debugger.trace.clear(),
            HostCommand::SetBreakpoints(breakpoints) => {
                self.session.debugger.breakpoints = breakpoints
            }
            HostCommand::SetMemoryBase(base) => self.session.capture_memory_snapshot(base),
            HostCommand::ToggleStatusFlag(mask) => {
                let state = &mut self.session.machine.cpu.state;
                state.set_sr(state.sr() ^ mask);
            }
            HostCommand::StepInstruction => self.session.step_instruction(),
            HostCommand::StepCck => self.session.step_cck(),
            HostCommand::StepField => {
                self.session.step_frame();
                return Ok(HostValue::Done);
            }
            HostCommand::ReadCpu => {
                return Ok(HostValue::Cpu(Box::new(
                    self.session.machine.cpu.state.clone(),
                )))
            }
            HostCommand::ReadMemory { address, length } => {
                if length > MAX_INSPECTION_BYTES {
                    return Err("Memory inspection range is too large".into());
                }
                let bytes = (0..length)
                    .map(|offset| {
                        self.session.machine.physical_memory.read_byte_debug(
                            address.wrapping_add(offset as u32)
                                & physical_memory::MASK_PHYSICAL_ADDRESS,
                        )
                    })
                    .collect();
                return Ok(HostValue::Memory { address, bytes });
            }
            HostCommand::WriteMemory {
                address,
                bytes,
                restart_instruction,
            } => {
                for (offset, byte) in bytes.into_iter().enumerate() {
                    self.session.machine.physical_memory.write_byte_debug(
                        address.wrapping_add(offset as u32)
                            & physical_memory::MASK_PHYSICAL_ADDRESS,
                        byte,
                    );
                }
                if restart_instruction {
                    self.session.invalidate_instruction_tracking();
                }
            }
            HostCommand::SetRegister { register, value } => {
                let machine = &mut self.session.machine;
                match register {
                    EditRegister::D(index) | EditRegister::A(index)
                        if index >= cpu::state::REGISTER_COUNT =>
                    {
                        return Err("Invalid CPU register index".into());
                    }
                    EditRegister::D(index) => machine.cpu.state.set_d_long(index, value),
                    EditRegister::A(index) => machine.cpu.state.set_a_long(index, value),
                    EditRegister::SR => machine.cpu.state.set_sr(value as u16),
                    EditRegister::USP => machine.cpu.state.set_usp(value),
                    EditRegister::SSP => machine.cpu.state.set_ssp(value),
                    EditRegister::PC => {
                        machine.cpu.set_pc_and_prime_prefetch(
                            value & physical_memory::MASK_PHYSICAL_ADDRESS,
                            &mut machine.physical_memory,
                        );
                        self.session.invalidate_instruction_tracking();
                    }
                }
            }
            _ => return Err("Invalid paused machine command".into()),
        }
        self.pending_image = true;
        self.present_image = true;
        Ok(HostValue::Done)
    }

    /// Runs due bounded work, preserving Playback's selected-image batch policy.
    pub fn advance(&mut self, now: f64, elapsed: impl Fn() -> f64) {
        self.service_disk_writes();
        if self.session.is_running
            && !self.pending_image
            && !self.shutdown
            && !self.disks.waiting_for_write()
        {
            let previous_field = self.session.machine.denise.frame_builder.frame_number;
            self.present_image |= self.playback.advance(now, &mut self.session, elapsed);
            let frame = &self.session.machine.denise.frame_builder;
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
            if !self.session.is_running {
                self.pending_image = true;
                self.present_image = true;
            }
            self.collect_disk_writes();
            self.service_disk_writes();
            if self.playback.reset_seen {
                self.new_generation();
            }
            if !self.session.is_running {
                self.playback.collected_input.clear();
                self.playback.input.release(&mut self.session);
            }
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Captures the finished raster before the next slice can draw over it.
    /// Only scheduled pictures and explicit stopped inspections reach the GUI.
    pub fn publish(&mut self, exchange: &VideoExchange) -> Result<bool, VideoExchangeError> {
        let complete = self.session.at_frame_boundary();
        let frame = &mut self.session.machine.denise.frame_builder;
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
                cck: self.session.machine.cck,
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
        if !self.session.is_running || self.shutdown || self.disks.waiting_for_write() {
            None
        } else {
            Some(
                self.playback
                    .worker_delay(now, self.session.machine.config.video_standard()),
            )
        }
    }
}
