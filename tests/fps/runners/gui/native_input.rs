//! Record input delivered to the native Game FPS window.

use serde::Serialize;
use winit::{
    dpi::PhysicalPosition,
    event::{Ime, MouseScrollDelta, WindowEvent},
};

const NATIVE_INPUT_ID: &str = "game-fps-native-input";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    PointerMoved,
    PointerButton,
    PointerScroll,
    KeyboardInput,
    TouchInput,
    WindowInput,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    GuestStartup,
    Warmup,
    Timing,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Interruption {
    pub event: Event,
    pub stage: Phase,
}

pub fn watch(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(NATIVE_INPUT_ID), None::<Event>));
}

pub fn stop_watching(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<Option<Event>>(egui::Id::unique(NATIVE_INPUT_ID)));
}

pub fn interruption(ctx: &egui::Context, stage: Phase) -> Option<Interruption> {
    let event = ctx
        .data(|data| data.get_temp::<Option<Event>>(egui::Id::unique(NATIVE_INPUT_ID)))
        .flatten()?;
    Some(Interruption { event, stage })
}

pub fn observe_native_event(
    ctx: &egui::Context,
    event: &WindowEvent,
    previous_cursor: Option<PhysicalPosition<f64>>,
) {
    let event = match event {
        WindowEvent::CursorMoved { position, .. }
            if previous_cursor.is_some_and(|previous| previous != *position) =>
        {
            Event::PointerMoved
        }
        WindowEvent::MouseInput { .. } => Event::PointerButton,
        WindowEvent::MouseWheel { delta, .. }
            if match delta {
                MouseScrollDelta::LineDelta(x, y) => *x != 0.0 || *y != 0.0,
                MouseScrollDelta::PixelDelta(position) => position.x != 0.0 || position.y != 0.0,
            } =>
        {
            Event::PointerScroll
        }
        WindowEvent::KeyboardInput {
            is_synthetic: false,
            ..
        }
        | WindowEvent::Ime(Ime::Commit(_)) => Event::KeyboardInput,
        WindowEvent::Touch(_) => Event::TouchInput,
        WindowEvent::DroppedFile(_)
        | WindowEvent::PinchGesture { .. }
        | WindowEvent::RotationGesture { .. }
        | WindowEvent::PanGesture { .. }
        | WindowEvent::DoubleTapGesture { .. } => Event::WindowInput,
        _ => return,
    };
    let recorded = ctx.data_mut(|data| {
        let id = egui::Id::unique(NATIVE_INPUT_ID);
        if data.get_temp::<Option<Event>>(id) == Some(None) {
            data.insert_temp(id, Some(event));
            true
        } else {
            false
        }
    });
    if recorded {
        ctx.request_repaint();
    }
}
