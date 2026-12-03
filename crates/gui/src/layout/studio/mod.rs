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
use self::workspace::temporal_bar::render_temporal_bar;
use crate::app::{EmulatorApp, LayoutTier};
use crate::host_commands::HostCommand;
use crate::layout::help::{Guide, Placement};

const SIDE_HELP_MIN_WINDOW_WIDTH: f32 = 1700.0;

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
        let capture_requested = self.present_studio(ui);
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

    fn present_studio(&mut self, ui: &mut egui::Ui) -> bool {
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
        ui.push_id("studio_workspace", |ui| self.render_studio_docks(ui))
            .inner
    }

    fn render_studio_docks(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(mut inspection) = self.inspection.take() else {
            return false;
        };
        let ctx = ui.ctx().clone();
        let switching_view = self.host.switch_pending();
        let controls_blocked = self.host.status.running || switching_view;
        inspection.frozen = (switching_view
            || self.host.continuous_requested()
            || (self.host.inspector_revision.is_none() && self.host.data.is_some()))
            && (inspection.ready || self.host.status.pause_pending);
        let screen_texture = self.studio_texture.image();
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

        let layout_tier = LayoutTier::from_width(ui.available_width());

        let left_default = match layout_tier {
            LayoutTier::FullHdWide => 360.0,
            LayoutTier::StandardDesktop => 340.0,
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

        // Column 1: Left Dock (Execution, CPU Registers, Engine Status & Microcode)
        egui::Panel::left("left_dock")
            .resizable(true)
            .default_size(left_default)
            .size_range(left_min..=480.0)
            .frame(
                egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin {
                    left: 8,
                    right: 4,
                    top: 6,
                    bottom: 6,
                }),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("left_dock_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(ui, |ui| {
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
            .size_range(right_min..=680.0)
            .frame(
                egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin {
                    left: 4,
                    right: 8,
                    top: 6,
                    bottom: 6,
                }),
            )
            .show(ui, |ui| {
                if controls_blocked {
                    ui.disable();
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    // 1. Bottom Zone: Tool Panels docked to bottom (rendered first in bottom_up)
                    let bottom_h = self.right_dock_bottom_height.clamp(50.0, 420.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), bottom_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("right_dock_tools_scroll")
                                .auto_shrink([false, false])
                                .scroll_bar_visibility(
                                    egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                                )
                                .show(ui, |ui| {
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
                                        let tools_h_id =
                                            egui::Id::unique("right_dock_tools_measured_h");
                                        ui.data_mut(|d| {
                                            d.insert_temp(tools_h_id, self.right_dock_bottom_height)
                                        });
                                    }
                                });
                        },
                    );

                    ui.add_space(4.0);

                    // 2. Top Zone: Memory Hex Editor (takes all remaining vertical space)
                    let remaining_h = ui.available_height();
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), remaining_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            render_memory_hex(
                                ui,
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
                        },
                    );
                });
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
                match layout_tier {
                    LayoutTier::FullHdWide => {
                        // 4-Pane Studio Workbench Layout (Split Central Area)
                        let total_w = ui.available_width();
                        let total_h = ui.available_height();
                        let min_disasm_w = 280.0_f32;
                        let max_disasm_w = (total_w - 380.0).max(min_disasm_w);
                        let disasm_w = self.disasm_pane_width.clamp(min_disasm_w, max_disasm_w);

                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            // Sub-column 0: Dedicated Full-height Disassembly Stream
                            ui.allocate_ui_with_layout(
                                egui::vec2(disasm_w, total_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    render_disassembly(
                                        ui,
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
                                        &tokens,
                                    );
                                },
                            );

                            // Draggable Vertical Splitter between Disassembly and CRT/Trace
                            let splitter_resp = ui.allocate_response(
                                egui::vec2(6.0, total_h),
                                egui::Sense::click_and_drag(),
                            );
                            let splitter_hovered =
                                splitter_resp.hovered() || splitter_resp.dragged();
                            let splitter_color = if splitter_hovered {
                                tokens.border_active
                            } else {
                                tokens.border_subtle
                            };
                            ui.painter().vline(
                                splitter_resp.rect.center().x,
                                ui.max_rect().y_range(),
                                egui::Stroke::new(
                                    if splitter_hovered { 2.0_f32 } else { 1.0_f32 },
                                    splitter_color,
                                ),
                            );
                            if splitter_resp.hovered() || splitter_resp.dragged() {
                                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            }
                            if splitter_resp.dragged() {
                                self.disasm_pane_width = (self.disasm_pane_width
                                    + splitter_resp.drag_delta().x)
                                    .clamp(min_disasm_w, max_disasm_w);
                            }

                            // Sub-column 1: Amiga Screen + Temporal Bar (top) + Trace Log (bottom)
                            let remaining_w = ui.available_width();
                            ui.allocate_ui_with_layout(
                                egui::vec2(remaining_w, total_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    let total_col_h = ui.available_height();
                                    let top_h = self
                                        .crt_pane_height
                                        .clamp(200.0, (total_col_h - 100.0).max(220.0));

                                    ui.allocate_ui_with_layout(
                                        egui::vec2(ui.available_width(), top_h),
                                        egui::Layout::top_down(egui::Align::Center),
                                        |ui| {
                                            let avail_w = ui.available_width();
                                            let avail_h = (ui.available_height() - 48.0).max(120.0);
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(avail_w, avail_h),
                                                egui::Layout::top_down(egui::Align::Center),
                                                |ui| {
                                                    capture_requested |= render_screen(
                                                        ui,
                                                        screen_texture,
                                                        self.studio_appearance.screen_scale,
                                                    );
                                                },
                                            );

                                            ui.separator();
                                            render_temporal_bar(
                                                self,
                                                &mut inspection,
                                                ui,
                                                &data.temporal,
                                            );
                                        },
                                    );

                                    // Draggable Splitter between CRT Screen/Temporal Bar and Trace Log
                                    let crt_splitter = ui.allocate_response(
                                        egui::vec2(ui.available_width(), 6.0),
                                        egui::Sense::click_and_drag(),
                                    );
                                    let crt_hovered =
                                        crt_splitter.hovered() || crt_splitter.dragged();
                                    let crt_split_color = if crt_hovered {
                                        tokens.border_active
                                    } else {
                                        tokens.border_subtle
                                    };
                                    ui.painter().hline(
                                        crt_splitter.rect.x_range(),
                                        crt_splitter.rect.center().y,
                                        egui::Stroke::new(
                                            if crt_hovered { 2.0_f32 } else { 1.0_f32 },
                                            crt_split_color,
                                        ),
                                    );
                                    if crt_splitter.hovered() || crt_splitter.dragged() {
                                        ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                                    }
                                    if crt_splitter.dragged() {
                                        self.crt_pane_height = (self.crt_pane_height
                                            + crt_splitter.drag_delta().y)
                                            .clamp(200.0, (total_col_h - 100.0).max(220.0));
                                    }

                                    ui.add_space(2.0);
                                    render_trace_log(self, &mut inspection, ui, &data);
                                },
                            );
                        });
                    }
                    LayoutTier::StandardDesktop | LayoutTier::Compact => {
                        // Stacked Adaptive 3-Column Layout
                        let total_h = ui.available_height();
                        let screen_h = (total_h * 0.38).clamp(130.0, 260.0);

                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), screen_h),
                            egui::Layout::top_down(egui::Align::Center),
                            |ui| {
                                capture_requested |= render_screen(
                                    ui,
                                    screen_texture,
                                    self.studio_appearance.screen_scale,
                                );
                            },
                        );

                        ui.separator();
                        render_temporal_bar(self, &mut inspection, ui, &data.temporal);
                        ui.separator();

                        render_disassembly(
                            ui,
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
}
