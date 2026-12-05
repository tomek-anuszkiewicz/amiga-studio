//! Native owner execution, view handoffs and stopped-machine commands.

use super::MachineOwner;
use crate::host_commands::{
    EditRegister, HistoryCommand, HostCommand, HostRequest, HostValue, StudioCommand, StudioValue,
    ViewMode, MAX_INSPECTION_BYTES,
};
use crate::host_inspection::HostInspection;
use crate::host_video::InterlacedPair;
use debugger::studio::{Studio, StudioControl};
use debugger::DebuggerSession;
use machine_loop::A500Machine;

#[derive(Debug)]
pub(super) struct StudioOwner {
    debugger: Option<Box<Studio>>,
    pub(super) view: ViewMode,
    pub(super) view_epoch: u64,
    pending_view: Option<ViewMode>,
    #[cfg(feature = "fps-benchmark")]
    floppy_clock: std::time::Instant,
}

impl StudioOwner {
    fn new(view: ViewMode) -> Self {
        Self {
            debugger: None,
            view,
            view_epoch: 0,
            pending_view: None,
            #[cfg(feature = "fps-benchmark")]
            floppy_clock: std::time::Instant::now(),
        }
    }

    fn active(&self) -> bool {
        self.view == ViewMode::Developer
    }

    fn stepping(&self) -> bool {
        self.active() && self.debugger.as_deref().is_some_and(Studio::stepping)
    }
}

pub(super) struct ExplicitStep {
    cck: u64,
    disk_activity_generation: u64,
}

impl MachineOwner {
    pub fn new(machine: Box<A500Machine>, view: ViewMode) -> Self {
        Self::with_machine(machine, || StudioOwner::new(view))
    }

    pub(super) fn view_switch_pending(&self) -> bool {
        self.studio.pending_view.is_some()
    }

    pub(super) fn continuous_run(&self) -> bool {
        self.machine.running && !self.studio.stepping()
    }

    pub(super) fn start_execution(&mut self) {
        if self.studio.active() {
            self.studio_control().run();
        } else {
            self.machine.run();
        }
    }

    pub(super) fn request_execution_pause(&mut self) {
        if self.studio.active() {
            self.studio_control().request_pause();
        } else {
            self.machine.request_pause();
        }
    }

    pub(super) fn track_explicit_step(&self, command: &HostCommand) -> Option<ExplicitStep> {
        matches!(
            command,
            HostCommand::Studio(StudioCommand::StepInstruction | StudioCommand::StepCck)
        )
        .then(|| ExplicitStep {
            cck: self.machine.cck,
            disk_activity_generation: self.machine.disk_activity_generation,
        })
    }

    pub(super) fn finish_explicit_step(
        &mut self,
        step: Option<ExplicitStep>,
        succeeded: bool,
    ) -> bool {
        let Some(step) = step.filter(|_| succeeded) else {
            return false;
        };
        if self.machine.disk_activity_generation != step.disk_activity_generation {
            self.reset_drive_activity();
        }
        self.machine.cck != step.cck
    }

    pub(super) fn observes_stopped_machine(command: &HostCommand) -> bool {
        matches!(
            command,
            HostCommand::Studio(
                StudioCommand::Inspect | StudioCommand::ReadCpu | StudioCommand::ReadMemory { .. }
            )
        )
    }

    pub(super) fn clear_debugger(&mut self) {
        self.studio.debugger = None;
    }

    pub(in crate::host_owner) fn synchronize_restored_view(&mut self) {
        if self.studio.active() {
            self.studio_control().synchronize_inspection();
        }
    }

    #[cfg(feature = "fps-benchmark")]
    pub(super) fn floppy_observed_at(&self) -> Result<std::time::Duration, String> {
        Ok(self.studio.floppy_clock.elapsed())
    }

