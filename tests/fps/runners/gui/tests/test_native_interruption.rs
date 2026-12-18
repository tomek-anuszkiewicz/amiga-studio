#![allow(clippy::unwrap_used)]

use super::{native_input, native_library::Media, Display, GameFps, Progress, Sampler, Stage};
use crate::player::PlayerScreen;
use crate::{EmulatorApp, ViewMode};
use egui::{Context, RawInput, ViewportId};
use exchange::commands::{HostReply, HostStatus, HostValue};
use exchange::fps::{FpsValue, PeakResult};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use winit::{
    dpi::PhysicalPosition,
    event::{DeviceId, WindowEvent},
};

const GENERATION: u64 = 2;

struct Game {
    app: EmulatorApp,
    ctx: Context,
    run: GameFps,
    directory: tempfile::TempDir,
}

impl Game {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        Self {
            run: GameFps::new(
                Ok(None),
                "fixture renderer".into(),
                directory.path().join("result.json"),
            ),
            app: EmulatorApp::default(),
            ctx,
            directory,
        }
    }

    fn frame(&mut self, now: f64, focused: bool) {
        let mut input = RawInput {
            focused,
            ..Default::default()
        };
        input.viewports.get_mut(&ViewportId::ROOT).unwrap().focused = Some(focused);
        let mut output = self.ctx.run_ui(input, |ui| {
            if let Err(error) = self.run.advance(&mut self.app, ui.ctx(), now) {
                self.run.finish(ui.ctx(), Some(error));
            }
        });
        output.textures_delta.clear();
    }

    fn wait_for_owner(&mut self, ready: impl Fn(&EmulatorApp) -> bool) {
        let context = Context::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut output = context.run_ui(RawInput::default(), |ui| self.app.update_ui(ui));
            output.textures_delta.clear();
            assert!(self.app.file_error.is_none(), "{:?}", self.app.file_error);
            if ready(&self.app) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Owner did not acknowledge the command"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn start_game(&mut self, speed: f64) {
        self.app.player.screen = PlayerScreen::Session;
        self.app.view_mode = ViewMode::ScreenOnly;
        self.app.host.status = HostStatus {
            generation: GENERATION,
            running: true,
            continuous_run: true,
            speed,
            field_number: 100,
            cck: 1000,
            ..self.app.host.status
        };
        native_input::watch(&self.ctx);
    }

    fn start_sampling(&mut self) {
        self.start_game(4.0);
        self.run.generation = Some(GENERATION);
        self.run.display = Some(Display::current(
            &self.ctx,
            self.app.game_appearance.screen_scale,
        ));
        self.run.boot = Some((progress(90, 1, 10), progress(99, 2, 20)));
        self.run.stage = Stage::Sampling(Sampler::new(100));
    }

    fn advance_to_field(&mut self, field: u64) {
        self.app.host.status.field_number = field;
        self.app.host.status.cck = field * 10;
    }

    fn lose_and_regain_focus(&self) {
        native_input::observe_native_event(&self.ctx, &WindowEvent::Focused(false), None);
        native_input::observe_native_event(&self.ctx, &WindowEvent::Focused(true), None);
    }

    fn cursor(&self, x: f64, previous_x: Option<f64>) {
        native_input::observe_native_event(
            &self.ctx,
            &WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(x, 30.0),
            },
            previous_x.map(|x| PhysicalPosition::new(x, 30.0)),
        );
    }

    fn acknowledge_pause(&mut self, now: f64, focused: bool) {
        assert!(self.app.host.pause_requested());
        let status = HostStatus {
            running: false,
            continuous_run: false,
            ..self.app.host.status
        };
        // Replace the transport after the fixture's owner acknowledges the queued pause.
        self.app.host = EmulatorApp::default().host;
        self.app.host.status = status;
        self.frame(now, focused);
        assert!(matches!(self.run.stage, Stage::ReadingAfter { .. }));
        assert!(self.run.reply_pending);
    }

    fn reply(&mut self, signature_matches: bool, fault: u32) {
        self.run.accept_reply(HostReply {
            id: 1,
            status: self.app.host.status,
            value: Ok(HostValue::Fps(FpsValue::MixedLoadBoot {
                signature_matches,
                fields: 5,
                work_loops: 50,
                fault,
            })),
        });
    }

    fn report(&self) -> Value {
        let path = self.directory.path().join("result.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }
}

fn progress(field_number: u64, fields: u32, work_loops: u32) -> Progress {
    Progress {
        field_number,
        cck: field_number * 10,
        fields,
        work_loops,
        fault: 0,
    }
}

#[test]
fn game_launches_without_focus_and_observes_guest_boot() {
    let mut game = Game::new();
    let rom_path = game.directory.path().join("fixture.rom");
    let disk_path = game.directory.path().join("fixture.adf");
    let mut rom = vec![0; exchange::machine_config::KICKSTART_ROM_SIZE];
    rom[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    std::fs::write(&rom_path, rom).unwrap();
    std::fs::write(&disk_path, vec![0; 901_120]).unwrap();
    let result_path = game.directory.path().join("result.json");
    let media = Media::prepare(&mut game.app, &result_path, &rom_path, &disk_path).unwrap();
    game.run.media = Some(media);
    game.app.set_view_mode(ViewMode::ScreenOnly);
    let placeholder = game.app.host.status.generation;
    game.frame(0.0, false);
    assert!(matches!(game.run.stage, Stage::Starting));
    assert!(!game.app.player.busy);
    assert!(!game.app.host.pause_requested());

    game.wait_for_owner(|app| app.host.status.view == ViewMode::ScreenOnly && app.host.is_idle());
    let previous = game.app.host.status.generation;
    assert_ne!(previous, placeholder);
    game.frame(0.1, false);
    assert!(game.app.player.busy);
    assert!(matches!(game.run.stage, Stage::Launching(generation) if generation == previous));
    game.lose_and_regain_focus();
    game.frame(0.2, false);
    assert!(matches!(game.run.stage, Stage::Launching(_)));
    assert!(!game.app.host.pause_requested());

    game.wait_for_owner(|app| !app.player.busy && app.host.status.running);
    let generation = game.app.host.status.generation;
    assert_eq!(generation, previous.wrapping_add(1));
    game.frame(1.0, false);
    assert!(matches!(game.run.stage, Stage::Boot(_)));
    game.frame(1.1, false);
    assert!(game.run.reply_pending);
    game.reply(false, 0);
    game.frame(1.2, false);
    assert!(matches!(game.run.stage, Stage::Boot(_)));
    assert_eq!(game.run.generation, Some(generation));
    assert!(game.run.reply_pending && !game.app.host.pause_requested());
    assert!(game.run.interruption.is_none());
}

#[test]
fn pointer_movement_interrupts_warmup_and_a_guest_fault_still_fails() {
    for fault in [0, 0xbad] {
        let mut game = Game::new();
        game.start_sampling();
        game.cursor(20.0, Some(10.0));
        game.frame(2.0, false);
        game.acknowledge_pause(2.1, false);
        game.reply(true, fault);
        game.frame(2.2, false);

        let report = game.report();
        assert_eq!(
            report["interruption"],
            json!({"event": "pointer_moved", "stage": "warmup"})
        );
        assert!(report["sample"].is_null());
        if fault == 0 {
            assert!(report["error"].is_null());
            assert_eq!(report["guest_after"]["fault"], 0);
        } else {
            assert_eq!(report["error"], "Mixed Load FPS reported a guest fault");
        }
    }
}

#[test]
fn mixed_peak_waits_for_the_owner_and_continues_through_focus_changes() {
    let mut game = Game::new();
    game.start_sampling();
    game.run.peak = true;
    game.advance_to_field(131);
    game.frame(1.0, false);
    assert!(!game.run.reply_pending);

    game.advance_to_field(132);
    game.frame(2.0, false);
    assert!(game.run.reply_pending);
    game.run.accept_reply(HostReply {
        id: 1,
        status: game.app.host.status,
        value: Ok(HostValue::Fps(FpsValue::PeakStarted)),
    });
    assert!(game.run.peak_started);
    assert!(!game.run.reply_pending);

    game.lose_and_regain_focus();
    for (field, now, focused) in [(150, 6.0, true), (200, 16.0, false), (250, 25.9, false)] {
        game.advance_to_field(field);
        game.frame(now, focused);
        assert!(
            !game.run.reply_pending,
            "Game polled for an unfinished peak"
        );
        assert!(!game.app.host.pause_requested());
    }

    game.advance_to_field(253);
    game.app.host.status.fps_peak_ready = true;
    game.frame(26.0, false);
    assert!(game.run.reply_pending);
    assert!(!game.app.host.pause_requested());
    let boundaries: Vec<_> = (0..=120)
        .map(|offset| (133 + offset, offset * 200_000_000))
        .collect();
    game.run.accept_reply(HostReply {
        id: 2,
        status: game.app.host.status,
        value: Ok(HostValue::Fps(FpsValue::Peak(Some(PeakResult {
            boundaries: boundaries.clone(),
            floppy: None,
        })))),
    });
    game.frame(26.1, false);
    assert!(!game.run.reply_pending);
    assert!(matches!(game.run.stage, Stage::Pausing { .. }));
    game.acknowledge_pause(26.2, false);
    game.reply(true, 0);
    game.frame(26.3, false);

    let report = game.report();
    assert!(report.get("interruption").is_none());
    assert!(report["error"].is_null());
    assert_eq!(report["field_boundaries_ns"], json!(boundaries));
    assert_eq!(report["sample"]["start_field"], 133);
    assert_eq!(report["sample"]["end_field"], 253);
    assert_eq!(report["sample"]["seconds"], 24.0);
}

#[test]
fn real_pointer_movement_interrupts_timing_with_focus_held() {
    let mut game = Game::new();
    game.start_sampling();
    game.advance_to_field(132);
    game.frame(2.0, true);
    game.cursor(10.0, None);
    game.cursor(10.0, Some(10.0));
    game.frame(3.0, true);
    assert!(matches!(game.run.stage, Stage::Sampling(_)));
    game.cursor(20.0, Some(10.0));
    game.frame(4.0, true);
    game.acknowledge_pause(4.1, true);
    game.reply(true, 0);
    game.frame(4.2, true);

    let report = game.report();
    assert_eq!(
        report["interruption"],
        json!({"event": "pointer_moved", "stage": "timing"})
    );
    assert!(report["sample"].is_null() && report["error"].is_null());
}

#[test]
fn stationary_cursor_and_focus_changes_allow_completion() {
    let mut game = Game::new();
    game.start_sampling();
    game.advance_to_field(132);
    game.frame(2.0, true);
    game.cursor(10.0, None);
    game.cursor(10.0, Some(10.0));
    game.lose_and_regain_focus();
    game.advance_to_field(1132);
    game.frame(12.0, false);

    game.cursor(20.0, Some(10.0));
    game.lose_and_regain_focus();
    game.acknowledge_pause(12.1, false);
    game.reply(true, 0);
    game.frame(12.2, false);

    let report = game.report();
    assert!(report.get("interruption").is_none());
    assert!(report["error"].is_null());
    assert_eq!(report["sample"]["start_field"], 132);
    assert_eq!(report["sample"]["end_field"], 1132);
    assert_eq!(report["sample"]["seconds"], 10.0);
}
