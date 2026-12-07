//! Native entry point for Amiga 500 Developer Studio

#[cfg(not(target_arch = "wasm32"))]
use gui::{
    app::{APPLICATION_ID, APPLICATION_TITLE},
    EmulatorApp, ViewMode,
};

#[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
#[path = "../tests/support/native_e2e_window.rs"]
mod native_e2e_window;
#[cfg(all(windows, feature = "native-app-tests"))]
#[path = "../tests/support/native_vigilante_window.rs"]
mod native_vigilante_window;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(all(windows, feature = "native-app-tests"))]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == "--test-vigilante")
    {
        return native_vigilante_window::run(native_options(), std::env::args_os().skip(2));
    }
    #[cfg(feature = "native-app-tests")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == "--test-native-e2e")
    {
        return native_e2e_window::run(native_options(), std::env::args_os().skip(2));
    }
    let mut force_mode = None;
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--game" | "--screen-only" => force_mode = Some(ViewMode::ScreenOnly),
            "--dev" | "--debugger" => force_mode = Some(ViewMode::Developer),
            "--help" | "-h" => {
                println!("Usage: amiga-studio [--game | --dev]\n  --screen-only is an alias for --game.\n  --debugger is an alias for --dev.");
                return Ok(());
            }
            _ => return Err(format!("Unknown option {argument:?}. Use --help for usage.").into()),
        }
    }

    let native_options = native_options();
    #[cfg(feature = "fps-benchmark")]
    let (native_options, game_fps) = gui::session::NativeStartup::configure(native_options)?;

    gui::window_keyboard::run_native(
        APPLICATION_TITLE,
        native_options,
        Box::new(move |cc| {
            let mut app = EmulatorApp::new(cc);
            if let Some(mode) = force_mode {
                app.set_view_mode(mode);
            }
            #[cfg(feature = "fps-benchmark")]
            if let Some(startup) = game_fps {
                startup.attach(&mut app, cc);
            }
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: eframe::WgpuConfiguration {
            surface: eframe::SurfaceConfig {
                present_mode: eframe::wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: Some(2),
            },
            ..Default::default()
        },
        viewport: egui::ViewportBuilder::default()
            .with_title(APPLICATION_TITLE)
            .with_app_id(APPLICATION_ID)
            .with_inner_size([1600.0, 840.0])
            .with_min_inner_size([1024.0, 600.0]),
        ..Default::default()
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
