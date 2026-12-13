//! Open the ordinary native GUI with a dedicated Vigilante test profile.

use gui::EmulatorApp;
use std::{ffi::OsString, path::PathBuf};

struct VigilanteWindow {
    app: EmulatorApp,
    checkpoint_cck: u64,
    close_requested: bool,
}

impl eframe::App for VigilanteWindow {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        eframe::App::ui(&mut self.app, ui, frame);
        let status = &self.app.host.status;
        if !self.close_requested && status.cck >= self.checkpoint_cck && !status.running {
            self.close_requested = true;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

pub(super) fn run(
    mut options: eframe::NativeOptions,
    mut arguments: impl Iterator<Item = OsString>,
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = PathBuf::from(arguments.next().ok_or("Missing Vigilante run directory")?);
    let cck: u64 = arguments
        .next()
        .and_then(|value| value.into_string().ok())
        .ok_or("Missing Vigilante checkpoint CCK")?
        .parse()?;
    if arguments.next().is_some() || cck == 0 {
        return Err("Expected a Vigilante run directory and one positive checkpoint CCK".into());
    }
    options.persist_window = false;
    options.persistence_path = Some(directory.join("profile.ron"));
    gui::window_keyboard::run_native(
        "Vigilante E2E",
        options,
        Box::new(move |cc| {
            let app = EmulatorApp::for_vigilante_checkpoint(cc, directory, cck)
                .map_err(std::io::Error::other)?;
            Ok(Box::new(VigilanteWindow {
                app,
                checkpoint_cck: cck,
                close_requested: false,
            }))
        }),
    )?;
    Ok(())
}
