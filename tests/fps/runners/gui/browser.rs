//! Observe an opt-in benchmark run of the production Player.

use super::{focus, GameFps, Stage};
use crate::EmulatorApp;
use exchange::fps::FloppyWorkload;
use exchange::machine_config::{A500Preset, VideoStandard};
use js_sys::{Reflect, Uint8Array};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};

pub(crate) const MIXED_LOAD_GAME_ID: &str = "mx-fps-04";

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
            attach(&mut app, cc, input)?;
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

fn attach(
    app: &mut EmulatorApp,
    cc: &eframe::CreationContext<'_>,
    input: RunInput,
) -> Result<(), String> {
    let focus = Focus::register(&cc.egui_ctx)
        .map_err(|error| format!("Could not watch Game focus and fullscreen: {error:?}"))?;
    let mut run = GameFps::new("Glow WebGL".into(), focus);
    run.peak = Reflect::get(&js_sys::global(), &JsValue::from_str("amigaGameFpsPeak"))
        .map_err(|error| format!("Could not read the Game FPS protocol: {error:?}"))?
        .as_bool()
        .unwrap_or(false);
    run.stage = Stage::BrowserPackage {
        previous: (input.game_id != MIXED_LOAD_GAME_ID || input.floppy.is_some())
            .then_some(app.host.status.generation),
        input,
    };
    run.attach(app);
    Ok(())
}

pub(super) fn publish(name: &str, value: JsValue) {
    let _ = Reflect::set(&js_sys::global(), &JsValue::from_str(name), &value);
}

/// Remember foreground interruptions between GUI passes.
#[derive(Debug)]
pub(super) struct Focus {
    window: web_sys::Window,
    document: web_sys::Document,
    focus_listener: Closure<dyn FnMut(web_sys::Event)>,
    fullscreen_listener: Closure<dyn FnMut()>,
    exited_fullscreen: Rc<Cell<bool>>,
}

impl Focus {
    fn register(ctx: &egui::Context) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or_else(|| JsValue::from_str("No browser window"))?;
        let document = window
            .document()
            .ok_or_else(|| JsValue::from_str("No browser document"))?;
        let focus_ctx = ctx.clone();
        let fullscreen_ctx = ctx.clone();
        let fullscreen_document = document.clone();
        let mut entered = canvas_is_fullscreen(&document);
        let exited_fullscreen = Rc::new(Cell::new(false));
        let exited = Rc::clone(&exited_fullscreen);
        let focus = Self {
            window,
            document,
            focus_listener: Closure::new(move |event: web_sys::Event| {
                if event.type_() == "blur" || !exchange::host_runtime::host_window_active() {
                    focus::record_focus_loss(&focus_ctx);
                }
            }),
            fullscreen_listener: Closure::new(move || {
                let fullscreen = canvas_is_fullscreen(&fullscreen_document);
                if entered && !fullscreen {
                    exited.set(true);
                }
                entered |= fullscreen;
                fullscreen_ctx.request_repaint();
            }),
            exited_fullscreen,
        };
        focus.window.add_event_listener_with_callback(
            "blur",
            focus.focus_listener.as_ref().unchecked_ref(),
        )?;
        focus.document.add_event_listener_with_callback(
            "visibilitychange",
            focus.focus_listener.as_ref().unchecked_ref(),
        )?;
        focus.document.add_event_listener_with_callback(
            "fullscreenchange",
            focus.fullscreen_listener.as_ref().unchecked_ref(),
        )?;
        Ok(focus)
    }

    pub(super) fn fullscreen(&self) -> bool {
        canvas_is_fullscreen(&self.document)
    }

    pub(super) fn exited_fullscreen(&self) -> bool {
        self.exited_fullscreen.get()
    }
}

impl Drop for Focus {
    fn drop(&mut self) {
        let callback = self.focus_listener.as_ref().unchecked_ref();
        let _ = self
            .window
            .remove_event_listener_with_callback("blur", callback);
        let _ = self
            .document
            .remove_event_listener_with_callback("visibilitychange", callback);
        let _ = self.document.remove_event_listener_with_callback(
            "fullscreenchange",
            self.fullscreen_listener.as_ref().unchecked_ref(),
        );
    }
}

fn canvas_is_fullscreen(document: &web_sys::Document) -> bool {
    document
        .fullscreen_element()
        .is_some_and(|element| element.id() == "amiga_canvas")
}
