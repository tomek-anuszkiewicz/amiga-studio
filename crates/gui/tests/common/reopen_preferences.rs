use eframe::Storage;
use gui::EmulatorApp;

pub fn reopen(storage: &dyn Storage) -> EmulatorApp {
    let mut context = eframe::CreationContext::_new_kittest(egui::Context::default());
    context.storage = Some(storage);
    EmulatorApp::new(&context)
}
