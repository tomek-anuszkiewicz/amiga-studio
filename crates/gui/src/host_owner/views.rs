//! Ordered view handoffs and commands that inspect or change a stopped Studio machine.

use super::MachineOwner;
use crate::host_commands::{
    HistoryCommand, HostCommand, HostValue, ViewMode, MAX_INSPECTION_BYTES,
};
use crate::host_inspection::HostInspection;
use crate::host_video::InterlacedPair;
use crate::layout::left_dock::registers::EditRegister;
use debugger::studio::StudioControl;

impl MachineOwner {
    pub(super) fn studio_control(&mut self) -> StudioControl<'_> {
        self.studio
            .get_or_insert_with(Box::default)
            .control(&mut self.machine, &mut self.execution)
    }

    pub(super) fn run(&mut self) {
        if !self.execution.running {
            self.machine.discard_audio_samples();
            if self.view == ViewMode::Developer {
                self.studio_control().run();
            } else {
                self.execution.run();
            }
        }
    }

    pub(super) fn pause(&mut self) {
        self.release_gameplay();
        let running = self.execution.running;
        if self.view == ViewMode::Developer {
            self.studio_control().request_pause();
        } else {
            self.execution.request_pause(&self.machine);
        }
        if running && !self.execution.running {
            self.pending_image = true;
            self.present_image = true;
        }
    }

    pub(super) fn switch_view(&mut self, view: ViewMode) -> Result<(), String> {
        if self.switch_pending {
            return Err("A view switch is already waiting for the current field".into());
        }
        if self.view == view {
            return Ok(());
        }
        self.release_gameplay();
        match view {
            ViewMode::Developer => {
                self.execution.request_pause(&self.machine);
                self.switch_pending = self.execution.running;
                if !self.switch_pending {
                    self.attach_studio();
                }
            }
            ViewMode::ScreenOnly => {
                let was_running = self.execution.running;
                if let Some(studio) = &mut self.studio {
                    studio
                        .control(&mut self.machine, &mut self.execution)
                        .detach();
                }
                if self.execution.running && !self.execution.pause_at_field {
                    self.machine.discard_audio_samples();
                } else if was_running && !self.execution.running {
                    // Detaching can cancel a bounded step between video publications.
                    self.pending_image = true;
                    self.present_image = true;
                }
                self.view = view;
                self.view_epoch = self.view_epoch.wrapping_add(1);
            }
        }
        Ok(())
    }

    pub(super) fn attach_studio(&mut self) {
        self.view = ViewMode::Developer;
        self.view_epoch = self.view_epoch.wrapping_add(1);
        self.switch_pending = false;
        self.studio_control().synchronize_inspection();
        self.pending_image = true;
        self.present_image = true;
    }

    pub(super) fn apply_studio(&mut self, command: HostCommand) -> Result<HostValue, String> {
        match command {
            HostCommand::Inspect => {
                let studio = self.studio.get_or_insert_with(Box::default);
                return Ok(HostValue::Inspection(Box::new(HostInspection::capture(
                    &self.machine,
                    studio,
                ))));
            }
            HostCommand::History(command) => {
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
                            .get_or_insert_with(Box::default)
                            .temporal
                            .toggle_recording();
                    }
                    HistoryCommand::Capacity(capacity) => self
                        .studio
                        .get_or_insert_with(Box::default)
                        .temporal
                        .set_capacity(capacity),
                }
            }
            HostCommand::ClearTrace => self
                .studio
                .get_or_insert_with(Box::default)
                .debugger
                .trace
                .clear(),
            HostCommand::SetBreakpoints(breakpoints) => {
                self.studio
                    .get_or_insert_with(Box::default)
                    .debugger
                    .breakpoints = breakpoints
            }
            HostCommand::SetMemoryBase(base) => self.studio_control().capture_memory_snapshot(base),
            HostCommand::ToggleStatusFlag(mask) => {
                let state = &mut self.machine.cpu.state;
                state.set_sr(state.sr() ^ mask);
            }
            HostCommand::StepInstruction => self.studio_control().step_instruction(),
            HostCommand::StepCck => self.studio_control().step_cck(),
            HostCommand::StepLine => {
                self.release_gameplay();
                self.studio_control().step_line();
                return Ok(HostValue::Done);
            }
            HostCommand::StepField => {
                self.release_gameplay();
                self.studio_control().step_frame();
                return Ok(HostValue::Done);
            }
            HostCommand::ReadCpu => {
                return Ok(HostValue::Cpu(Box::new(self.machine.cpu.state.clone())))
            }
            HostCommand::ReadMemory { address, length } => {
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
                return Ok(HostValue::Memory { address, bytes });
            }
            HostCommand::WriteMemory {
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
            HostCommand::SetRegister { register, value } => {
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
            _ => return Err("Invalid paused machine command".into()),
        }
        self.pending_image = true;
        self.present_image = true;
        Ok(HostValue::Done)
    }
}
