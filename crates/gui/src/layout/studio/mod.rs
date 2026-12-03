//! Developer Studio session presentation and inspection layout.

mod address_scrollbar;
mod appearance;
mod dialogs;
pub mod left_dock;
pub mod right_dock;
mod screen;
mod toolbar;
pub mod trace_log;
pub mod workspace;

pub use appearance::{apply as apply_theme, tokens};
pub use screen::StudioTexture;

use self::left_dock::engine_status::render_engine_status;
use self::left_dock::microcode::render_microcode;
use self::left_dock::registers::render_registers;
use self::right_dock::breakpoints_panel::render_breakpoints_panel;
use self::right_dock::memory_hex::render_memory_hex;
use self::right_dock::memory_search::render_memory_search;
use self::screen::render_screen;
use self::trace_log::render_trace_log;
use self::workspace::disassembly::render_disassembly;
use self::workspace::split_pane;
use self::workspace::temporal_bar::render_temporal_bar;
use crate::app::{EmulatorApp, LayoutTier};
use crate::host_commands::HostCommand;
use crate::host_inspection::{HistoryInspection, HostInspection};
use crate::inspection::Inspection;
use crate::layout::help::{Guide, Placement};
use crate::theme::ColorTokens;
use egui::{Align, Layout, Rect, Ui, UiBuilder};

const SIDE_HELP_MIN_WINDOW_WIDTH: f32 = 1700.0;
const MIN_WORKSPACE_WIDTH: f32 = 220.0;
const MAX_LEFT_DOCK_WIDTH: f32 = 480.0;
const MAX_RIGHT_DOCK_WIDTH: f32 = 680.0;

fn pane_ui(ui: &mut Ui, bounds: Rect, align: Align) -> Ui {
    let mut pane = ui.new_child(
        UiBuilder::new()
            .max_rect(bounds)
            .layout(Layout::top_down(align)),
    );
    pane.shrink_clip_rect(bounds);
    pane
}

fn dock_bounds(ui: &mut Ui) -> Rect {
    let bounds = ui.available_rect_before_wrap();
    // Panel saves the width measured from its contents. Reserve the selected
    // width and let each child lay out its contents within the resulting clip.
    ui.set_min_width(bounds.width());
    bounds
}

impl EmulatorApp {
    pub(crate) fn update_studio(&mut self, ui: &mut egui::Ui, first_pass: bool) -> bool {
        let ctx = ui.ctx().clone();
        dialogs::limit_error_focus(self, &ctx);
        #[cfg(not(target_arch = "wasm32"))]
        dialogs::render_undo(self, ui);

        self.inspection.get_or_insert_with(Box::default);
        self.help.retain_for(Some(Guide::Studio));
        let finish_register_edit = toolbar::render_toolbar(self, ui);
        let placement = if ui.available_width() >= SIDE_HELP_MIN_WINDOW_WIDTH {
            Placement::Side
        } else {
            Placement::Below
        };
        self.help.show(ui, placement, |_| {});
        if first_pass {
            self.handle_keyboard_input(&ctx);
        }
        let capture_requested = self.present_studio(ui, finish_register_edit);
        if finish_register_edit {
            // The Game View click commits the register edit before the owner leaves Studio.
            self.host.flush();
            self.set_view_mode(crate::ViewMode::ScreenOnly);
        }
        let capture_requested = capture_requested && self.host.studio_active(self.view_mode);
        self.poll_window_actions(&ctx, first_pass);
        #[cfg(not(target_arch = "wasm32"))]
        dialogs::render_native_dialogs(self, &ctx);
        dialogs::render_error(self, &ctx);
        capture_requested
    }

    fn present_studio(&mut self, ui: &mut egui::Ui, finish_register_edit: bool) -> bool {
        let ctx = ui.ctx().clone();
        self.studio_texture
            .set_scale(self.studio_appearance.screen_scale);
        if let Some(frame) = self
            .latest_video
            .as_ref()
            .filter(|frame| frame.matches(self.host.status))
        {
            self.studio_texture.present(&ctx, frame);
            self.host.presented = Some(frame.info);
        }
        ui.push_id("studio_workspace", |ui| {
            self.render_studio_docks(ui, finish_register_edit)
        })
        .inner
    }

