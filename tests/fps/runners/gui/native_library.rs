//! Prepare one native benchmark game in its own Library.

use super::{check_running_game, validate_speed, BOOT_SPEED};
use crate::disk_storage::disk_file;
use crate::game_library::{is_adf, LibraryGame};
use crate::library_catalog::CatalogWrite;
use crate::library_edit::{GameDraft, StartupDisk};
use crate::player_config::{ConfigurationCatalog, LaunchConfiguration};
use crate::EmulatorApp;
use exchange::machine_config::{A500Preset, VideoStandard, FLOPPY_DRIVE_COUNT};
use exchange::media::DiskSource;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) const BOOT_MODE: &str = "library-start-df0";
const DRIVES: [bool; FLOPPY_DRIVE_COUNT] = [true, false, false, false];

#[derive(Debug)]
pub(super) struct Media {
    game: LibraryGame,
    profile: LaunchConfiguration,
    disk: DiskSource,
    relative_disk: PathBuf,
}

impl Media {
    pub(super) fn prepare(
        app: &mut EmulatorApp,
        result: &Path,
        rom: &Path,
        adf: &Path,
    ) -> Result<Self, String> {
        let directory = result.parent().ok_or("Missing Game FPS result directory")?;
        let directory = directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let root = directory.join("library");
        fs::create_dir(&root)
            .map_err(|error| format!("Could not create a fresh Game FPS library: {error}"))?;
        let mut catalog = ConfigurationCatalog::default();
        app.commit_library_root(root.clone(), catalog.clone(), None);
        app.import_kickstart_file(rom)?;
        let rom_name = rom
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Missing benchmark Kickstart filename")?;
        let profile = catalog
            .configurations
            .first_mut()
            .ok_or("Missing Standard A500")?;
        profile.launch = LaunchConfiguration {
            preset: A500Preset::Standard1Mb,
            video: VideoStandard::Pal,
            rom: format!("kickstarts/{rom_name}"),
            drives: DRIVES,
        };
        let mut draft = GameDraft::new(profile.id.clone());
        draft.name = "FPS workload".into();
        let launch = profile.launch.clone();
        let source = CatalogWrite::prepare(&root, None, &catalog)
            .and_then(CatalogWrite::publish)
            .map_err(|error| error.to_string())?;
        app.commit_library_root(root.clone(), catalog, Some(source));
        if !adf
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_adf)
        {
            return Err("Select the benchmark ADF file".into());
        }
        let issues = draft.add_disks(&[adf.to_path_buf()]);
        if !issues.is_empty() {
            return Err(issues.join("\n"));
        }
        let [imported] = draft.imports() else {
            return Err("Expected exactly one benchmark ADF".into());
        };
        draft.select_startup_disk(0, Some(StartupDisk::Pending(imported.key())));
        let saved = draft.save(&root, DRIVES)?;
        if !saved.import_issues.is_empty() {
            return Err(saved.import_issues.join("\n"));
        }
        let game = saved.game;
        let [managed] = game.manifest.disks.as_slice() else {
            return Err("Expected exactly one managed benchmark disk".into());
        };
        let disk = managed.asset_path(&game.directory)?;
        let relative_disk = disk
            .strip_prefix(&directory)
            .map_err(|_| "The managed benchmark disk is outside its sample directory")?
            .to_path_buf();
        Ok(Self {
            game,
            profile: launch,
            disk: disk_file(disk),
            relative_disk,
        })
    }

    pub(super) fn start(&self, app: &mut EmulatorApp) {
        app.start_library_game(self.game.clone(), None);
    }

    pub(super) fn confirm(&self, app: &EmulatorApp, previous: u64) -> Result<(), String> {
        let status = app.host.status;
        let active = app
            .player
            .native
            .active_game
            .as_ref()
            .ok_or("Missing active benchmark Library game")?;
        let profile = app
            .player
            .active_configuration
            .as_ref()
            .ok_or("Missing active benchmark profile")?;
        let mounted = app.player.mounted[0]
            .as_ref()
            .ok_or("Missing mounted benchmark DF0 disk")?;
        let disk = app.player.disks.iter().find(|disk| &disk.id == mounted);
        if status.generation != previous.wrapping_add(1)
            || !active.same_entry(&self.game)
            || !active.manifest.start_states.is_empty()
            || profile.id != active.manifest.configuration
            || profile.launch != self.profile
            || active.manifest.mounted != self.game.manifest.mounted
            || app.player.mounted != active.manifest.mounted
            || status.drives.map(|drive| drive.connected) != DRIVES
            || !status.drives[0].inserted
            || !status.drives[0].read_only
            || status.drives.iter().skip(1).any(|drive| drive.inserted)
            || disk.and_then(|disk| disk.file.as_ref()) != Some(&self.disk)
        {
            return Err(
                "The Library did not start a new standard PAL Game with the managed disk in DF0"
                    .into(),
            );
        }
        check_running_game(app)?;
        validate_speed(status.speed, BOOT_SPEED)
    }

    pub(super) fn relative_disk(&self) -> &Path {
        &self.relative_disk
    }
}
