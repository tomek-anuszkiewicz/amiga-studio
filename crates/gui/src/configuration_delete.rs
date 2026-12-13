//! Reassign a library's games before removing one named configuration.

use crate::game_library::{
    discover_manifests, load_manifest, replace_configuration, ManifestEntry,
};
use crate::library_catalog::CatalogWrite;
use crate::EmulatorApp;
use exchange::machine_config::FLOPPY_DRIVE_COUNT;
use floppy_image::validate_adf;
use std::path::Path;

#[derive(Debug)]
pub struct ConfigurationDeletion {
    pub(crate) target: String,
    pub(crate) affected: Vec<ManifestEntry>,
    pub(crate) replacement: String,
}

impl EmulatorApp {
    pub(crate) fn begin_configuration_deletion(&mut self) {
        if !self.configuration_deletion_allowed() {
            return;
        }
        let (Some(editor), Some(root)) =
            (&mut self.player.editor, &self.player.native.library_root)
        else {
            return;
        };
        let target = editor.catalog.selected.clone();
        match affected_games(root, &target) {
            Ok(affected) => {
                editor.error = None;
                editor.transaction.deletion = Some(ConfigurationDeletion {
                    target,
                    affected,
                    replacement: String::new(),
                });
            }
            Err(error) => {
                editor.error = Some(format!("Could not check configuration references: {error}"))
            }
        }
    }

    pub(crate) fn delete_configuration(&mut self) {
        let allowed = self.configuration_deletion_allowed();
        let Some(editor) = &mut self.player.editor else {
            return;
        };
        let Some(deletion) = editor.transaction.deletion.take() else {
            return;
        };
        if !allowed {
            editor.error = Some("Finish the current edits before deleting a configuration".into());
            return;
        }
        let mut changed = Vec::new();
        let result = self.reassign_and_delete(&deletion, &mut changed);
        match result {
            Ok((catalog, source)) => {
                self.player.catalog = catalog;
                self.player.native.catalog_source = Some(source);
                self.player.settings_dirty = true;
                self.file_error = None;
            }
            Err(error) => {
                self.reload_library_catalog();
                let outcome = if changed.is_empty() {
                    "No game references were written.".into()
                } else {
                    format!(
                        "Game references written before the failure: {}.",
                        changed.join(", ")
                    )
                };
                self.configuration_error(format!(
                    "Kept the configuration because deletion stopped: {error}. {outcome}"
                ));
            }
        }
        self.reload_configuration_draft();
        if let Some(sync) = &mut self.player.native.library_sync {
            sync.changed_locally();
        }
    }

    fn reassign_and_delete(
        &self,
        deletion: &ConfigurationDeletion,
        changed: &mut Vec<String>,
    ) -> Result<(crate::player_config::ConfigurationCatalog, Vec<u8>), String> {
        let root = self
            .player
            .native
            .library_root
            .as_deref()
            .ok_or("Choose a library directory")?;
        let current = &self.player.catalog;
        if current
            .configurations
            .iter()
            .all(|cfg| cfg.id != deletion.target)
        {
            return Err("The selected configuration is no longer available".into());
        }
        let affected = affected_games(root, &deletion.target)?;
        if affected.len() != deletion.affected.len()
            || affected
                .iter()
                .zip(&deletion.affected)
                .any(|(fresh, shown)| {
                    fresh.directory != shown.directory || fresh.manifest != shown.manifest
                })
        {
            return Err("Affected games changed since confirmation. Review the list again".into());
        }
        let replacement = current
            .configurations
            .iter()
            .find(|cfg| cfg.id == deletion.replacement && cfg.id != deletion.target);
        if !affected.is_empty() {
            let replacement = replacement.ok_or("Choose an existing replacement configuration")?;
            for game in &affected {
                validate_media(game, replacement.launch.drives)
                    .map_err(|error| format!("{}: {error}", game.manifest.title))?;
            }
        }
        let mut next = current.clone();
        next.configurations.retain(|cfg| cfg.id != deletion.target);
        next.selected = replacement.map_or_else(
            || {
                next.configurations
                    .first()
                    .map_or_else(String::new, |cfg| cfg.id.clone())
            },
            |cfg| cfg.id.clone(),
        );
        let write =
            CatalogWrite::prepare(root, self.player.native.catalog_source.as_deref(), &next)
                .map_err(|error| error.to_string())?;
        for game in &affected {
            let saved =
                replace_configuration(&game.directory, &game.manifest, &deletion.replacement)
                    .map_err(|error| format!("{}: {error}", game.manifest.title))?;
            changed.push(game.manifest.title.clone());
            if load_manifest(&game.directory)? != saved {
                return Err(format!(
                    "Could not verify the new reference for {}",
                    game.manifest.title
                ));
            }
        }
        if !affected_games(root, &deletion.target)?.is_empty() {
            return Err("There are still games using the old configuration".into());
        }
        let source = write.publish().map_err(|error| error.to_string())?;
        Ok((next, source))
    }
}

fn affected_games(root: &Path, configuration: &str) -> Result<Vec<ManifestEntry>, String> {
    let (games, errors) = discover_manifests(root)?;
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(games
        .into_iter()
        .filter(|game| game.manifest.configuration == configuration)
        .collect())
}

fn validate_media(
    game: &ManifestEntry,
    connected: [bool; FLOPPY_DRIVE_COUNT],
) -> Result<(), String> {
    for (drive, id) in game.manifest.mounted.iter().enumerate() {
        if id.is_some() && !connected[drive] {
            return Err(format!(
                "DF{drive} is disconnected in the replacement configuration"
            ));
        }
    }
    for disk in &game.manifest.disks {
        let path = disk.asset_path(&game.directory)?;
        let bytes = crate::disk_storage::read_native_adf(&path)
            .map_err(|error| format!("{}: {error}", disk.filename))?;
        validate_adf(&bytes)
            .map_err(|error| format!("{} is an unsupported ADF: {error}", disk.filename))?;
    }
    Ok(())
}