    fn render_studio_docks(&mut self, ui: &mut egui::Ui, finish_register_edit: bool) -> bool {
        let Some(mut inspection) = self.inspection.take() else {
            return false;
        };
        let switching_view = self.host.switch_pending();
        let controls_blocked = self.host.status.running || switching_view;
        inspection.frozen = (switching_view
            || self.host.continuous_requested()
            || (self.host.inspector_revision.is_none() && self.host.data.is_some()))
            && (inspection.ready || self.host.status.pause_pending);
        let mut capture_requested = false;
        let Some(mut data) = self.host.data.take() else {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.label("Preparing debugger inspection...");
            });
            self.inspection = Some(inspection);
            return false;
        };
        let original_breakpoints = data.debugger.breakpoints.clone();
        if !inspection.frozen {
            inspection.refresh_status(&data);
            inspection.engine.refresh(&data);
            if self.show_microcode {
                inspection
                    .microcode
                    .refresh(&data.cpu, data.memory.chip_ram_blocked);
            }
        }
        let tokens = tokens(self.studio_appearance.theme);

        let available_width = ui.available_width();
        let layout_tier = LayoutTier::from_width(available_width);

        let left_default = match layout_tier {
            LayoutTier::FullHdWide | LayoutTier::StandardDesktop => MAX_LEFT_DOCK_WIDTH,
            LayoutTier::Compact => 290.0,
        };
        let left_min = if layout_tier == LayoutTier::Compact {
            260.0
        } else {
            280.0
        };
        let right_default = match layout_tier {
            LayoutTier::FullHdWide => 540.0,
            LayoutTier::StandardDesktop => 480.0,
            LayoutTier::Compact => 350.0,
        };
        let right_min = if layout_tier == LayoutTier::Compact {
            330.0
        } else {
            360.0
        };
        // Share the room beside the workspace between the docks so either can
        // be dragged to its limit without squeezing out the other panes.
        let dock_width = available_width - MIN_WORKSPACE_WIDTH.min(available_width * 0.3);
        let minimum_scale = (dock_width / (left_min + right_min)).min(1.0);
        let left_min = left_min * minimum_scale;
        let right_min = right_min * minimum_scale;
        let left_growth = MAX_LEFT_DOCK_WIDTH - left_min;
        let right_growth = MAX_RIGHT_DOCK_WIDTH - right_min;
        let growth_scale =
            ((dock_width - left_min - right_min) / (left_growth + right_growth)).clamp(0.0, 1.0);
        let left_max = left_min + left_growth * growth_scale;
        let right_max = right_min + right_growth * growth_scale;

        // Column 1: Left Dock (Execution, CPU Registers, Engine Status & Microcode)
        egui::Panel::left("left_dock")
            .resizable(true)
            .default_size(left_default)
            .size_range(left_min..=left_max)
            .frame(
                egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin {
                    left: 8,
                    right: 4,
                    top: 6,
                    bottom: 6,
                }),
            )
            .show(ui, |ui| {
                let bounds = dock_bounds(ui);
                let mut pane = pane_ui(ui, bounds, Align::Min);
                egui::ScrollArea::both()
                    .id_salt("left_dock_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(&mut pane, |ui| {
                        if controls_blocked {
                            ui.disable();
                        }
                        render_registers(
                            ui,
                            &mut inspection.registers,
                            !inspection.frozen,
                            !self.host.status.running && self.host.can_edit(),
                            &tokens,
                            &data.cpu,
                            &mut self.host.commands,
                            data.previous_cpu.as_ref(),
                            &mut self.active_reg_edit,
                            finish_register_edit,
                        );
                        ui.add_space(3.0);
                        render_engine_status(ui, &tokens, &inspection.engine);
                        if self.show_microcode {
                            ui.add_space(3.0);
                            render_microcode(ui, &inspection.microcode);
                        }
                    });
            });

        // Column 3: Right Dock (Memory Hex + Tools)
        egui::Panel::right("right_dock")
            .resizable(true)
            .default_size(right_default)
            .size_range(right_min..=right_max)
            .frame(
                egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin {
                    left: 4,
                    right: 8,
                    top: 6,
                    bottom: 6,
                }),
            )
            .show(ui, |ui| {
                let bounds = dock_bounds(ui);
                if controls_blocked {
                    ui.disable();
                }
                // The tools can scroll, so limit their height to leave room for the memory editor.
                let tools_height = self
                    .right_dock_bottom_height
                    .clamp(50.0, 420.0)
                    .min(bounds.height() * 0.5);
                let tools_top = bounds.bottom() - tools_height;
                let mut tools_bounds = bounds;
                tools_bounds.min.y = tools_top;
                let mut tools = pane_ui(ui, tools_bounds, Align::Min);
                egui::ScrollArea::both()
                    .id_salt("right_dock_tools_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(&mut tools, |ui| {
                        let tools_resp = ui.vertical(|ui| {
                            render_memory_search(
                                ui,
                                &data.memory,
                                &mut self.hex_base_addr,
                                &mut self.memory_search_state,
                            );
                            ui.add_space(6.0);
                            render_breakpoints_panel(
                                &mut data.debugger.breakpoints,
                                &mut inspection.breakpoints,
                                !inspection.frozen,
                                &mut self.breakpoint_form,
                                ui,
                            );
                            if layout_tier != LayoutTier::FullHdWide {
                                ui.add_space(6.0);
                                render_trace_log(self, &mut inspection, ui, &data);
                            }
                        });
                        let measured_h = tools_resp.response.rect.height();
                        if measured_h > 30.0 {
                            self.right_dock_bottom_height = measured_h + 8.0;
                            let tools_h_id = egui::Id::unique("right_dock_tools_measured_h");
                            ui.data_mut(|d| {
                                d.insert_temp(tools_h_id, self.right_dock_bottom_height)
                            });
                        }
                    });

                let mut memory_bounds = bounds;
                memory_bounds.max.y = (tools_top - 4.0).max(bounds.top());
                let mut memory = pane_ui(ui, memory_bounds, Align::Min);
                render_memory_hex(
                    &mut memory,
                    &mut inspection.memory,
                    !inspection.frozen,
                    !self.host.status.running && self.host.can_edit(),
                    &data.memory,
                    &mut self.host.commands,
                    &mut data.debugger.breakpoints,
                    &mut self.hex_base_addr,
                    &mut self.memory_selected_addr,
                    &mut self.hex_edit_buffer,
                    if !inspection.frozen && data.previous_cpu.is_some() {
                        Some((&data.previous_bytes, data.previous_base))
                    } else {
                        None
                    },
                    &tokens,
                );
            });

        // Column 2: Central Viewport
        egui::CentralPanel::default()
            .frame(
                egui::Frame::central_panel(ui.style()).inner_margin(egui::Margin {
                    left: 4,
                    right: 4,
                    top: 6,
                    bottom: 6,
                }),
            )
            .show(ui, |ui| {
                let bounds = ui.available_rect_before_wrap();
                ui.expand_to_include_rect(bounds);
                match layout_tier {
                    LayoutTier::FullHdWide => {
                        let (code_bounds, monitor_bounds) = split_pane(
                            ui,
                            bounds,
                            "disassembly_splitter",
                            0,
                            &mut self.disasm_pane_width,
                            egui::Rangef::new(280.0, (bounds.width() - 380.0).max(280.0)),
                            &tokens,
                        );
                        self.render_studio_code(
                            ui,
                            code_bounds,
                            &mut inspection,
                            &mut data,
                            &tokens,
                        );

                        let (screen_bounds, mut trace_bounds) = split_pane(
                            ui,
                            monitor_bounds,
                            "monitor_splitter",
                            1,
                            &mut self.crt_pane_height,
                            egui::Rangef::new(200.0, (monitor_bounds.height() - 100.0).max(220.0)),
                            &tokens,
                        );
                        capture_requested |= self.render_studio_monitor(
                            ui,
                            screen_bounds,
                            &mut inspection,
                            &data.temporal,
                        );

                        trace_bounds.min.y = (trace_bounds.top() + 2.0).min(trace_bounds.bottom());
                        let mut trace = pane_ui(ui, trace_bounds, Align::Min);
                        render_trace_log(self, &mut inspection, &mut trace, &data);
                    }
                    LayoutTier::StandardDesktop | LayoutTier::Compact => {
                        // Keep the disassembly controls and rows on screen even
                        // when the monitor takes its maximum available height.
                        let disassembly_reserve = (bounds.height() * 0.35).min(180.0);
                        let (screen_bounds, code_bounds) = split_pane(
                            ui,
                            bounds,
                            "monitor_splitter",
                            1,
                            &mut self.crt_pane_height,
                            egui::Rangef::new(200.0, bounds.height() - disassembly_reserve),
                            &tokens,
                        );
                        capture_requested |= self.render_studio_monitor(
                            ui,
                            screen_bounds,
                            &mut inspection,
                            &data.temporal,
                        );
                        self.render_studio_code(
                            ui,
                            code_bounds,
                            &mut inspection,
                            &mut data,
                            &tokens,
                        );
                    }
                }
            });
        if data.debugger.breakpoints != original_breakpoints {
            self.host.queue(HostCommand::SetBreakpoints(
                data.debugger.breakpoints.clone(),
            ));
        }
        if !self.host.status.running
            && self.host.can_edit()
            && data.previous_base != self.hex_base_addr
        {
            self.host
                .queue(HostCommand::SetMemoryBase(self.hex_base_addr));
        }
        self.host.data = Some(data);

        if !inspection.frozen {
            inspection.ready = true;
        }
        self.inspection = Some(inspection);
        capture_requested
    }

    fn render_studio_monitor(
        &mut self,
        ui: &mut Ui,
        bounds: Rect,
        inspection: &mut Inspection,
        history: &HistoryInspection,
    ) -> bool {
        let mut screen = pane_ui(ui, bounds, Align::Center);
        let row_height = screen.spacing().interact_size.y + screen.spacing().item_spacing.y;
        let image_height = (bounds.height() - 5.0 * row_height).max(0.0);
        let capture_requested = screen
            .allocate_ui_with_layout(
                egui::vec2(bounds.width(), image_height),
                Layout::top_down(Align::Center),
                |ui| {
                    render_screen(
                        ui,
                        self.studio_texture.image(),
                        self.studio_appearance.screen_scale,
                    )
                },
            )
            .inner;
        screen.separator();
        egui::ScrollArea::vertical()
            .id_salt("history_controls_scroll")
            .auto_shrink([false, false])
            .show(&mut screen, |ui| {
                render_temporal_bar(self, inspection, ui, history);
            });
        capture_requested
    }

    fn render_studio_code(
        &mut self,
        ui: &mut Ui,
        bounds: Rect,
        inspection: &mut Inspection,
        data: &mut HostInspection,
        tokens: &ColorTokens,
    ) {
        let mut code = pane_ui(ui, bounds, Align::Min);
        render_disassembly(
            &mut code,
            &mut inspection.disassembly,
            !inspection.frozen,
            !self.host.status.running && self.host.can_edit(),
            &data.cpu,
            &data.memory,
            &mut data.debugger,
            &data.temporal,
            &mut self.host.commands,
            &mut self.goto_addr_str,
            &mut self.disassembly_view_addr,
            &mut self.disassembly_selected_addr,
            &mut self.active_disasm_edit,
            tokens,
        );
    }
}
