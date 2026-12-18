//! Drive a visible native test window through its ordinary egui input and owner.

use egui::{
    accesskit::{Node, NodeId, Role},
    Color32, Event, Key, Modifiers, PointerButton, Pos2,
};
use exchange::commands::{FrontendEvent, HostCommand, HostObservation, HostValue, StudioCommand};
use exchange::machine_config::{DeviceKind, MachineConfig};
use exchange::media::MachineSetup;
use exchange::video::FrameInfo;
use gui::disk_storage::native_disk_path;
use gui::game_library::GameLibrary;
use gui::keyboard_input::{receive_key, receive_pointer_press, PhysicalKey};
use gui::player::PlayerScreen;
use gui::{EditRegister, EmulatorApp, ViewMode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const RAM: u32 = 0xc00000;

#[derive(Default)]
struct Controls {
    nodes: Vec<(NodeId, Node)>,
    uploads: Vec<egui::ImageData>,
}

impl egui::Plugin for Controls {
    fn debug_name(&self) -> &'static str {
        "Native E2E controls"
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        if let Some(tree) = &output.platform_output.accesskit_update {
            self.nodes.clone_from(&tree.nodes);
        }
        self.uploads.clear();
        self.uploads
            .extend(output.textures_delta.set.iter().flat_map(|(_, updates)| {
                updates
                    .iter()
                    .filter(|update| update.pos.is_none())
                    .map(|update| update.image.clone())
            }));
        for viewport in output.viewport_output.values_mut() {
            viewport.commands.retain(|command| {
                !matches!(
                    command,
                    egui::ViewportCommand::CursorGrab(_)
                        | egui::ViewportCommand::CursorPosition(_)
                        | egui::ViewportCommand::CursorVisible(_)
                )
            });
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Request {
    Status,
    Focus,
    StartGame,
    StartFloppyFrameObservation,
    FloppyFrameObservation,
    Click {
        label: String,
        contains: bool,
    },
    Studio,
    RegisterDraft {
        text: String,
    },
    EditFixture {
        register: u32,
        byte: u8,
    },
    ObserveFixture,
    Frame,
    DiskSettlement {
        drive: usize,
        #[serde(default)]
        media_word_offsets: [Option<usize>; 2],
    },
    DriveControl {
        drive: usize,
        read_only: bool,
    },
    GuestMove {
        dx: i32,
        dy: i32,
    },
    GuestButton {
        pressed: bool,
        #[serde(default)]
        middle: bool,
    },
    GuestKey {
        physical: String,
        pressed: bool,
    },
    Close,
}

struct NativeWindow {
    app: EmulatorApp,
    directory: PathBuf,
    register: EditRegister,
    diagnostic_started: bool,
    guest_frame: Option<(FrameInfo, Vec<Color32>)>,
}

impl NativeWindow {
    fn open(
        cc: &eframe::CreationContext<'_>,
        directory: PathBuf,
        mode: &str,
    ) -> Result<Self, String> {
        cc.egui_ctx.enable_accesskit();
        cc.egui_ctx.add_plugin(Controls::default());
        let mut app = if mode == "game-floppy" {
            EmulatorApp::with_profile_directory(cc, directory.clone())
        } else {
            EmulatorApp::new(cc)
        };
        let library = directory.join("library");
        if mode == "game-floppy" {
            app.open_e2e_library(library.clone())?;
        } else {
            let profile = &mut app.player.catalog.configurations[0];
            let floppy = matches!(mode, "workbench" | "xcopy-ndos");
            profile.launch.rom = if floppy {
                "kickstarts/kickstart.rom"
            } else {
                "kick.rom"
            }
            .into();
            if floppy {
                profile.launch.drives = [true, true, true, false];
            }
            if mode == "workbench" {
                profile.controls.ports[1] = gui::player_config::PortBinding {
                    device: DeviceKind::Disconnected,
                    source: gui::player_config::InputSource::None,
                };
            }
            let catalog_path = library.join("configurations.json");
            if !catalog_path.is_file() {
                let mut catalog =
                    serde_json::to_value(&app.player.catalog).map_err(|error| error.to_string())?;
                let contents = catalog
                    .as_object_mut()
                    .ok_or("Missing native configuration catalog")?;
                contents.remove("selected");
                let catalog = serde_json::to_vec(&catalog).map_err(|error| error.to_string())?;
                std::fs::write(catalog_path, catalog).map_err(|error| error.to_string())?;
            }
        }
        app.player.native.library = GameLibrary::discover(&library)?;
        app.player.native.library_root = Some(library);
        if let [game] = app.player.native.library.games.as_slice() {
            app.player.native.selected_game = Some(game.manifest.id.clone());
        }
        Ok(Self {
            app,
            directory,
            register: if mode == "diagnostic" {
                EditRegister::A(6)
            } else {
                EditRegister::D(7)
            },
            diagnostic_started: mode != "diagnostic",
            guest_frame: None,
        })
    }

    fn start_diagnostic(&mut self) -> Result<(), String> {
        let profile = self
            .app
            .player
            .catalog
            .selected()
            .cloned()
            .ok_or("Missing diagnostic configuration")?;
        let setup = MachineSetup {
            config: MachineConfig {
                preset: profile.launch.preset,
                video: profile.launch.video,
            },
            ports: profile.controls.ports.each_ref().map(|port| port.device),
            drives: profile.launch.drives,
            rom: std::fs::read(self.directory.join("library/kick.rom"))
                .map_err(|error| error.to_string())?,
            disks: Default::default(),
        };
        self.owner(HostCommand::Launch {
            read_only: [true; 4],
            setup,
            association: Default::default(),
            rom_name: Some("kick.rom".into()),
            disk_names: Default::default(),
            disk_files: Default::default(),
        })?;
        self.app.player.active_configuration = Some(profile);
        self.app.player.active_mappings = self.app.player.catalog.mappings.clone();
        self.app.player.screen = PlayerScreen::Session;
        Ok(())
    }

    fn owner(&mut self, command: HostCommand) -> Result<HostValue, String> {
        if !self.app.host.is_idle() {
            return Err("The GUI still has pending owner commands".into());
        }
        let status = self.app.host.status;
        let endpoints = self
            .app
            .host
            .frontend
            .as_mut()
            .ok_or("The machine owner is unavailable")?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let id = u64::MAX;
        let mut command = command;
        loop {
            match endpoints.commands.try_send(status.request(id, command)) {
                Ok(()) => break,
                Err(busy) => command = busy.0,
            }
            if Instant::now() >= deadline {
                return Err("The machine owner did not accept the request".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        loop {
            while let Some(event) = endpoints
                .events
                .try_recv()
                .map_err(|error| format!("Owner reply: {error:?}"))?
            {
                if let FrontendEvent::Reply(reply) = event {
                    if reply.id == id {
                        self.app.host.status = reply.status;
                        return reply.value;
                    }
                }
            }
            if Instant::now() >= deadline {
                return Err("The machine owner did not answer the request".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn register_draft_focused(&self, ctx: &egui::Context) -> bool {
        self.app.studio.active_reg_edit.is_some()
            && ctx
                .memory(|memory| memory.focused())
                .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
    }

    fn execute(
        &mut self,
        request: Request,
        ctx: &egui::Context,
        input: &mut egui::RawInput,
    ) -> Result<Value, String> {
        match request {
            Request::Status => {
                let status = self.app.host.status;
                return Ok(json!({
                    "screen": format!("{:?}", self.app.player.screen),
                    "view": format!("{:?}", status.view),
                    "running": status.running,
                    "idle": self.app.host.is_idle(),
                    "focused": ctx.input(|input| input.focused),
                    "generation": status.generation,
                    "game": self.app.player.native.selected_game,
                    "active_game": self.app.player.native.active_game.as_ref().map(|game| &game.manifest.id),
                    "field": status.field_number,
                    "captured": self.app.player.captured,
                    "drives": status.drives.iter().enumerate().map(|(index, drive)| {
                        let mounted = self.app.player.mounted[index].as_ref()
                            .and_then(|id| self.app.player.disks.iter().find(|disk| &disk.id == id))
                            .and_then(|disk| disk.file.as_ref())
                            .and_then(native_disk_path);
                        json!({"connected": drive.connected, "inserted": drive.inserted,
                            "read_only": drive.read_only, "write_access": drive.write_access,
                            "write_failed": drive.write_failed,
                            "mounted": mounted})
                    }).collect::<Vec<_>>(),
                    "quicksave": status.has_quicksave || self.app.player.native.saves.iter().any(|entry| entry.quicksave()),
                    "draft": self.app.studio.active_reg_edit.as_ref().map(|(_, text)| text),
                    "draft_focused": self.register_draft_focused(ctx),
                    "error": self.app.file_error,
                }));
            }
            Request::Focus => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
            Request::StartGame => {
                if self.app.player.screen != PlayerScreen::Library || self.app.player.busy {
                    return Err("The visible Library is not ready to start its fixture".into());
                }
                let selected = self
                    .app
                    .player
                    .native
                    .selected_game
                    .as_ref()
                    .ok_or("No selected game")?;
                let game = self
                    .app
                    .player
                    .native
                    .library
                    .games
                    .iter()
                    .find(|game| &game.manifest.id == selected)
                    .cloned()
                    .ok_or("Selected game is unavailable")?;
                self.app.start_library_game(game, None);
            }
            Request::Click { label, contains } => {
                let controls = ctx.plugin::<Controls>();
                let controls = controls.lock();
                let node = controls
                    .nodes
                    .iter()
                    .map(|(_, node)| node)
                    .find(|node| {
                        let label_matches = |name: &str| {
                            if contains {
                                name.contains(&label)
                            } else {
                                name == label
                            }
                        };
                        !node.is_disabled()
                            && (node.label().is_some_and(label_matches)
                                || node.value().is_some_and(label_matches))
                    })
                    .ok_or_else(|| format!("Enabled control {label:?} is unavailable"))?;
                let bounds = node
                    .bounds()
                    .ok_or("The requested control has no position")?;
                let position = Pos2::new(
                    ((bounds.x0 + bounds.x1) / 2.0) as f32,
                    ((bounds.y0 + bounds.y1) / 2.0) as f32,
                );
                receive_pointer_press(ctx, position);
                input.events.push(Event::PointerMoved(position));
                for pressed in [true, false] {
                    input.events.push(Event::PointerButton {
                        pos: position,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            Request::Studio => {
                for pressed in [true, false] {
                    receive_key(
                        ctx,
                        PhysicalKey {
                            physical: "F12".into(),
                            logical: "F12".into(),
                            pressed,
                            repeat: false,
                            synthetic: false,
                        },
                        Some(self.app.host.status.generation),
                    );
                }
            }
            Request::RegisterDraft { text } => {
                if !self.register_draft_focused(ctx) {
                    return Err("The Studio register editor has not taken focus".into());
                }
                for pressed in [true, false] {
                    input.events.push(Event::Key {
                        key: Key::A,
                        physical_key: Some(Key::A),
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::COMMAND,
                    });
                }
                input.events.push(Event::Text(text));
            }
            Request::EditFixture { register, byte } => {
                if self.app.host.status.running || self.app.host.status.view != ViewMode::Developer
                {
                    return Err("Fixture edits require a paused Studio session".into());
                }
                self.owner(HostCommand::Studio(StudioCommand::SetRegister {
                    register: self.register,
                    value: register,
                }))?;
                self.owner(HostCommand::Studio(StudioCommand::WriteMemory {
                    address: RAM,
                    bytes: vec![byte],
                    restart_instruction: false,
                }))?;
            }
            Request::ObserveFixture => {
                if self.app.host.status.running {
                    return Err("Fixture observation requires a paused session".into());
                }
                let HostValue::MachineState(state) =
                    self.owner(HostCommand::Observe(HostObservation::MachineState))?
                else {
                    return Err("The owner did not return machine state".into());
                };
                let register = match self.register {
                    EditRegister::A(index) => state.cpu().a_long(index),
                    EditRegister::D(index) => state.cpu().d_long(index),
                    _ => return Err("Unexpected fixture register".into()),
                };
                return Ok(json!({"register": register, "byte": state.memory_byte(RAM)}));
            }
            Request::Frame => {
                let Some((info, pixels)) = &self.guest_frame else {
                    return Ok(Value::Null);
                };
                let rgb: Vec<_> = pixels
                    .iter()
                    .flat_map(|color| [color.r(), color.g(), color.b()])
                    .collect();
                std::fs::write(self.directory.join("frame.rgb"), rgb)
                    .map_err(|error| error.to_string())?;
                return Ok(
                    json!({"width": info.width, "height": info.height, "field": info.field_number}),
                );
            }
            Request::StartFloppyFrameObservation => {
                self.owner(HostCommand::Observe(HostObservation::StartFloppyFrame))?;
            }
            Request::FloppyFrameObservation => {
                if !self.app.host.is_idle() {
                    return Ok(Value::Null);
                }
                let HostValue::FloppyFrame(json) =
                    self.owner(HostCommand::Observe(HostObservation::FloppyFrame))?
                else {
                    return Err("The owner did not return the floppy frame observation".into());
                };
                return serde_json::from_str(&json).map_err(|error| error.to_string());
            }
            Request::DiskSettlement {
                drive,
                media_word_offsets,
            } => {
                if !self.app.host.is_idle() {
                    return Ok(Value::Null);
                }
                let HostValue::DiskSettlement {
                    mount_id,
                    recordings,
                    pending,
                } = self.owner(HostCommand::Observe(HostObservation::DiskSettlement {
                    drive,
                }))?
                else {
                    return Err("The owner did not return disk settlement".into());
                };
                let current_bytes = self.app.player.mounted[drive]
                    .as_ref()
                    .and_then(|id| self.app.player.disks.iter().find(|disk| &disk.id == id))
                    .and_then(|disk| disk.file.as_ref().and_then(native_disk_path))
                    .and_then(|path| std::fs::read(path).ok());
                let media_words = media_word_offsets.map(|offset| {
                    let bytes = current_bytes.as_ref()?;
                    let word = bytes.get(offset?..)?.first_chunk()?;
                    Some(u32::from_be_bytes(*word))
                });
                let status = self.app.host.status;
                return Ok(json!({
                    "field": status.field_number,
                    "cck": status.cck,
                    "generation": status.generation,
                    "mount_id": mount_id,
                    "recordings": recordings,
                    "pending": pending,
                    "media_words": media_words,
                    "write_failed": status.drives[drive].write_failed,
                }));
            }
            Request::DriveControl { drive, read_only } => {
                let controls = ctx.plugin::<Controls>();
                let controls = controls.lock();
                let label = format!("DF{drive}:");
                let (label_id, _) = controls
                    .nodes
                    .iter()
                    .find(|(_, node)| {
                        node.role() == Role::Label
                            && (node.label() == Some(label.as_str())
                                || node.value() == Some(label.as_str()))
                    })
                    .ok_or_else(|| format!("Missing {label} label"))?;
                let role = if read_only {
                    Role::CheckBox
                } else {
                    Role::ComboBox
                };
                let bounds = controls
                    .nodes
                    .iter()
                    .map(|(_, node)| node)
                    .find(|node| {
                        node.role() == role
                            && !node.is_disabled()
                            && (node.label() == Some(label.as_str())
                                || node.labelled_by().contains(label_id))
                    })
                    .and_then(Node::bounds)
                    .ok_or_else(|| format!("Missing enabled {label} control"))?;
                let position = Pos2::new(
                    ((bounds.x0 + bounds.x1) / 2.0) as f32,
                    ((bounds.y0 + bounds.y1) / 2.0) as f32,
                );
                input.events.push(Event::PointerMoved(position));
                for pressed in [true, false] {
                    input.events.push(Event::PointerButton {
                        pos: position,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            Request::GuestMove { dx, dy } => {
                input
                    .events
                    .push(Event::MouseMoved(egui::vec2(dx as f32, dy as f32)));
            }
            Request::GuestButton { pressed, middle } => {
                let position = ctx
                    .read_response(egui::Id::unique("game-screen-input"))
                    .map(|response| response.rect.center())
                    .ok_or("Missing Amiga screen")?;
                if pressed && !middle {
                    receive_pointer_press(ctx, position);
                }
                input.events.push(Event::PointerMoved(position));
                let button = if middle {
                    PointerButton::Middle
                } else {
                    PointerButton::Primary
                };
                input.events.push(Event::PointerButton {
                    pos: position,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            Request::GuestKey { physical, pressed } => {
                let status = self.app.host.status;
                let accepted = receive_key(
                    ctx,
                    PhysicalKey {
                        physical: physical.clone(),
                        logical: physical.clone(),
                        pressed,
                        repeat: false,
                        synthetic: false,
                    },
                    Some(status.generation),
                );
                if !accepted {
                    let edge = if pressed { "press" } else { "release" };
                    let focused = ctx.input(|input| input.focused);
                    let text_editor = ctx.text_edit_focused();
                    let modal = ctx.memory(|memory| memory.top_modal_layer().is_some());
                    let pause_pending = status.pause_pending || status.switch_pending;
                    return Err(format!(
                        "Guest key {physical} {edge} was not routed at field {} \
                         (focused={focused}, text_editor={text_editor}, modal={modal}, running={}, \
                         continuous_run={}, pause_pending={pause_pending})",
                        status.field_number, status.running, status.continuous_run,
                    ));
                }
            }
            Request::Close => {
                input
                    .viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .events
                    .push(egui::ViewportEvent::Close);
            }
        }
        Ok(Value::Null)
    }
}

impl eframe::App for NativeWindow {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        {
            let controls = ctx.plugin::<Controls>();
            let mut controls = controls.lock();
            if let Some(info) = self.app.host.presented.filter(|frame| frame.complete) {
                if let Some(egui::ImageData::Color(image)) = controls
                    .uploads
                    .iter()
                    .find(|image| image.resolution() == [info.width, info.height])
                {
                    // Keep the observed pixels after the renderer releases the upload.
                    let (stored_info, pixels) =
                        self.guest_frame.get_or_insert_with(|| (info, Vec::new()));
                    *stored_info = info;
                    image.pixels().clone_into(pixels);
                }
            }
            controls.uploads.clear();
        }
        if !self.diagnostic_started && self.app.host.runtime.is_some() && self.app.host.is_idle() {
            self.diagnostic_started = true;
            if let Err(error) = self.start_diagnostic() {
                self.app.file_error = Some(error);
            }
        }
        let path = self.directory.join("request.json");
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let result = std::fs::remove_file(path)
            .map_err(|error| error.to_string())
            .and_then(|()| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
            .and_then(|request| self.execute(request, ctx, input));
        let reply = self.directory.join("reply.pending");
        if let Err(error) = std::fs::write(&reply, json!(result).to_string())
            .and_then(|()| std::fs::rename(reply, self.directory.join("reply.json")))
        {
            eprintln!("Native E2E response: {error}");
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        eframe::App::ui(&mut self.app, ui, frame);
        ui.ctx().request_repaint_after(Duration::from_millis(10));
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::App::save(&mut self.app, storage);
    }
}

pub(super) fn run(
    mut options: eframe::NativeOptions,
    mut arguments: impl Iterator<Item = OsString>,
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = PathBuf::from(arguments.next().ok_or("Missing Native E2E run directory")?);
    let mode = arguments
        .next()
        .and_then(|value| value.into_string().ok())
        .filter(|value| {
            matches!(
                value.as_str(),
                "library" | "diagnostic" | "workbench" | "xcopy-ndos" | "game-floppy"
            )
        })
        .ok_or("Expected a native E2E scenario")?;
    if arguments.next().is_some() || !directory.is_dir() {
        return Err("Expected an existing test profile directory and its launch mode".into());
    }
    options.persist_window = false;
    options.persistence_path = Some(directory.join("profile.ron"));
    gui::window_keyboard::run_native(
        "Native E2E",
        options,
        Box::new(move |cc| Ok(Box::new(NativeWindow::open(cc, directory, &mode)?))),
    )?;
    Ok(())
}
