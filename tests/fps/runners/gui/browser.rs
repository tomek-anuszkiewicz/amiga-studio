//! Observe an opt-in benchmark run of the production Player.

use super::{GameFps, Stage};
use crate::EmulatorApp;
use exchange::fps::FloppyWorkload;
use exchange::machine_config::{A500Preset, VideoStandard};
use js_sys::{Reflect, Uint8Array};
use sha2::{Digest, Sha256};
use wasm_bindgen::JsValue;

#[derive(Debug)]
pub(super) struct RunInput {
    pub game_id: String,
    pub floppy: Option<FloppyWorkload>,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct PackageBoot {
    game_id: String,
    pub disk_id: String,
    previous_generation: u64,
    base_adf_sha256: String,
    rom_sha256: String,
    write_access: bool,
    storage_route: &'static str,
}

impl PackageBoot {
    pub(super) fn observe(
        app: &EmulatorApp,
        previous: u64,
        input: &RunInput,
    ) -> Result<Self, String> {
        let package = app
            .player
            .packaged_game()
            .ok_or("Missing the active benchmark game package")?;
        let status = app.host.status;
        let drive = status.drives[0];
        let [disk] = package.disks.as_slice() else {
            return Err("The benchmark game package must have exactly one ADF".into());
        };
        let launch = &package.configuration.launch;
        let writable = input.floppy.is_some();
        if status.generation != previous.wrapping_add(1)
            || package.id != input.game_id
            || !package.start_states.is_empty()
            || app.player.active_configuration.as_ref() != Some(&package.configuration)
            || launch.preset != A500Preset::Standard1Mb
            || launch.video != VideoStandard::Pal
            || launch.drives != [true, false, false, false]
            || status.drives.map(|drive| drive.connected) != launch.drives
            || app.player.mounted != package.mounted
            || app.player.mounted[0].as_deref() != Some(disk.id.as_str())
            || app.player.mounted[1..].iter().any(Option::is_some)
            || !drive.inserted
            || drive.read_only == writable
            || drive.write_access != writable
            || disk.allow_writing != writable
            || !app
                .player
                .disks
                .iter()
                .any(|entry| entry.id == disk.id && entry.file.is_some())
        {
            return Err(
                "The package did not start a new standard PAL Game with its ADF in DF0".into(),
            );
        }
        super::check_running_game(app)?;
        super::validate_speed(status.speed, super::BOOT_SPEED)?;
        if input.floppy == Some(FloppyWorkload::Read) {
            publish(
                "amigaGameFpsBaseAdf",
                Uint8Array::from(disk.bytes.as_slice()).into(),
            );
        }
        Ok(Self {
            game_id: package.id.clone(),
            disk_id: disk.id.clone(),
            previous_generation: previous,
            base_adf_sha256: sha256_hex(&disk.bytes),
            rom_sha256: sha256_hex(&package.rom),
            write_access: drive.write_access,
            storage_route: "indexeddb",
        })
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) async fn app_creator() -> Result<eframe::AppCreator<'static>, JsValue> {
    let input = input()?;
    Ok(Box::new(move |cc| {
        let mut app = EmulatorApp::new(cc);
        if let Some(input) = input {
            attach(&mut app, input)?;
        }
        Ok(Box::new(app))
    }))
}

fn input() -> Result<Option<RunInput>, JsValue> {
    let game_id = Reflect::get(&js_sys::global(), &JsValue::from_str("amigaGameFpsGame"))?;
    if game_id.is_undefined() {
        return Ok(None);
    }
    let game_id = game_id
        .as_string()
        .ok_or_else(|| JsValue::from_str("Expected a Game FPS package ID"))?;
    let workload = Reflect::get(
        &js_sys::global(),
        &JsValue::from_str("amigaFloppyGameWorkload"),
    )?;
    let floppy = if workload.is_undefined() {
        None
    } else {
        let workload = workload
            .as_string()
            .ok_or_else(|| JsValue::from_str("Expected a floppy Game workload name"))?;
        Some(FloppyWorkload::try_from(workload.as_str()).map_err(JsValue::from_str)?)
    };
    Ok(Some(RunInput { game_id, floppy }))
}

fn attach(app: &mut EmulatorApp, input: RunInput) -> Result<(), String> {
    let mut run = GameFps::new("Glow WebGL".into());
    run.peak = Reflect::get(&js_sys::global(), &JsValue::from_str("amigaGameFpsPeak"))
        .map_err(|error| format!("Could not read the Game FPS protocol: {error:?}"))?
        .as_bool()
        .unwrap_or(false);
    run.stage = Stage::BrowserPackage {
        previous: None,
        input,
    };
    run.attach(app);
    Ok(())
}

pub(super) fn publish(name: &str, value: JsValue) {
    let _ = Reflect::set(&js_sys::global(), &JsValue::from_str(name), &value);
}
