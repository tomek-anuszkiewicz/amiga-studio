//! Native entry point for Amiga 500 Developer Studio
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
use gui::{
    app::{APPLICATION_ID, APPLICATION_TITLE},
    EmulatorApp, ViewMode,
};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

#[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
#[path = "../tests/support/native_e2e_window.rs"]
mod native_e2e_window;
#[cfg(all(windows, feature = "native-app-tests"))]
#[path = "../tests/support/native_vigilante_window.rs"]
mod native_vigilante_window;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let result = run();
    #[cfg(windows)]
    if let Err(error) = &result {
        use std::{io::Write, os::windows::io::AsRawHandle};

        let stderr = std::io::stderr();
        if stderr.as_raw_handle().is_null() || writeln!(stderr.lock(), "Error: {error}").is_err() {
            rfd::MessageDialog::new()
                .set_title(APPLICATION_TITLE)
                .set_level(rfd::MessageLevel::Error)
                .set_description(error.to_string())
                .show();
        }
        std::process::exit(1);
    }
    result
}

#[cfg(not(target_arch = "wasm32"))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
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
    let mut profile_directory = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--game" | "--screen-only") => force_mode = Some(ViewMode::ScreenOnly),
            Some("--dev" | "--debugger") => force_mode = Some(ViewMode::Developer),
            Some("--profile-dir") => {
                if profile_directory.is_some() {
                    return Err("--profile-dir may be specified only once".into());
                }
                let directory = arguments
                    .next()
                    .filter(|value| {
                        !value.is_empty() && !value.as_encoded_bytes().starts_with(b"-")
                    })
                    .ok_or("--profile-dir requires a directory path")?;
                profile_directory = Some(PathBuf::from(directory));
            }
            Some("--help" | "-h") => {
                println!("Usage: amiga-studio [--game | --dev] [--profile-dir <directory>]\n  --screen-only is an alias for --game.\n  --debugger is an alias for --dev.\n  --profile-dir stores settings in app.ron under the supplied directory.");
                return Ok(());
            }
            _ => return Err(format!("Unknown option {argument:?}. Use --help for usage.").into()),
        }
    }

    let profile_directory = profile_directory.map(std::path::absolute).transpose()?;
    let native_options = native_options();
    #[cfg(feature = "fps-benchmark")]
    let (native_options, game_fps) = gui::session::NativeStartup::configure(native_options)?;
    let mut native_options = native_options;
    if let Some(directory) = &profile_directory {
        std::fs::create_dir_all(directory).map_err(|error| {
            format!(
                "Could not create profile directory {}: {error}",
                directory.display()
            )
        })?;
        native_options.persistence_path = Some(directory.join("app.ron"));
    }

    gui::window_keyboard::run_native(
        APPLICATION_TITLE,
        native_options,
        Box::new(move |cc| {
            let mut app = match profile_directory {
                Some(directory) => EmulatorApp::with_profile_directory(cc, directory),
                None => EmulatorApp::new(cc),
            };
            if let Some(mode) = force_mode {
                app.set_view_mode(mode);
            }
            #[cfg(feature = "fps-benchmark")]
            if let Some(startup) = game_fps {
                startup.attach(&mut app, cc)?;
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
