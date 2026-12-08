//! Keep brief departures from the foreground visible to the benchmark.

const FOCUS_LOST_ID: &str = "game-fps-focus-lost";

pub fn focused(ctx: &egui::Context) -> bool {
    let lost =
        ctx.data(|data| data.get_temp::<bool>(egui::Id::unique(FOCUS_LOST_ID)) == Some(true));
    #[cfg(not(target_arch = "wasm32"))]
    // Eframe reads the Winit window here. The input flag holds the last event delivered to egui.
    return !lost && ctx.input(|input| input.viewport().focused == Some(true));
    #[cfg(target_arch = "wasm32")]
    return !lost && exchange::host_runtime::host_window_active();
}

pub fn watch_focus(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(FOCUS_LOST_ID), false));
}

pub fn record_focus_loss(ctx: &egui::Context) {
    let listening = ctx.data_mut(|data| {
        let id = egui::Id::unique(FOCUS_LOST_ID);
        if data.get_temp::<bool>(id).is_some() {
            data.insert_temp(id, true);
            true
        } else {
            false
        }
    });
    if listening {
        ctx.request_repaint();
    }
}

pub fn stop_watching_focus(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<bool>(egui::Id::unique(FOCUS_LOST_ID)));
}

#[cfg(not(target_arch = "wasm32"))]
pub mod native {
    use serde::Serialize;
    use std::time::Duration;
    use winit::{
        dpi::PhysicalPosition,
        event::{Ime, MouseScrollDelta, WindowEvent},
    };

    // Leave time for the result to be written before the verifier's 90-second deadline.
    const INITIAL_FOCUS_TIMEOUT: Duration = Duration::from_secs(60);
    const NATIVE_INPUT_ID: &str = "game-fps-native-input";

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Event {
        InitialFocusTimeout,
        FocusLost,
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
        InitialFocus,
        GuestStartup,
        Warmup,
        Timing,
    }

    #[derive(Debug, Clone, Copy, Serialize)]
    pub struct Interruption {
        pub event: Event,
        pub stage: Phase,
    }

    impl Interruption {
        pub fn initial_focus_timeout(elapsed: Duration) -> Option<Self> {
            (elapsed >= INITIAL_FOCUS_TIMEOUT).then_some(Self {
                event: Event::InitialFocusTimeout,
                stage: Phase::InitialFocus,
            })
        }
    }

    pub fn watch_native_input(ctx: &egui::Context) {
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(NATIVE_INPUT_ID), None::<Event>));
    }

    pub fn stop_watching_native_input(ctx: &egui::Context) {
        ctx.data_mut(|data| data.remove::<Option<Event>>(egui::Id::unique(NATIVE_INPUT_ID)));
    }

    pub fn native_interruption(ctx: &egui::Context, stage: Phase) -> Option<Interruption> {
        let event = ctx
            .data(|data| data.get_temp::<Option<Event>>(egui::Id::unique(NATIVE_INPUT_ID)))
            .flatten()
            .or_else(|| (!super::focused(ctx)).then_some(Event::FocusLost))?;
        Some(Interruption { event, stage })
    }

    pub fn observe_native_event(
        ctx: &egui::Context,
        event: &WindowEvent,
        previous_cursor: Option<PhysicalPosition<f64>>,
    ) {
        let event = match event {
            WindowEvent::Focused(false) => {
                super::record_focus_loss(ctx);
                Event::FocusLost
            }
            WindowEvent::CursorMoved { position, .. }
                if previous_cursor.is_some_and(|previous| previous != *position) =>
            {
                Event::PointerMoved
            }
            WindowEvent::MouseInput { .. } => Event::PointerButton,
            WindowEvent::MouseWheel { delta, .. }
                if match delta {
                    MouseScrollDelta::LineDelta(x, y) => *x != 0.0 || *y != 0.0,
                    MouseScrollDelta::PixelDelta(position) => {
                        position.x != 0.0 || position.y != 0.0
                    }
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
}
