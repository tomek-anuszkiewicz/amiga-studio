//! Vision-Driven Headless GUI Inspector & Frame Capture Tool
//!
//! Renders offscreen screenshots of the Amiga 500 Developer Studio (`EmulatorApp`)
//! at arbitrary resolutions using `egui_kittest` + `wgpu`. Supports automated
//! interaction scripting, splitter/scrollbar hover testing, inline editing,
//! and metadata JSON dumping for Agent Multimodal Vision inspection.

use std::fs;
use std::path::{Path, PathBuf};

use egui::{pos2, vec2, Event};
use egui_kittest::kittest::by;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use gui::library_edit::GameDraft;
use gui::player::PlayerScreen;
use gui::{DisasmEditState, EditRegister, EmulatorApp};

const OWNER_REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const OWNER_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1);

fn print_usage() {
    eprintln!(
        "Usage: gui-inspector [OPTIONS]\n\
         Options:\n\
           --scenario <NAME>       Scenario: baseline, clean_startup, mixed_load_fps, hover_splitter, hover_scrollbar, hover_register, hover_ccr, hover_memory, game_mode, drive_activity, library, library_editor, replace_session, configurations, configuration_dirty, workbench_theme, edit_register, edit_disasm, small_window (default: baseline)\n\
           --width <PIXELS>        Viewport width in points/pixels (default: 1280)\n\
           --height <PIXELS>       Viewport height in points/pixels (default: 720)\n\
           --output <PATH>         Target PNG output file path (default: target/gui_captures/baseline.png)\n\
           --help-panel            Open Help in the selected view before capture\n\
           --json-metadata <PATH>  Optional file path to dump widget AccessKit bounds JSON\n\
           --help                  Show this help message\n"
    );
}

fn create_primed_app() -> Result<EmulatorApp, physical_memory::KickstartSizeError> {
    let mut session = Box::new(debugger::DebuggerSession::new());

    // Load sample assembly program: NOP, NOP, MOVE.W #$1234, D0, RTS
    let code: [u8; 10] = [
        0x4E, 0x71, // NOP
        0x4E, 0x71, // NOP
        0x30, 0x3C, 0x12, 0x34, // MOVE.W #$1234, D0
        0x4E, 0x75, // RTS
    ];
    session.load_binary(debugger::DEFAULT_TARGET_ADDRESS, &code, true)?;

    // Seed realistic register and debugger state
    session.machine.cpu.state.set_d_long(0, 0xCAFE_BABE);
    session.machine.cpu.state.set_d_long(1, 0x0000_1000);
    session.machine.cpu.state.set_a_long(0, 0x0000_2000);
    session.machine.cpu.state.set_sr(0x2700);

    // Step one instruction so trace log has entries and PC moves to $1002
    session.control().step_instruction();

    Ok(EmulatorApp::with_session(session))
}

fn wait_for_preview(
    harness: &mut Harness<'_, EmulatorApp>,
    operation: &str,
    ready: impl Fn(&EmulatorApp) -> bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let deadline = std::time::Instant::now() + OWNER_REPLY_TIMEOUT;
    loop {
        harness.step();
        let app = harness.state();
        if let Some(error) = &app.file_error {
            return Err(format!("{operation}: {error}").into());
        }
        if ready(app) {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!("{operation} did not finish").into());
        }
        std::thread::sleep(OWNER_POLL_INTERVAL);
    }
}

