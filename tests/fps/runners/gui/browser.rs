//! Read benchmark inputs supplied by the local browser driver.

use super::{floppy_window, focus, GameFps, Media, Stage};
use crate::EmulatorApp;
use js_sys::{Promise, Reflect, Uint8Array};
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

enum Input {
    MixedLoad(Media),
    Floppy(floppy_window::Workload),
}

pub(crate) async fn app_creator() -> Result<eframe::AppCreator<'static>, JsValue> {
    let input = input().await?;
    Ok(Box::new(move |cc| {
        let mut app = EmulatorApp::new(cc);
        if let Some(input) = input {
            attach(&mut app, cc, input)?;
        }
        Ok(Box::new(app))
    }))
}

async fn input() -> Result<Option<Input>, JsValue> {
    let workload = Reflect::get(
        &js_sys::global(),
        &JsValue::from_str("amigaFloppyGameWorkload"),
    )?;
    if !workload.is_undefined() {
        let workload = workload
            .as_string()
            .ok_or_else(|| JsValue::from_str("Expected a floppy Game workload name"))?;
        return floppy_window::Workload::try_from(workload.as_str())
            .map(|workload| Some(Input::Floppy(workload)))
            .map_err(JsValue::from_str);
    }

    let input = Reflect::get(&js_sys::global(), &JsValue::from_str("amigaGameFpsMedia"))?;
    if input.is_undefined() {
        return Ok(None);
    }
    let promise = input
        .dyn_into::<Promise>()
        .map_err(|_| JsValue::from_str("Expected a promise for Game FPS media"))?;
    let input = JsFuture::from(promise).await?;
    let bytes = |key: &str| {
        Reflect::get(&input, &JsValue::from_str(key))?
            .dyn_into::<Uint8Array>()
            .map(|array| array.to_vec())
            .map_err(|_| JsValue::from_str(&format!("Missing Game FPS {key} bytes")))
    };
    let rom = bytes("rom")?;
    let disk = bytes("disk")?;
    let selection =
        crate::disk_import::decode_disk_source("Mixed Load FPS", "mixed_load_fps.adf", disk);
    Media::checked(rom, selection)
        .map(|media| Some(Input::MixedLoad(media)))
        .map_err(|error| JsValue::from_str(&error))
}

fn attach(
    app: &mut EmulatorApp,
    cc: &eframe::CreationContext<'_>,
    input: Input,
) -> Result<(), String> {
    let focus = Focus::register(&cc.egui_ctx)
        .map_err(|error| format!("Could not watch Game focus and fullscreen: {error:?}"))?;
    let (media, stage) = match input {
        Input::MixedLoad(media) => (Some(media), Stage::WaitingForFocus),
        Input::Floppy(workload) => (
            None,
            Stage::BrowserSetup {
                previous: app.host.status.generation,
                workload,
            },
        ),
    };
    let mut run = GameFps::new(Ok(media), "Glow WebGL".into(), focus);
    run.peak = Reflect::get(&js_sys::global(), &JsValue::from_str("amigaGameFpsPeak"))
        .map_err(|error| format!("Could not read the Game FPS protocol: {error:?}"))?
        .as_bool()
        .unwrap_or(false);
    run.stage = stage;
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
                if event.type_() == "blur" || !crate::host_runtime::host_window_active() {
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
