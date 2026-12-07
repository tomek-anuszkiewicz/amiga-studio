//! Resolve native Library files before producing a standalone package.

use super::{PackagedDisk, PackagedGame, PackagedStartState};
use crate::disk_import::read_disk_path;
use crate::game_library::{self, GameManifest};
use crate::host_keys::{amiga_key_code, amiga_key_name, frontend_key_position, HostKey};
use crate::kickstarts::{native as kickstarts, sha256};
use crate::player_config::{FrontendAction, InputSource, JOYSTICK_CONTACTS};
use save_state::{MediaSources, SaveState, SourceImage};
use std::collections::HashSet;
use std::fs;
use std::io::BufWriter;
use std::path::Path;

/// Validate the selected game and write its self-contained compiler input.
pub fn write_browser_package(
    directory: &Path,
    output: &Path,
    receipt: Option<&Path>,
) -> Result<(), String> {
    let game = load_game(directory)?;
    let document = receipt.map(|_| {
        serde_json::json!({
            "game_id": game.id,
            "rom_sha256": sha256(&game.rom),
            "disks": game.disks.iter().map(|disk| serde_json::json!({
                "id": disk.id,
                "filename": disk.filename,
                "sha256": sha256(&disk.bytes),
            })).collect::<Vec<_>>(),
            "start_states": game.start_states.iter().map(|state| serde_json::json!({
                "id": state.id,
                "sha256": sha256(&state.bytes),
            })).collect::<Vec<_>>(),
            "artwork_sha256": game.artwork.as_deref().map(sha256),
            "description_sha256": sha256(game.description.as_bytes()),
        })
    });
    let mut file = BufWriter::new(fs::File::create(output).map_err(|error| error.to_string())?);
    game.encode(&mut file)?;
    std::io::Write::flush(&mut file).map_err(|error| error.to_string())?;
    if let Some((path, document)) = receipt.zip(document) {
        let bytes = serde_json::to_vec(&document).map_err(|error| error.to_string())?;
        fs::write(path, bytes).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn load_game(directory: &Path) -> Result<PackagedGame, String> {
    let manifest = game_library::load_manifest(directory)
        .map_err(|error| format!("Could not load game.json: {error}"))?;
    let root = directory
        .parent()
        .ok_or("The game has no Library directory")?;
    let (catalog, source) =
        crate::library_catalog::read_for_package(root, &manifest.configuration)?;
    if source.is_none() {
        return Err("The parent directory is missing the Library's configurations.json".into());
    }
    game_library::require_unique_game_id(root, &manifest.id)?;
    let mut configuration = catalog
        .configurations
        .into_iter()
        .find(|entry| entry.id == manifest.configuration)
        .ok_or_else(|| format!("Unknown game configuration: {:?}", manifest.configuration))?;
    for (index, id) in manifest.mounted.iter().enumerate() {
        if id.is_some() && !configuration.launch.drives[index] {
            return Err(format!(
                "Startup DF{index} is disconnected in the game configuration"
            ));
        }
    }

    let rom = kickstarts::load(root, &configuration.launch.rom, true)?;
    configuration.launch.rom = rom.name.clone().unwrap_or_default();
    let mut filenames = HashSet::new();
    let disks = manifest
        .disks
        .iter()
        .map(|disk| {
            if !filenames.insert(disk.filename.to_lowercase()) {
                return Err(format!("Disk filename collision: {}", disk.filename));
            }
            let count = manifest
                .mounted
                .iter()
                .flatten()
                .filter(|id| *id == &disk.id)
                .count();
            if count > 1 && disk.allow_writing {
                // Game launch would otherwise request two exclusive mounts for one image.
                return Err(format!(
                    "Disk {} is configured writable in several startup drives",
                    disk.id
                ));
            }
            let path = disk.asset_path(directory)?;
            let mut input = read_disk_path(&path);
            if let Some(cause) = input.issues.pop() {
                return Err(format!(
                    "Disk {} ({}) is invalid: {cause}",
                    disk.id, disk.filename
                ));
            }
            let bytes = input
                .images
                .pop()
                .ok_or_else(|| format!("Disk {} has no ADF data", disk.id))?
                .bytes;
            Ok(PackagedDisk {
                id: disk.id.clone(),
                filename: disk.filename.clone(),
                allow_writing: disk.allow_writing,
                bytes,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    let artwork = game_library::artwork_path(directory, &manifest)
        .map(|path| {
            let read = || -> Result<Vec<u8>, String> {
                let bytes = fs::read(&path).map_err(|error| error.to_string())?;
                crate::library_edit::decode_artwork(&bytes)?;
                Ok(bytes)
            };
            read().map_err(|error| format!("Cover {}: {error}", path.display()))
        })
        .transpose()?;
    let description = manifest
        .description
        .as_ref()
        .map(|reference| {
            let path = game_library::relative_asset(directory, reference)?;
            fs::read_to_string(path).map_err(|error| format!("Description {reference}: {error}"))
        })
        .transpose()?
        .unwrap_or_default();

    let start_states = manifest
        .start_states
        .iter()
        .map(|entry| {
            let read = || -> Result<Vec<u8>, String> {
                if entry.name.trim().is_empty() {
                    return Err("The start state needs a name".into());
                }
                let path = crate::start_state_storage::entry_path(directory, &manifest, &entry.id)?;
                let bytes = fs::read(path).map_err(|error| error.to_string())?;
                validate_start_state(&bytes, &manifest, &rom, &disks)?;
                Ok(bytes)
            };
            let bytes = read()
                .map_err(|error| format!("Start state {} ({}): {error}", entry.name, entry.id))?;
            Ok(PackagedStartState {
                id: entry.id.clone(),
                name: entry.name.clone(),
                bytes,
            })
        })
        .collect::<Result<_, String>>()?;

    let game = PackagedGame {
        id: manifest.id,
        title: manifest.title,
        configuration,
        mappings: catalog.mappings,
        rom: rom.bytes,
        disks,
        mounted: manifest.mounted,
        start_states,
        artwork,
        description,
    };
    warn_browser_keys(&game);
    Ok(game)
}

fn validate_start_state(
    bytes: &[u8],
    manifest: &GameManifest,
    rom: &SourceImage,
    disks: &[PackagedDisk],
) -> Result<(), String> {
    let state = SaveState::from_bytes(bytes).map_err(|error| error.to_string())?;
    manifest.validate_association(&state.header.association)?;
    if !state.rom_matches(&rom.bytes) {
        return Err("The start state's Kickstart differs from the game configuration".into());
    }
    let mut sources = MediaSources {
        rom: Some(rom.clone()),
        ..MediaSources::default()
    };
    for (drive, saved_drive) in state.saved_drives().into_iter().enumerate() {
        let disk = state.header.association.mounted[drive]
            .as_ref()
            .and_then(|id| disks.iter().find(|disk| &disk.id == id));
        if saved_drive.inserted != disk.is_some() {
            return Err(format!(
                "The saved disk for DF{drive} has no matching game association"
            ));
        }
        sources.disks[drive] = disk.map(|disk| SourceImage {
            name: Some(disk.filename.clone()),
            bytes: disk.bytes.clone(),
        });
    }
    state.restore(&sources).map_err(|error| error.to_string())?;
    Ok(())
}

fn warn_browser_keys(game: &PackagedGame) {
    let controls = &game.configuration.controls;
    for (position, key) in [
        ("Escape", "Esc"),
        ("F5", "F5"),
        ("F11", "F11"),
        ("F12", "F12"),
    ] {
        let warn = |action: &str| {
            eprintln!(
                "Warning: {key} for {action} may conflict with a browser shortcut. Try this binding in the browser."
            );
        };
        for action in FrontendAction::EDITABLE_KEYS {
            if frontend_key_position(controls.host.frontend.binding(action)) == Some(position) {
                warn(action.label());
            }
        }
        let source_key = HostKey::Position(position.into());
        for (host, guest) in &controls.host.keyboard {
            if host.matches_source(&source_key) {
                warn(&format!("Amiga keyboard {}", amiga_key_name(*guest)));
            }
        }
        let Some(code) = amiga_key_code(position) else {
            continue;
        };
        for (port_index, port) in controls.ports.iter().enumerate() {
            let mapping = match &port.source {
                InputSource::Keyboard(mapping) | InputSource::Gamepad { mapping, .. } => mapping,
                _ => continue,
            };
            if let Some(mapping) = game.mappings.iter().find(|entry| &entry.id == mapping) {
                for (assigned, contact) in mapping.keys.into_iter().zip(JOYSTICK_CONTACTS) {
                    if assigned == code {
                        warn(&format!("joystick port {} {contact}", port_index + 1));
                    }
                }
            }
        }
    }
}
