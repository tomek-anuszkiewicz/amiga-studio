//! Disk selection for connected drives in Game.

use crate::player::SessionDisk;
use exchange::machine_config::FLOPPY_DRIVE_COUNT;

pub(super) const DRIVE_LABELS: [&str; FLOPPY_DRIVE_COUNT] = ["DF0:", "DF1:", "DF2:", "DF3:"];
pub(super) const READ_ONLY_LABEL: &str = "Read only";

pub(super) fn disk_dropdown(
    ui: &mut egui::Ui,
    id: impl egui::AsIdSalt,
    mounted: &mut Option<String>,
    disks: &[SessionDisk],
    width: f32,
    empty_label: &'static str,
) -> egui::Response {
    let label = mounted
        .as_ref()
        .and_then(|id| disks.iter().find(|disk| &disk.id == id))
        .map_or_else(
            || {
                if mounted.is_some() {
                    "Snapshot media"
                } else {
                    empty_label
                }
            },
            |disk| disk.label.as_str(),
        );
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .truncate()
        .selected_text(label)
        .show_ui(ui, |ui| {
            ui.selectable_value(mounted, None, "Eject / Empty");
            for (index, disk) in disks.iter().enumerate() {
                ui.selectable_value(
                    mounted,
                    Some(disk.id.clone()),
                    format!("{} - {}", index + 1, disk.label),
                );
            }
        })
        .response
        .on_hover_ui(|ui| {
            ui.label(label);
            ui.label("Choose a disk to insert or eject.");
        })
}
