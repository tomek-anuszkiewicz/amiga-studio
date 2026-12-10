//! Library save-description dialog.

use crate::EmulatorApp;

const SAVE_DESCRIPTION_DIALOG: &str = "save-description";

impl EmulatorApp {
    pub(in crate::layout::session_manager) fn render_save_description(
        &mut self,
        ctx: &egui::Context,
    ) {
        let Some(draft) = &mut self.player.native.save_catalog.description else {
            return;
        };
        let dialog = egui::Modal::new(egui::Id::unique(SAVE_DESCRIPTION_DIALOG)).show(ctx, |ui| {
            ui.heading("Edit save description");
            let label = ui.label("Description");
            let editor = crate::keyboard_input::text_edit(
                ui,
                egui::TextEdit::singleline(&mut draft.text).desired_width(270.0),
            )
            .labelled_by(label.id);
            if std::mem::take(&mut draft.focus_text) {
                editor.request_focus();
            }
            ui.horizontal(|ui| {
                let save = ui.button("Save description").clicked();
                let cancel = ui.button("Cancel").clicked();
                (save, cancel)
            })
            .inner
        });
        let (save, cancel) = dialog.inner;
        if save {
            self.commit_save_description(ctx);
        } else if cancel || (!dialog.backdrop_response.clicked() && dialog.should_close()) {
            self.player.native.save_catalog.description = None;
        }
    }
}
