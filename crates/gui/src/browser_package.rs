//! One validated Library game and the assets compiled into a browser Player.

use exchange::machine_config::FLOPPY_DRIVE_COUNT;
#[cfg(not(target_arch = "wasm32"))]
mod builder;

#[cfg(not(target_arch = "wasm32"))]
pub use builder::write_browser_package;

use crate::player_config::{JoystickMapping, NamedConfiguration};
#[cfg(any(not(target_arch = "wasm32"), amiga_web_package))]
use serde::{Deserialize, Serialize};

#[cfg(any(not(target_arch = "wasm32"), amiga_web_package))]
const FRAME_IDENTIFIER: &[u8] = b"AMIGAGAME\x01";

#[derive(Debug)]
pub struct PackagedGame {
    pub id: String,
    pub title: String,
    pub configuration: NamedConfiguration,
    pub mappings: Vec<JoystickMapping>,
    pub rom: Vec<u8>,
    pub disks: Vec<PackagedDisk>,
    pub mounted: [Option<String>; FLOPPY_DRIVE_COUNT],
    pub start_states: Vec<PackagedStartState>,
    pub artwork: Option<Vec<u8>>,
    pub description: String,
}

#[derive(Debug)]
pub struct PackagedDisk {
    pub id: String,
    pub filename: String,
    pub allow_writing: bool,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct PackagedStartState {
    pub id: String,
    pub name: String,
    pub bytes: Vec<u8>,
}

// JSON names the game and orders the assets. The following length-prefixed
// byte segments store the source images, cover and snapshots verbatim.
#[cfg(any(not(target_arch = "wasm32"), amiga_web_package))]
#[derive(Deserialize, Serialize)]
struct Manifest {
    id: String,
    title: String,
    configuration: NamedConfiguration,
    mappings: Vec<JoystickMapping>,
    disks: Vec<Disk>,
    mounted: [Option<String>; FLOPPY_DRIVE_COUNT],
    start_states: Vec<StartState>,
    has_artwork: bool,
    description: String,
}

#[cfg(any(not(target_arch = "wasm32"), amiga_web_package))]
#[derive(Deserialize, Serialize)]
struct Disk {
    id: String,
    filename: String,
    allow_writing: bool,
}

#[cfg(any(not(target_arch = "wasm32"), amiga_web_package))]
#[derive(Deserialize, Serialize)]
struct StartState {
    id: String,
    name: String,
}

#[cfg(target_arch = "wasm32")]
pub fn compiled_game() -> Result<PackagedGame, String> {
    #[cfg(amiga_web_package)]
    return decode(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/browser-game.frame"
    )));

    #[cfg(not(amiga_web_package))]
    {
        Err("No Library game was packaged. Build the Player with python tools/web.py build.".into())
    }
}

#[cfg(amiga_web_package)]
fn decode(bytes: &[u8]) -> Result<PackagedGame, String> {
    let mut bytes = bytes
        .strip_prefix(FRAME_IDENTIFIER)
        .ok_or("Unsupported browser game package")?;
    let manifest: Manifest = serde_json::from_slice(take_segment(&mut bytes)?)
        .map_err(|error| format!("Invalid browser game metadata: {error}"))?;
    let rom = take_segment(&mut bytes)?.to_vec();
    let disks = manifest
        .disks
        .into_iter()
        .map(|disk| {
            Ok::<_, String>(PackagedDisk {
                id: disk.id,
                filename: disk.filename,
                allow_writing: disk.allow_writing,
                bytes: take_segment(&mut bytes)?.to_vec(),
            })
        })
        .collect::<Result<_, _>>()?;
    let start_states = manifest
        .start_states
        .into_iter()
        .map(|state| {
            Ok::<_, String>(PackagedStartState {
                id: state.id,
                name: state.name,
                bytes: take_segment(&mut bytes)?.to_vec(),
            })
        })
        .collect::<Result<_, _>>()?;
    let artwork = manifest
        .has_artwork
        .then(|| take_segment(&mut bytes).map(<[u8]>::to_vec))
        .transpose()?;
    if !bytes.is_empty() {
        return Err("Unexpected data after the browser game assets".into());
    }
    Ok(PackagedGame {
        id: manifest.id,
        title: manifest.title,
        configuration: manifest.configuration,
        mappings: manifest.mappings,
        rom,
        disks,
        mounted: manifest.mounted,
        start_states,
        artwork,
        description: manifest.description,
    })
}

#[cfg(amiga_web_package)]
fn take_segment<'a>(bytes: &mut &'a [u8]) -> Result<&'a [u8], String> {
    let (size, content) = bytes
        .split_first_chunk::<4>()
        .ok_or("Browser game asset length is missing")?;
    let (asset, remainder) = content
        .split_at_checked(u32::from_le_bytes(*size) as usize)
        .ok_or("Browser game assets are truncated")?;
    *bytes = remainder;
    Ok(asset)
}

#[cfg(not(target_arch = "wasm32"))]
impl PackagedGame {
    fn encode(self, output: &mut impl std::io::Write) -> Result<(), String> {
        let manifest = Manifest {
            id: self.id,
            title: self.title,
            configuration: self.configuration,
            mappings: self.mappings,
            disks: self
                .disks
                .iter()
                .map(|disk| Disk {
                    id: disk.id.clone(),
                    filename: disk.filename.clone(),
                    allow_writing: disk.allow_writing,
                })
                .collect(),
            mounted: self.mounted,
            start_states: self
                .start_states
                .iter()
                .map(|state| StartState {
                    id: state.id.clone(),
                    name: state.name.clone(),
                })
                .collect(),
            has_artwork: self.artwork.is_some(),
            description: self.description,
        };
        output
            .write_all(FRAME_IDENTIFIER)
            .map_err(|error| error.to_string())?;
        let header = serde_json::to_vec(&manifest).map_err(|error| error.to_string())?;
        let assets = std::iter::once(header)
            .chain(std::iter::once(self.rom))
            .chain(self.disks.into_iter().map(|disk| disk.bytes))
            .chain(self.start_states.into_iter().map(|state| state.bytes))
            .chain(self.artwork);
        for asset in assets {
            let size = u32::try_from(asset.len()).map_err(|_| "Browser game asset is too large")?;
            output
                .write_all(&size.to_le_bytes())
                .and_then(|()| output.write_all(&asset))
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}
