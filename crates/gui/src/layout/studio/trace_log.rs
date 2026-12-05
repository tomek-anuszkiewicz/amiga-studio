//! Right Dock: Trace History Log Component
//!
//! 1024-entry execution trace table with virtual scrolling and time-travel synchronization.

use crate::app::EmulatorApp;
use egui::{Color32, RichText, Ui};

#[derive(Debug, Default)]
pub struct TracePresentation {
    count: usize,
    label: String,
    rows: Vec<(usize, String, bool)>,
}

pub(super) fn render_trace_log(
    app: &mut EmulatorApp,
    inspection: &mut crate::inspection::Inspection,
    ui: &mut Ui,
    data: &crate::host_inspection::HostInspection,
) {
    ui.scope(|ui| {
        let refresh = !inspection.frozen;
        if app.host.status.running {
            ui.disable();
        }
        if refresh {
            inspection.trace.count = data.debugger.trace.len();
            inspection.trace.label = format!("Recorded: {} / 1024 entries", inspection.trace.count);
        }
        egui::CollapsingHeader::new(RichText::new("📜 Execution Trace Log").strong())
            .default_open(true)
            .show(ui, |ui| {
                let count = inspection.trace.count;
                if count == 0 {
                    ui.label("No trace entries recorded yet (press F10 to step).");
                    return;
                }

                ui.horizontal(|ui| {
                    ui.label(&inspection.trace.label);
                    if ui.button("Clear Log").clicked() {
                        app.host.queue(crate::host_commands::HostCommand::Studio(
                            crate::host_commands::StudioCommand::ClearTrace,
                        ));
                    }
                });

                ui.separator();

                // Table Header
                ui.horizontal(|ui| {
                    ui.monospace(RichText::new("CCK Timestamp").strong());
                    ui.monospace(RichText::new("   PC   ").strong());
                    ui.monospace(RichText::new("Opcode").strong());
                    ui.monospace(RichText::new("Disassembly").strong());
                });

                ui.separator();

                let row_height = 18.0;
                let mut clicked_idx = None;
                let tokens = super::tokens(app.studio.appearance.theme);

                egui::ScrollArea::both()
                    .id_salt("trace_log_scroll")
                    .scroll_source(if app.host.status.running {
                        egui::scroll_area::ScrollSource::NONE
                    } else {
                        egui::scroll_area::ScrollSource::ALL
                    })
                    .max_height(260.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_height, count, |ui, row_range| {
                        if refresh {
                            inspection.trace.rows.clear();
                            for idx in row_range.clone() {
                                if let Some(entry) = data.debugger.trace.get(idx) {
                                    inspection.trace.rows.push((
                                        idx,
                                        format!(
                                            "{:<13} ${:06X}  ${:04X}  {}",
                                            entry.cck, entry.pc, entry.opcode, entry.disassembly
                                        ),
                                        data.temporal.scrub_cursor == Some(idx),
                                    ));
                                }
                            }
                        }
                        for (idx, line_text, is_active) in &inspection.trace.rows {
                            if row_range.contains(idx) {
                                let is_active = *is_active;
                                let row_bg = if is_active {
                                    tokens.accent_pc_bg
                                } else {
                                    Color32::TRANSPARENT
                                };

                                ui.painter().rect_filled(
                                    ui.available_rect_before_wrap(),
                                    0.0,
                                    row_bg,
                                );

                                ui.horizontal(|ui| {
                                    let label = ui.add(
                                        egui::Label::new(
                                            RichText::new(line_text).monospace().color(
                                                if is_active {
                                                    tokens.accent_pc
                                                } else {
                                                    tokens.text_primary
                                                },
                                            ),
                                        )
                                        .sense(egui::Sense::click()),
                                    );

                                    if label.clicked() {
                                        clicked_idx = Some(*idx);
                                    }
                                });
                            }
                        }
                    });

                if let Some(idx) = clicked_idx {
                    app.host.queue(crate::host_commands::HostCommand::Studio(
                        crate::host_commands::StudioCommand::History(
                            crate::host_commands::HistoryCommand::Index(idx),
                        ),
                    ));
                }
            });
    });
}