    fn studio_control(&mut self) -> StudioControl<'_> {
        self.studio
            .debugger
            .get_or_insert_with(Box::default)
            .control(&mut self.machine)
    }

    /// Adopt a configured headless fixture or inspector session without restoring its state.
    pub fn from_debugger(session: DebuggerSession, view: ViewMode) -> Self {
        let mut owner = Self::new(Box::new(session.machine), view);
        owner.sources = session.sources;
        owner.studio.debugger = Some(Box::new(session.studio));
        if view == ViewMode::ScreenOnly {
            owner.studio_control().detach();
        }
        owner.pending_image = !owner.machine.running;
        owner.present_image = owner.pending_image;
        owner
    }

    pub(super) fn advance_playback(&mut self, now: f64, elapsed: impl Fn() -> f64) -> bool {
        if !self.studio.active() {
            return self.advance_game(now, elapsed);
        }
        let studio = self.studio.debugger.get_or_insert_with(Box::default);
        self.playback
            .advance(now, &mut self.machine, elapsed, |machine, budget| {
                studio.control(machine).run_slice(budget)
            })
    }

    pub(super) fn reset_view_tracking(&mut self, cold: bool) {
        if let Some(studio) = &mut self.studio.debugger {
            studio.control(&mut self.machine).reset_tracking(cold);
        }
        self.complete_view_switch();
    }

    pub(super) fn check_view_request(&self, request: &HostRequest) -> Result<(), String> {
        if request.command.studio_only()
            && (!self.studio.active()
                || self.studio.pending_view.is_some()
                || request.view_epoch != self.studio.view_epoch)
        {
            return Err("Studio command belongs to an inactive view".into());
        }
        Ok(())
    }

    pub(super) fn switch_view(&mut self, view: ViewMode) -> Result<(), String> {
        if self.studio.pending_view.is_some() {
            return Err("A view switch is already waiting for the machine to pause".into());
        }
        if self.studio.view == view {
            return Ok(());
        }
        if self.machine.running {
            self.pause();
        } else {
            self.release_gameplay();
        }
        self.studio.pending_view = Some(view);
        if !self.machine.running {
            self.complete_view_switch();
        }
        Ok(())
    }

    pub(super) fn complete_view_switch(&mut self) {
        let Some(view) = self.studio.pending_view.take() else {
            return;
        };
        match view {
            ViewMode::Developer => {
                self.studio_control().synchronize_inspection();
                self.pending_image = true;
                self.present_image = true;
            }
            ViewMode::ScreenOnly => {
                if let Some(studio) = &mut self.studio.debugger {
                    studio.control(&mut self.machine).detach();
                }
            }
        }
        self.studio.view = view;
        self.studio.view_epoch = self.studio.view_epoch.wrapping_add(1);
    }

    pub(super) fn apply_paused_command(
        &mut self,
        command: StudioCommand,
    ) -> Result<HostValue, String> {
        if self.machine.running {
            return Err("Pause execution before inspecting or editing the machine".into());
        }
        match command {
            StudioCommand::Inspect => {
                let studio = self.studio.debugger.get_or_insert_with(Box::default);
                return Ok(HostValue::Studio(StudioValue::Inspection(Box::new(
                    HostInspection::capture(&self.machine, studio),
                ))));
            }
            StudioCommand::History(command) => {
                if !matches!(
                    command,
                    HistoryCommand::ToggleRecording | HistoryCommand::Capacity(_)
                ) {
                    self.pair = InterlacedPair::default();
                }
                match command {
                    HistoryCommand::Backward => self.studio_control().step_backward(),
                    HistoryCommand::Forward => self.studio_control().step_forward(),
                    HistoryCommand::BackwardField => self.studio_control().step_backward_frame(),
                    HistoryCommand::ForwardField => self.studio_control().step_forward_frame(),
                    HistoryCommand::Live => self.studio_control().jump_to_live_head(),
                    HistoryCommand::Index(index) => self.studio_control().scrub_to_frame(index),
                    HistoryCommand::Cck(cck) => self.studio_control().jump_to_cck(cck),
                    HistoryCommand::ToggleRecording => {
                        self.studio
                            .debugger
                            .get_or_insert_with(Box::default)
                            .temporal
                            .toggle_recording();
                    }
                    HistoryCommand::Capacity(capacity) => self
                        .studio
                        .debugger
                        .get_or_insert_with(Box::default)
                        .temporal
                        .set_capacity(capacity),
                }
            }
            StudioCommand::ClearTrace => self
                .studio
                .debugger
                .get_or_insert_with(Box::default)
                .debugger
                .trace
                .clear(),
            StudioCommand::SetBreakpoints(breakpoints) => {
                self.studio
                    .debugger
                    .get_or_insert_with(Box::default)
                    .debugger
                    .breakpoints = breakpoints
            }
            StudioCommand::SetMemoryBase(base) => {
                self.studio_control().capture_memory_snapshot(base)
            }
            StudioCommand::ToggleStatusFlag(mask) => {
                let state = &mut self.machine.cpu.state;
                state.set_sr(state.sr() ^ mask);
            }
            StudioCommand::StepInstruction => self.studio_control().step_instruction(),
            StudioCommand::StepCck => self.studio_control().step_cck(),
            StudioCommand::StepLine => {
                self.release_gameplay();
                self.studio_control().step_line();
                return Ok(HostValue::Done);
            }
            StudioCommand::StepField => {
                self.release_gameplay();
                self.studio_control().step_frame();
                return Ok(HostValue::Done);
            }
            StudioCommand::ReadCpu => {
                return Ok(HostValue::Studio(StudioValue::Cpu(Box::new(
                    self.machine.cpu.state.clone(),
                ))))
            }
            StudioCommand::ReadMemory { address, length } => {
                if length > MAX_INSPECTION_BYTES {
                    return Err("Memory inspection range is too large".into());
                }
                let bytes = (0..length)
                    .map(|offset| {
                        self.machine.physical_memory.read_byte_debug(
                            address.wrapping_add(offset as u32)
                                & physical_memory::MASK_PHYSICAL_ADDRESS,
                        )
                    })
                    .collect();
                return Ok(HostValue::Studio(StudioValue::Memory { address, bytes }));
            }
            StudioCommand::WriteMemory {
                address,
                bytes,
                restart_instruction,
            } => {
                for (offset, byte) in bytes.into_iter().enumerate() {
                    self.machine.physical_memory.write_byte_debug(
                        address.wrapping_add(offset as u32)
                            & physical_memory::MASK_PHYSICAL_ADDRESS,
                        byte,
                    );
                }
                if restart_instruction {
                    self.studio_control().invalidate_instruction_tracking();
                }
            }
            StudioCommand::SetRegister { register, value } => {
                let machine = &mut self.machine;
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
                        self.studio_control().invalidate_instruction_tracking();
                    }
                }
            }
        }
        self.pending_image = true;
        self.present_image = true;
        Ok(HostValue::Done)
    }
}
