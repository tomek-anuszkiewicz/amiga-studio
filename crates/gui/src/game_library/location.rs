//! Identity and current paths of native library entries.

use super::{discover_manifests, load_game, GameLibrary, LibraryGame};
use std::path::{Path, PathBuf};

impl LibraryGame {
    pub(crate) fn same_entry(&self, other: &Self) -> bool {
        self.matches_location(&other.directory, &other.manifest.id)
    }

    pub(crate) fn matches_location(&self, directory: &Path, game_id: &str) -> bool {
        self.manifest.id == game_id
            && (self.directory == directory
                || self.directory.canonicalize().is_ok_and(|own_directory| {
                    directory
                        .canonicalize()
                        .is_ok_and(|other| own_directory == other)
                }))
    }

    pub(crate) fn resolve_current(&self) -> Result<LibraryGame, String> {
        let directory = &self.directory;
        let manifest_path = directory.join("game.json");
        if manifest_path
            .try_exists()
            .map_err(|error| error.to_string())?
            || directory.is_dir()
        {
            let current = load_game(directory)
                .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
            return if current.manifest.id == self.manifest.id {
                Ok(current)
            } else {
                Err("The game's entry changed on disk".into())
            };
        }
        let root = directory
            .parent()
            .ok_or("The game has no library directory")?;
        let (entries, errors) = discover_manifests(root)?;
        if has_duplicate_id(&errors, &self.manifest.id) {
            return Err("The game's current library entry is ambiguous".into());
        }
        let entry = entries
            .into_iter()
            .find(|entry| entry.manifest.id == self.manifest.id)
            .ok_or("The game's current library entry is unavailable")?;
        load_game(&entry.directory)
    }

    pub(crate) fn rebase_save_path(&self, current: &Self, save: &Path) -> PathBuf {
        if self.directory != current.directory {
            if let Ok(relative) = save.strip_prefix(&self.directory) {
                return current.directory.join(relative);
            }
        }
        save.to_owned()
    }
}

impl GameLibrary {
    // Background discovery already has the listing and retains the old save
    // target when it cannot identify the active entry there.
    pub(crate) fn find_active_entry(&self, directory: &Path, id: &str) -> Option<&LibraryGame> {
        let matching = |game: &&LibraryGame| game.manifest.id == id;
        self.games
            .iter()
            .filter(matching)
            .find(|game| game.directory == directory)
            .or_else(|| {
                if directory.is_dir() || has_duplicate_id(&self.errors, id) {
                    return None;
                }
                self.games.iter().find(matching)
            })
    }
}

pub(super) fn duplicate_id_error(id: &str) -> String {
    format!("Duplicate game ID: {id}")
}

pub(super) fn has_duplicate_id(errors: &[String], id: &str) -> bool {
    let duplicate = duplicate_id_error(id);
    errors.iter().any(|error| error.ends_with(&duplicate))
}
