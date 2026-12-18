//! Launch native Game with the selected benchmark inputs.

use super::{floppy_window, GameFps, Media};
use crate::EmulatorApp;
use exchange::fps::FloppyWorkload;

/// Inputs for launching the native application in benchmark mode.
#[derive(Debug)]
pub struct NativeStartup {
    rom: std::path::PathBuf,
    adf: std::path::PathBuf,
    result_path: std::path::PathBuf,
    floppy: Option<FloppyWorkload>,
    peak: bool,
}

impl NativeStartup {
    pub fn configure(
        mut options: eframe::NativeOptions,
    ) -> Result<(eframe::NativeOptions, Option<Self>), &'static str> {
        let startup = match (
            std::env::var_os("AMIGA_GAME_FPS_ROM"),
            std::env::var_os("AMIGA_GAME_FPS_ADF"),
            std::env::var_os("AMIGA_GAME_FPS_RESULT"),
            std::env::var_os("AMIGA_FLOPPY_FPS"),
        ) {
            (None, None, None, None) => return Ok((options, None)),
            (Some(rom), Some(adf), Some(result_path), floppy) => Self {
                rom: rom.into(),
                adf: adf.into(),
                result_path: result_path.into(),
                peak: std::env::var_os("AMIGA_GAME_FPS_PEAK").is_some_and(|mode| mode == "1"),
                floppy: floppy
                    .as_deref()
                    .map(|value| {
                        value
                            .to_str()
                            .and_then(|value| FloppyWorkload::try_from(value).ok())
                            .ok_or("AMIGA_FLOPPY_FPS must be read or write")
                    })
                    .transpose()?,
            },
            _ => return Err("Game FPS requires ROM, ADF and result paths"),
        };
        options.viewport = options.viewport.with_fullscreen(false).with_active(false);
        options.persist_window = false;
        options.persistence_path = Some(startup.result_path.with_extension("ron"));
        Ok((options, Some(startup)))
    }

    pub fn attach(
        self,
        app: &mut EmulatorApp,
        cc: &eframe::CreationContext<'_>,
    ) -> Result<(), &'static str> {
        #[cfg(windows)]
        cc.winit_window()
            .ok_or("Missing the native Game FPS window")?
            // Eframe shows the viewport after its first paint.
            .set_window_level(winit::window::WindowLevel::AlwaysOnBottom);
        let renderer = cc.wgpu_render_state.as_ref().map_or_else(
            || "Unknown native renderer".into(),
            |state| format!("Wgpu {:?}", state.adapter.get_info().backend),
        );
        let media = Media::prepare(app, &self.result_path, &self.rom, &self.adf);
        let mut run = GameFps::new(media.map(Some), renderer, self.result_path);
        run.peak = self.peak;
        run.floppy = self
            .floppy
            .map(|workload| floppy_window::Run::new(workload, run.clock.elapsed(), self.peak));
        run.attach(app);
        Ok(())
    }
}
