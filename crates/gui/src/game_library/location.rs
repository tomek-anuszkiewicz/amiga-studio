//! Identity and current paths of native library entries.

use super::{GameLibrary, LibraryGame};
use exchange::library_media::has_duplicate_id;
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
        self.location().resolve_current().map(Self::with_assets)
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
