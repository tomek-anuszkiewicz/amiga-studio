//! Configuration selectors for the session manager tabs and dialogs.

pub(super) fn configuration_selector(
    ui: &mut egui::Ui,
    catalog: &mut crate::player_config::ConfigurationCatalog,
) {
    let selected = catalog
        .selected()
        .map_or("Missing configuration", |c| c.name.as_str());
    egui::ComboBox::from_id_salt("named_configuration")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for configuration in &catalog.configurations {
                ui.selectable_value(
                    &mut catalog.selected,
                    configuration.id.clone(),
                    &configuration.name,
                );
            }
        });
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn choose_configuration<'a>(
    ui: &mut egui::Ui,
    label: &'static str,
    selected: &mut String,
    choices: impl Iterator<Item = &'a crate::player_config::NamedConfiguration> + Clone,
) {
    let name = choices
        .clone()
        .find(|configuration| configuration.id == *selected)
        .map_or("Choose a configuration", |configuration| {
            configuration.name.as_str()
        });
    egui::ComboBox::new(label, label)
        .selected_text(name)
        .truncate()
        .show_ui(ui, |ui| {
            for configuration in choices {
                ui.selectable_value(selected, configuration.id.clone(), &configuration.name);
            }
        });
}