fn replace_preview_session(
    harness: &mut Harness<'_, EmulatorApp>,
    library: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    const ROM: &str = "preview.rom";
    let mut rom = vec![0; physical_memory::KICKSTART_ROM_SIZE];
    rom[..4].copy_from_slice(&0x0007_0000_u32.to_be_bytes());
    rom[4..8].copy_from_slice(&(config::address_map::KICKSTART_BASE + 8).to_be_bytes());
    rom[8..10].copy_from_slice(&[0x60, 0xfe]); // BRA *
    fs::write(library.join(ROM), rom)?;
    harness
        .state_mut()
        .navigate_player(PlayerScreen::Configuration);
    wait_for_preview(harness, "Open Configurations", |app| app.host.is_idle())?;
    let editor = harness
        .state_mut()
        .player
        .editor
        .as_mut()
        .ok_or("Missing preview profile")?;
    let configuration = editor
        .catalog
        .configurations
        .first_mut()
        .ok_or("Missing Standard A500")?;
    configuration.launch.rom = ROM.into();
    let mut draft = GameDraft::new(configuration.id.clone());
    draft.name = "Preview game".into();
    let game = draft.save(library, configuration.launch.drives)?.game;
    harness.step();
    harness.get_by_label("Save").click_accesskit();
    wait_for_preview(harness, "Save the preview profile", |app| {
        app.player.editor.is_none()
    })?;
    harness.state_mut().navigate_player(PlayerScreen::Library);
    wait_for_preview(harness, "Discover the preview game", |app| {
        app.host.is_idle()
            && app
                .player
                .desktop
                .library
                .games
                .iter()
                .any(|entry| entry.manifest.id == game.manifest.id)
    })?;
    let generation = harness.state().host.status.generation;
    harness.get_by_label(&draft.name).click_accesskit();
    harness.run_steps(2);
    harness.get_by_label("Start game").click_accesskit();
    wait_for_preview(harness, "Start the preview Library game", |app| {
        app.player.screen == PlayerScreen::Session
            && app.host.status.generation == generation.wrapping_add(1)
            && app.host.status.running
            && app
                .player
                .desktop
                .active_game
                .as_ref()
                .is_some_and(|active| active.manifest.id == game.manifest.id)
    })
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();

    let mut scenario = "baseline".to_string();
    let mut width: f32 = 1280.0;
    let mut height: f32 = 720.0;
    let mut output_path = PathBuf::from("target/gui_captures/baseline.png");
    let mut json_metadata_path: Option<PathBuf> = None;
    let mut help_panel = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--scenario" => {
                i += 1;
                if i < args.len() {
                    scenario = args[i].clone();
                }
            }
            "--width" => {
                i += 1;
                if i < args.len() {
                    width = args[i].parse().unwrap_or(1280.0);
                }
            }
            "--height" => {
                i += 1;
                if i < args.len() {
                    height = args[i].parse().unwrap_or(720.0);
                }
            }
            "--output" => {
                i += 1;
                if i < args.len() {
                    output_path = PathBuf::from(&args[i]);
                }
            }
            "--json-metadata" => {
                i += 1;
                if i < args.len() {
                    json_metadata_path = Some(PathBuf::from(&args[i]));
                }
            }
            "--help-panel" => help_panel = true,
            "--help" | "-h" => {
                print_usage();
                return Ok(());
            }
            unknown => {
                eprintln!("Unknown option: {}", unknown);
                print_usage();
                std::process::exit(1);
            }
        }
        i += 1;
    }

    if scenario == "small_window" && width == 1280.0 && height == 720.0 {
        width = 1024.0;
        height = 600.0;
    }

    println!(
        "🎨 [gui-inspector] Running scenario: '{}' at resolution {}x{}",
        scenario, width, height
    );

    let app = if scenario == "mixed_load_fps" {
        let mut session = Box::new(debugger::DebuggerSession::new());
        session.load_binary(
            debugger::DEFAULT_TARGET_ADDRESS,
            include_bytes!("../../../../../tests/fps/mixed_load_fps/fixtures/program.bin"),
            true,
        )?;
        // Advance the real guest past initialization before capturing its image.
        for _ in 0..64 {
            session.machine.step_frame();
        }
        let mut app = EmulatorApp::with_session(session);
        app.set_view_mode(gui::ViewMode::ScreenOnly);
        app
    } else if scenario == "drive_activity" {
        const IDLE_GUEST_CODE: [u8; 4] = [0x4e, 0x71, 0x60, 0xfc];
        const RELEASED_CONTROLS: u8 = u8::MAX;
        const DF0_STEP_LOW: u8 = 0xf4;
        const DF0_STEP_RELEASED: u8 = 0xf5;
        const CIA_CAPTURE_CCKS: u64 = 10;
        let mut session = Box::new(debugger::DebuggerSession::new());
        session.load_binary(debugger::DEFAULT_TARGET_ADDRESS, &IDLE_GUEST_CODE, true)?;
        // Commit generic CIA registers, then deliver the connector normally.
        session.machine.cia_b.set_prb(RELEASED_CONTROLS);
        session.machine.cia_b.set_ddrb(RELEASED_CONTROLS);
        session.machine.step_cycles(CIA_CAPTURE_CCKS);
        session.machine.cia_b.set_prb(DF0_STEP_LOW);
        session.machine.step_cycles(CIA_CAPTURE_CCKS);
        session.machine.cia_b.set_prb(DF0_STEP_RELEASED);
        let mut app = EmulatorApp::with_session(session);
        app.set_view_mode(gui::ViewMode::ScreenOnly);
        app
    } else if scenario == "clean_startup" {
        EmulatorApp::default()
    } else {
        create_primed_app()?
    };

    // Prepare harness with wgpu offscreen renderer
    let mut harness = Harness::builder()
        .with_size(vec2(width, height))
        .with_context_setup(|ctx| {
            ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
        })
        .wgpu()
        .build_ui_state(
            |ui, app: &mut EmulatorApp| {
                // Eframe gives the app the full viewport. Kittest adds an outer margin.
                let mut root = ui.new_child(egui::UiBuilder::new().max_rect(ui.viewport_rect()));
                app.update_ui(&mut root);
            },
            app,
        );

    // Initial render step to lay out widgets and build AccessKit tree
    let inspection_deadline = std::time::Instant::now() + OWNER_REPLY_TIMEOUT;
    loop {
        harness.step();
        if harness.state().host.is_idle() {
            break;
        }
        if std::time::Instant::now() >= inspection_deadline {
            return Err("GUI initialization did not settle".into());
        }
        std::thread::sleep(OWNER_POLL_INTERVAL);
    }

    // Apply scenario-specific interactions
    let preview_library = matches!(
        scenario.as_str(),
        "configurations" | "configuration_dirty" | "library_editor" | "replace_session"
    )
    .then(tempfile::tempdir)
    .transpose()?;
    match scenario.as_str() {
        "library"
        | "library_editor"
        | "replace_session"
        | "configurations"
        | "configuration_dirty" => {
            if let Some(library) = &preview_library {
                harness.state_mut().player.desktop.library_root =
                    Some(library.path().to_path_buf());
            }
            if scenario == "replace_session" {
                let library = preview_library.as_ref().ok_or("Missing preview Library")?;
                replace_preview_session(&mut harness, library.path())?;
            } else {
                let screen = match scenario.as_str() {
                    "library" | "library_editor" => PlayerScreen::Library,
                    _ => PlayerScreen::Configuration,
                };
                harness.state_mut().navigate_player(screen);
                if scenario == "configuration_dirty" {
                    let editor = harness
                        .state_mut()
                        .player
                        .editor
                        .as_mut()
                        .ok_or("Missing preview profile")?;
                    let configuration = editor
                        .catalog
                        .configurations
                        .first_mut()
                        .ok_or("Missing Standard A500")?;
                    configuration.name = "Unsaved draft".into();
                    harness.state_mut().navigate_player(PlayerScreen::Library);
                }
                if scenario == "library_editor" {
                    let mut draft = GameDraft::new("standard".into());
                    draft.name = "Example game".into();
                    draft.description = "Optional notes about the game and its disks.".into();
                    harness.state_mut().player.desktop.library_editor = Some(draft);
                }
            }
            harness.step();
        }
        "baseline" | "clean_startup" | "mixed_load_fps" => {
            // Settle layout with another step
            harness.step();
        }
        "hover_splitter" => {
            // Left dock is default 320 wide, right dock is at the right edge
            // Hover mouse at the left dock resize border (x ~= 320)
            harness
                .input_mut()
                .events
                .push(Event::PointerMoved(pos2(320.0, 300.0)));
            harness.step();
        }
        "hover_scrollbar" => {
            // Hover over the right dock scrollbar region
            harness
                .input_mut()
                .events
                .push(Event::PointerMoved(pos2(width - 6.0, 200.0)));
            harness.step();
        }
        "hover_register" => {
            // Hover mouse over D0 in Left Dock to verify register documentation tooltip
            harness
                .input_mut()
                .events
                .push(Event::PointerMoved(pos2(40.0, 95.0)));
            harness.step();
        }
        "hover_ccr" => {
            // Hover mouse over Condition Code Register (CCR) flags
            harness
                .input_mut()
                .events
                .push(Event::PointerMoved(pos2(215.0, 290.0)));
            harness.step();
        }
        "hover_memory" => {
            // Hover mouse over Memory Hex scrollbar to verify memory region map tooltip
            harness
                .input_mut()
                .events
                .push(Event::PointerMoved(pos2(width - 25.0, 300.0)));
            harness.step();
        }
        "game_mode" | "drive_activity" => {
            // Standalone ScreenOnly mode with retro CRT framing
            harness.state_mut().set_view_mode(gui::ViewMode::ScreenOnly);
            let deadline = std::time::Instant::now() + OWNER_REPLY_TIMEOUT;
            loop {
                harness.step();
                let host = &harness.state().host;
                if host.status.view == gui::ViewMode::ScreenOnly && host.is_idle() {
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    return Err("Game view navigation did not settle".into());
                }
                std::thread::sleep(OWNER_POLL_INTERVAL);
            }
            harness.step();
            if width < 850.0 {
                // Capture the expanded controls without an intermediate animation frame.
                harness
                    .ctx
                    .global_style_mut(|style| style.animation_time = 0.0);
                harness.get_by_label("Game controls").click_accesskit();
                harness.step();
                harness.step();
            }
            if scenario == "drive_activity" {
                harness.get_by_label("DF0 activity: idle");
                harness
                    .state_mut()
                    .host
                    .queue(gui::host_commands::HostCommand::Run);
                let deadline = std::time::Instant::now() + OWNER_REPLY_TIMEOUT;
                loop {
                    harness.step();
                    if harness.query_by_label("DF0 activity: active").is_some() {
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err("The head step did not light DF0".into());
                    }
                    std::thread::sleep(OWNER_POLL_INTERVAL);
                }
            }
        }
        "workbench_theme" => {
            // Classic Amiga Workbench color palette
            harness.state_mut().studio.appearance.theme = gui::AppTheme::ClassicWorkbench;
            harness.step();
        }
        "edit_register" => {
            // Trigger inline edit on D0
            harness.state_mut().studio.active_reg_edit =
                Some((EditRegister::D(0), "DEADBEEF".to_string()));
            harness.step();
        }
        "edit_disasm" => {
            // Trigger inline edit on disassembly at $1000
            harness.state_mut().studio.active_disasm_edit = Some(DisasmEditState {
                addr: debugger::DEFAULT_TARGET_ADDRESS,
                text: "MOVE.W D0, D1".to_string(),
                error: None,
            });
            harness.step();
        }
        "small_window" => {
            // Layout with constrained size
            harness.step();
        }
        other => {
            eprintln!(
                "⚠️ Unrecognized scenario '{}', capturing baseline state.",
                other
            );
            harness.step();
        }
    }

    if matches!(scenario.as_str(), "configurations" | "configuration_dirty") {
        let deadline = std::time::Instant::now() + OWNER_REPLY_TIMEOUT;
        while !harness.state().host.is_idle() {
            harness.step();
            if std::time::Instant::now() >= deadline {
                return Err("Configuration navigation did not settle".into());
            }
            std::thread::sleep(OWNER_POLL_INTERVAL);
        }
        harness.run_steps(3);
    }

    if scenario == "configuration_dirty"
        && (harness.state().player.screen != PlayerScreen::Configuration
            || harness
                .query_by_label("Unsaved configuration changes")
                .is_none())
    {
        return Err("The dirty configuration did not guard Library navigation".into());
    }

    if help_panel {
        let help = harness
            .query_by_label("Help")
            .ok_or("The selected view has no Help control")?;
        help.click_accesskit();
        harness.run_steps(3);
        if harness.query_by_label("Close").is_none() {
            return Err("The Help panel did not open".into());
        }
    }

    // Capture final offscreen image
    let image = harness
        .render()
        .map_err(|e| format!("Offscreen render failed: {}", e))?;

    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut opaque_image = image;
    for pixel in opaque_image.pixels_mut() {
        if pixel[3] < 255 {
            let a = pixel[3] as f32 / 255.0;
            let bg_r = 18.0;
            let bg_g = 20.0;
            let bg_b = 24.0;
            pixel[0] = ((pixel[0] as f32 * a) + bg_r * (1.0 - a)) as u8;
            pixel[1] = ((pixel[1] as f32 * a) + bg_g * (1.0 - a)) as u8;
            pixel[2] = ((pixel[2] as f32 * a) + bg_b * (1.0 - a)) as u8;
            pixel[3] = 255;
        }
    }

    opaque_image.save(&output_path)?;
    println!(
        "✅ Frame successfully captured and saved to: {}",
        output_path.display()
    );

    // Optional AccessKit JSON metadata dump
    if let Some(meta_path) = json_metadata_path {
        if let Some(parent) = meta_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let nodes = harness.root().query_all(by().recursive(true));
        let mut json_nodes = Vec::new();
        for node in nodes {
            let label = node.accesskit_node().label().unwrap_or_default();
            let role = format!("{:?}", node.accesskit_node().role());
            let rect = node.accesskit_node().bounding_box();
            json_nodes.push(format!(
                "  {{\"role\": \"{}\", \"label\": \"{}\", \"rect\": {:?}}}",
                role, label, rect
            ));
        }
        let json_str = format!("[\n{}\n]", json_nodes.join(",\n"));
        fs::write(&meta_path, json_str)?;
        println!("📄 AccessKit metadata saved to: {}", meta_path.display());
    }

    Ok(())
}
