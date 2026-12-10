//! Reads the native library and details requested for one scan.

use crate::game_library::{self, GameLibrary, GameManifest, LibraryGame, SaveCatalog};
use crate::library_catalog::{self, CatalogRead};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SaveReadTarget {
    directory: PathBuf,
    manifest: GameManifest,
}

impl From<&LibraryGame> for SaveReadTarget {
    fn from(game: &LibraryGame) -> Self {
        Self {
            directory: game.directory.clone(),
            manifest: game.manifest.clone(),
        }
    }
}

impl SaveReadTarget {
    pub(super) fn same_entry(&self, other: &Self) -> bool {
        self.directory == other.directory && self.manifest.id == other.manifest.id
    }

    pub(super) fn matches(&self, game: &LibraryGame) -> bool {
        self.directory == game.directory && self.manifest == game.manifest
    }
}

#[derive(Debug)]
pub(super) struct SelectedGameDetails {
    pub(super) saves: Result<SaveCatalog, String>,
    pub(super) unavailable_start_states: std::collections::HashMap<String, String>,
}

impl SelectedGameDetails {
    pub(super) fn read(game: &LibraryGame) -> Self {
        Self {
            saves: game_library::saves(game),
            unavailable_start_states: crate::start_state_storage::unavailable(game),
        }
    }
}

#[derive(Debug)]
pub(super) struct Discovery {
    pub(super) library: GameLibrary,
    pub(super) catalog: CatalogRead,
    pub(super) kickstarts: Result<Vec<crate::kickstarts::Entry>, String>,
    pub(super) canonical_root: Option<PathBuf>,
    pub(super) selected: Option<(String, SelectedGameDetails)>,
    pub(super) active: Option<ActiveGameDetails>,
}

#[derive(Debug)]
pub(super) struct ActiveGameDetails {
    pub(super) target: SaveReadTarget,
    pub(super) game: Option<LibraryGame>,
    pub(super) saves: Result<SaveCatalog, String>,
}

impl Discovery {
    pub(super) fn read(
        root: &Path,
        selected_id: Option<String>,
        active: Option<SaveReadTarget>,
    ) -> Result<Self, String> {
        let library = GameLibrary::discover(root)?;
        let selected = selected_id.and_then(|id| {
            library
                .games
                .iter()
                .find(|game| game.manifest.id == id)
                .map(|game| (id, SelectedGameDetails::read(game)))
        });
        let active = active.map(|target| {
            let game = library
                .find_active_entry(&target.directory, &target.manifest.id)
                .cloned();
            let saves = if let Some(game) = &game {
                game_library::saves(game)
            } else {
                game_library::saves_in(&target.directory, &target.manifest)
            };
            ActiveGameDetails {
                target,
                game,
                saves,
            }
        });
        Ok(Self {
            library,
            catalog: library_catalog::read(root, ""),
            kickstarts: crate::kickstarts::native::entries(root),
            canonical_root: root.canonicalize().ok(),
            selected,
            active,
        })
    }
}
