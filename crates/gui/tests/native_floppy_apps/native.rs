use super::{common, Case, Phase};
use egui::{accesskit::Role, Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::{
    kittest::{NodeT, Queryable},
    Harness,
};
use gui::host_commands::{
    DiskFile, DriveStatus, HostCommand, HostObservation, HostReply, HostValue,
};
use gui::keyboard_input::{receive_key, receive_pointer_press};
use gui::player::PlayerScreen;
use gui::EmulatorApp;
use save_state::launch::DeviceKind;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const KICKSTART_REFERENCE: &str = "kickstarts/kickstart.rom";
const KICKSTART_LABEL: &str = "Kickstart 1.3 rev 34.5 (A500/A1000/A2000) (kickstart.rom)";
const HOST_WAIT: Duration = Duration::from_secs(10);

// Colored samples within the guest's arrow, relative to its top-left hotspot.
// Each PAL low-resolution sample occupies two framebuffer columns and rows.
const WORKBENCH_POINTER: [(usize, usize, u32); 7] = [
    (0, 2, 0x000000),
    (2, 2, 0xaabbcc),
    (10, 2, 0xaabbcc),
    (2, 4, 0xdd2222),
    (8, 4, 0xdd2222),
    (4, 6, 0xdd2222),
    (14, 16, 0xdd2222),
];
const XCOPY_POINTER: [(usize, usize, u32); 7] = [
    (0, 0, 0x0099ee),
    (8, 0, 0x0099ee),
    (0, 2, 0x0044bb),
    (2, 2, 0x0077dd),
    (6, 4, 0x0099ee),
    (6, 8, 0x0077dd),
    (10, 16, 0x0044bb),
];

#[derive(Default)]
struct Profile(HashMap<String, String>);

impl eframe::Storage for Profile {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

pub(super) struct GuestFrame {
    pub width: usize,
    pub height: usize,
    pub field: u64,
    pub pixels: Vec<u32>,
}

pub(super) struct NativeApp {
    harness: Harness<'static, EmulatorApp>,
    frame: Option<GuestFrame>,
    pointer_samples: &'static [(usize, usize, u32)],
}

impl NativeApp {
    pub(super) fn new(case: &Case, phase: Phase) -> Result<Self, String> {
        let profile_path = case.directory.join("profile.json");
        let profile = if phase == Phase::ColdBoot {
            let bytes = fs::read(&profile_path).map_err(|error| {
                format!("Open saved profile {}: {error}", profile_path.display())
            })?;
            Profile(serde_json::from_slice(&bytes).map_err(|error| error.to_string())?)
        } else {
            Profile::default()
        };
        let context = egui::Context::default();
        let mut creation = eframe::CreationContext::_new_kittest(context);
        creation.storage = Some(&profile);
        let mut kickstart =
            (phase != Phase::ColdBoot).then(|| case.directory.join("kickstart.rom"));
        let app = EmulatorApp::with_native_file_picker(&creation, move |_| {
            assert!(kickstart.is_some(), "Unexpected open-file dialog");
            kickstart.take()
        });
        let harness = Harness::builder()
            .with_size(egui::vec2(1366.0, 900.0))
            .renderer(common::TextureUploads)
            .build_ui_state(common::show_full_viewport, app);
        Ok(Self {
            harness,
            frame: None,
            pointer_samples: if case.name == "workbench" {
                &WORKBENCH_POINTER
            } else {
                &XCOPY_POINTER
            },
        })
    }

    pub(super) fn start(&mut self, case: &Case, phase: Phase) -> Result<(), String> {
        self.step();
        let library = case.directory.join("library");
        if phase != Phase::ColdBoot {
            println!("Opening a new library and importing Kickstart through Add Kickstart");
            fs::create_dir(&library)
                .map_err(|error| format!("Create library {}: {error}", library.display()))?;
            common::select_library(&mut self.harness, &library);
            self.frontend_button("Configurations");
            common::settle_harness(&mut self.harness);
            self.frontend_button("Add Kickstart");
            self.wait_for_app("Kickstart import", |app| {
                app.file_history().rom_picker_directory() == Some(case.directory.as_path())
            })?;
            let managed = fs::read(library.join(KICKSTART_REFERENCE))
                .map_err(|error| format!("Read managed Kickstart: {error}"))?;
            let supplied = fs::read(case.directory.join("kickstart.rom"))
                .map_err(|error| error.to_string())?;
            if managed != supplied {
                return Err("The managed Kickstart differs from the validated ROM".into());
            }
            self.harness
                .get_by_role_and_label(Role::ComboBox, "Kickstart")
                .click();
            common::settle_harness(&mut self.harness);
            self.harness
                .get_by_role_and_label(Role::Button, KICKSTART_LABEL)
                .click();
            common::settle_harness(&mut self.harness);
            for label in ["DF1: connected", "DF2: connected"] {
                self.harness
                    .get_by_role_and_label(Role::CheckBox, label)
                    .click_accesskit();
                common::settle_harness(&mut self.harness);
            }
            if case.name == "workbench" {
                // The default keyboard joystick consumes X, which Shell needs for .txt.
                self.harness.get_by_value("Joystick").click();
                common::settle_harness(&mut self.harness);
                self.harness
                    .get_by_role_and_label(Role::Button, "Disconnected")
                    .click();
                common::settle_harness(&mut self.harness);
            }
            self.frontend_button("Save");
            self.wait_for_app("Save named configuration", |app| {
                app.player.editor.is_none()
            })?;
            let mut profile = Profile::default();
            eframe::App::save(self.harness.state_mut(), &mut profile);
            let encoded = serde_json::to_vec(&profile.0).map_err(|error| error.to_string())?;
            fs::write(case.directory.join("profile.json"), encoded)
                .map_err(|error| error.to_string())?;
        }
        let app = self.harness.state();
        let profile = app
            .player
            .catalog
            .selected()
            .ok_or("No saved named configuration")?;
        if app.player.native.library_root.as_ref() != Some(&library)
            || profile.name != "Standard A500"
            || profile.launch.rom != KICKSTART_REFERENCE
            || profile.launch.drives != [true, true, true, false]
        {
            return Err(format!("Saved configuration did not select the managed Kickstart and required drives: {profile:?}"));
        }
        if case.name == "workbench" && profile.controls.ports[1].device != DeviceKind::Disconnected
        {
            return Err("The saved Workbench configuration still has a device on port 2".into());
        }
        let configuration = profile.id.clone();
        let startup = if case.name == "workbench" {
            [Some("boot.adf"), None, None, None]
        } else {
            [
                Some("boot.adf"),
                Some("source.adf"),
                Some("target.adf"),
                None,
            ]
        };
        if self.harness.state().player.screen != PlayerScreen::Library {
            self.frontend_button("Library");
        }
        let game_directory = library.join(&case.name);
        if phase == Phase::Copy {
            self.import_game(case, &configuration, &game_directory, startup)?;
        }
        self.wait_for_app("Discover the saved Library game", |app| {
            app.player.native.library.games.iter().any(|game| {
                game.manifest.title == case.name && game.manifest.configuration == configuration
            })
        })?;
        let game = self
            .harness
            .state()
            .player
            .native
            .library
            .games
            .iter()
            .find(|game| game.manifest.title == case.name)
            .cloned()
            .ok_or("Missing the saved Library game")?;
        if game
            .directory
            .canonicalize()
            .map_err(|error| error.to_string())?
            != game_directory
                .canonicalize()
                .map_err(|error| error.to_string())?
            || game.manifest.disks.len() != 3
            || game.manifest.initial_state.is_some()
        {
            return Err("The Library listing did not reopen the case's three managed disks".into());
        }
        if self.harness.state().player.native.selected_game.as_ref() != Some(&game.manifest.id) {
            self.frontend_button(&case.name);
        }
        println!(
            "Starting Library game {} with {KICKSTART_REFERENCE} and {startup:?}",
            case.name
        );
        self.wait_button("Start game")?;
        let generation = self.harness.state().host.status.generation;
        self.frontend_button("Start game");
        self.wait_for_app("Start Library game", |app| {
            app.player.screen == PlayerScreen::Session
                && app.host.status.running
                && app.host.status.generation == generation.wrapping_add(1)
        })?;
        let app = self.harness.state();
        if app
            .player
            .native
            .active_game
            .as_ref()
            .map(|active| &active.manifest)
            != Some(&game.manifest)
            || app
                .player
                .active_configuration
                .as_ref()
                .map(|selected| (selected.id.as_str(), selected.launch.rom.as_str()))
                != Some((configuration.as_str(), KICKSTART_REFERENCE))
        {
            return Err(
                "The running session did not start the saved game and configuration".into(),
            );
        }
        if case.name == "workbench" && app.host.status.ports[1] != DeviceKind::Disconnected {
            return Err("The running Workbench session still has a device on port 2".into());
        }
        for (drive, filename) in startup.iter().enumerate() {
            let status = app.host.status.drives[drive];
            let assigned = app.player.mounted[drive].as_ref();
            let expected_file = filename
                .map(|name| game_directory.join("disks").join(name).canonicalize())
                .transpose()
                .map_err(|error| error.to_string())?;
            let actual_file = Self::resolved_disk_path(Self::mounted_file(app, drive))?;
            if status.connected != (drive < 3)
                || status.inserted != filename.is_some()
                || (status.connected && !status.read_only)
                || assigned != game.manifest.mounted[drive].as_ref()
                || actual_file != expected_file
            {
                return Err(format!(
                    "DF{drive} did not start with the expected protected Library media. Status: {status:?}, mounted ID: {assigned:?}, file: {actual_file:?}, expected file: {expected_file:?}"
                ));
            }
        }
        Ok(())
    }

    fn import_game(
        &mut self,
        case: &Case,
        configuration: &str,
        game_directory: &Path,
        startup: [Option<&str>; 4],
    ) -> Result<(), String> {
        self.wait_button("Add game")?;
        self.frontend_button("Add game");
        self.wait_for_app("Open the game draft", |app| {
            app.player.native.library_editor.is_some()
        })?;
        let draft = self
            .harness
            .state_mut()
            .player
            .native
            .library_editor
            .as_mut()
            .ok_or("Missing the new game draft")?;
        draft.name.clone_from(&case.name);
        if draft.configuration != configuration {
            return Err("The game draft did not select the saved configuration".into());
        }
        let paths = ["boot.adf", "source.adf", "target.adf"].map(|name| case.directory.join(name));
        let issues = draft.add_disks(&paths);
        if !issues.is_empty() {
            return Err(issues.join("\n"));
        }
        for (drive, filename) in startup.iter().enumerate() {
            if let Some(filename) = filename {
                let disk = draft
                    .startup_choices()
                    .find_map(|(disk, name)| (name == *filename).then_some(disk))
                    .ok_or_else(|| format!("Missing {filename} from the game draft"))?;
                draft.select_startup_disk(drive, Some(disk));
            }
        }
        self.wait_button("Save game")?;
        self.frontend_button("Save game");
        self.wait_for_app("Save the game", |app| {
            app.player.native.library_editor.is_none()
        })?;
        for original in paths {
            let name = original
                .file_name()
                .ok_or("Missing original ADF filename")?;
            let managed = game_directory.join("disks").join(name);
            if fs::read(&managed).map_err(|error| error.to_string())?
                != fs::read(&original).map_err(|error| error.to_string())?
            {
                return Err(format!(
                    "The imported disk differs from {}",
                    original.display()
                ));
            }
        }
        Ok(())
    }

    fn mounted_file(app: &EmulatorApp, drive: usize) -> Option<&DiskFile> {
        let id = app.player.mounted[drive].as_ref()?;
        app.player
            .disks
            .iter()
            .find(|disk| &disk.id == id)?
            .file
            .as_ref()
    }

    fn resolved_disk_path(file: Option<&DiskFile>) -> Result<Option<PathBuf>, String> {
        file.map(|DiskFile::Native(path)| path.canonicalize())
            .transpose()
            .map_err(|error| error.to_string())
    }

    fn wait_button(&mut self, label: &str) -> Result<(), String> {
        let deadline = Instant::now() + HOST_WAIT;
        loop {
            self.step();
            self.check_frontend()?;
            if self
                .harness
                .query_by_role_and_label(Role::Button, label)
                .is_some_and(|button| !button.accesskit_node().is_disabled())
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("{label} did not become available"));
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    fn select_drive_disk(&mut self, drive: usize, menu_label: &str) -> Result<(), String> {
        self.step();
        let label = format!("DF{drive}:");
        // The session draws a disk control to the right of the drive label.
        let row = self
            .harness
            .query_all_by_value(&label)
            .find(|node| node.accesskit_node().role() == Role::Label)
            .and_then(|node| node.accesskit_node().bounding_box())
            .ok_or_else(|| format!("Missing {label} disk selection row"))?;
        self.harness
            .query_all_by_role(Role::ComboBox)
            .find(|node| {
                node.accesskit_node().bounding_box().is_some_and(|bounds| {
                    bounds.x0 >= row.x1 && bounds.y0 < row.y1 && bounds.y1 > row.y0
                })
            })
            .ok_or_else(|| format!("Missing {label} disk selection control"))?
            .click();
        let deadline = Instant::now() + HOST_WAIT;
        loop {
            self.step();
            if let Some(choice) = self.harness.query_by_label(menu_label) {
                choice.click();
                self.step();
                return self.check_frontend();
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "Missing {menu_label:?} in the {label} disk selection menu"
                ));
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    pub(super) fn mount_protected_disk(
        &mut self,
        drive: usize,
        filename: &str,
    ) -> Result<(), String> {
        let app = self.harness.state();
        let game = app
            .player
            .native
            .active_game
            .as_ref()
            .ok_or("No active Library game")?;
        let path = game
            .directory
            .join("disks")
            .join(filename)
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let before = app.host.status;
        if before.drives[drive].inserted || !before.drives[drive].connected {
            return Err(format!("Expected DF{drive} to be connected and empty"));
        }
        let (index, disk) = app
            .player
            .disks
            .iter()
            .enumerate()
            .find(|(_, disk)| {
                Self::resolved_disk_path(disk.file.as_ref())
                    .is_ok_and(|candidate| candidate.as_ref() == Some(&path))
            })
            .ok_or_else(|| {
                format!(
                    "File-backed disk {} is unavailable for DF{drive}",
                    path.display()
                )
            })?;
        let id = disk.id.clone();
        let menu_label = format!("{} - {}", index + 1, disk.label);
        println!("Inserting {} into running DF{drive}", path.display());
        self.select_drive_disk(drive, &menu_label)?;
        self.wait_for_app(
            &format!("DF{drive} acknowledged protected insertion"),
            |app| {
                let status = app.host.status.drives[drive];
                app.player.mounted[drive].as_deref() == Some(&id)
                    && Self::resolved_disk_path(Self::mounted_file(app, drive))
                        .is_ok_and(|candidate| candidate.as_ref() == Some(&path))
                    && status.inserted
                    && status.read_only
                    && !status.write_failed
            },
        )?;
        let status = self.harness.state().host.status;
        if !status.running
            || status.generation != before.generation
            || status.drive_reset_sequence != before.drive_reset_sequence
        {
            return Err(format!(
                "Mounting DF{drive} stopped or reset the running guest"
            ));
        }
        Ok(())
    }

    fn frontend_button(&self, label: &str) {
        let button = self.harness.get_by_role_and_label(Role::Button, label);
        assert!(
            !button.accesskit_node().is_disabled(),
            "{label} is disabled"
        );
        button.click_accesskit();
    }

    fn step(&mut self) {
        self.harness.step();
        let uploads = common::TextureUploads::take();
        let Some(info) = self
            .harness
            .state()
            .host
            .presented
            .filter(|info| info.complete)
        else {
            return;
        };
        for (_, delta) in uploads {
            let egui::ImageData::Color(image) = delta.image;
            if delta.pos.is_none() && image.resolution() == [info.width, info.height] {
                let pixels = image
                    .pixels()
                    .iter()
                    .map(|pixel| u32::from_be_bytes([pixel.a(), pixel.r(), pixel.g(), pixel.b()]))
                    .collect();
                self.frame = Some(GuestFrame {
                    width: info.width,
                    height: info.height,
                    field: info.field_number,
                    pixels,
                });
            }
        }
    }

    fn check_frontend(&self) -> Result<(), String> {
        if let Some(error) = &self.harness.state().file_error {
            return Err(error.clone());
        }
        let status = &self.harness.state().host.status;
        if status.shutdown || status.halted {
            return Err(format!(
                "Machine owner stopped at field {}",
                status.field_number
            ));
        }
        Ok(())
    }

    fn wait_for_app(
        &mut self,
        stage: &str,
        predicate: impl Fn(&EmulatorApp) -> bool,
    ) -> Result<(), String> {
        let deadline = Instant::now() + HOST_WAIT;
        loop {
            self.step();
            self.check_frontend()
                .map_err(|error| format!("{stage}: {error}"))?;
            if predicate(self.harness.state()) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "{stage}: the native app did not reach the expected state"
                ));
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    pub(super) fn wait_for(
        &mut self,
        stage: &str,
        timeout: Duration,
        mut predicate: impl FnMut(&GuestFrame) -> bool,
    ) -> Result<(), String> {
        println!("Waiting for {stage}");
        let deadline = Instant::now() + timeout;
        let mut previous = None;
        loop {
            self.step();
            self.check_frontend()
                .map_err(|error| format!("{stage}: {error}"))?;
            if let Some(frame) = &self.frame {
                if previous != Some(frame.field) && predicate(frame) {
                    println!("Observed {stage} at field {}", frame.field);
                    return Ok(());
                }
                previous = Some(frame.field);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "{stage}: timed out. Last completed field: {previous:?}"
                ));
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    pub(super) fn ticks(&mut self, duration: Duration) -> Result<(), String> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            self.step();
            self.check_frontend()?;
            thread::sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    pub(super) fn frame(&self) -> Option<&GuestFrame> {
        self.frame.as_ref()
    }

    pub(super) fn save_frame(&self, path: &Path) -> Result<(), String> {
        let frame = self.frame().ok_or("No completed guest framebuffer")?;
        let rgba: Vec<_> = frame
            .pixels
            .iter()
            .flat_map(|value| {
                let [a, r, g, b] = value.to_be_bytes();
                [r, g, b, a]
            })
            .collect();
        image::save_buffer(
            path,
            &rgba,
            frame.width as u32,
            frame.height as u32,
            image::ColorType::Rgba8,
        )
        .map_err(|error| format!("Save {}: {error}", path.display()))
    }

    pub(super) fn set_writable(&mut self, drive: usize) -> Result<(), String> {
        let label = format!("DF{drive}:");
        let choices: Vec<_> = self
            .harness
            .query_all_by_role_and_label(Role::CheckBox, &label)
            .collect();
        if choices.len() != 1 {
            return Err(format!(
                "Expected one DF{drive} Read only checkbox, found {}",
                choices.len()
            ));
        }
        let checkbox = &choices[0];
        if checkbox.accesskit_node().is_disabled() {
            return Err(format!("DF{drive} Read only checkbox is disabled"));
        }
        checkbox.click_accesskit();
        drop(choices);
        self.wait_for_app(&format!("DF{drive} write enabled"), |app| {
            let status = app.host.status.drives[drive];
            status.inserted && !status.read_only && status.write_access && !status.write_failed
        })?;
        if self
            .harness
            .state()
            .host
            .status
            .drives
            .iter()
            .enumerate()
            .any(|(other, status)| other != drive && status.inserted && !status.read_only)
        {
            return Err(format!(
                "Clearing DF{drive} write protection also unlocked another disk"
            ));
        }
        Ok(())
    }

    pub(super) fn log_drive_protection(&mut self, drive: usize, stage: &str) {
        let reply = self.observe_machine();
        println!(
            "{stage}: host DF{drive} at field {}: {:?}",
            reply.status.field_number, reply.status.drives[drive]
        );
        let state = match reply.value {
            Ok(HostValue::MachineState(state)) => state,
            other => {
                println!("{stage}: failed to observe machine state: {other:?}");
                return;
            }
        };
        let disk = &state.floppy.drives[drive];
        let selected = state.floppy.drives.each_ref().map(|unit| unit.selected);
        let cia_pa3_high = state.cia_a.pins.port_a_input & 0x08 != 0;
        let drive_sense_high = state.floppy.sample_ciaa_port_a_inputs() & 0x08 != 0;
        println!(
            "{stage}: machine DF{drive} at CCK {}: inserted={}, write_protected={}, disk_change={}, selected drives={selected:?}, CIA-A PA3 high={cia_pa3_high}, floppy write-protect sense high={drive_sense_high}",
            state.cck, disk.disk_inserted, disk.write_protected, disk.disk_change_flip_flop
        );
    }

    pub(super) fn read_only(&self, drive: usize) -> bool {
        self.harness.state().host.status.drives[drive].read_only
    }

    pub(super) fn close(&mut self) -> Result<(), String> {
        let viewport = self
            .harness
            .input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default();
        viewport.events.push(egui::ViewportEvent::Close);
        let deadline = Instant::now() + HOST_WAIT;
        loop {
            self.step();
            let app = self.harness.state();
            if let Some(error) = &app.file_error {
                return Err(format!("Close the native session: {error}"));
            }
            if app.host.status.shutdown {
                println!("Native session acknowledged shutdown");
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("Close the native session: the machine owner did not shut down".into());
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    pub(super) fn verify_mounted_copy(
        &mut self,
        case: &Case,
        drive: usize,
        protected: bool,
    ) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(45);
        self.step();
        self.check_copy_target(case, drive, protected)?;
        loop {
            let comparison = case.verify(protected);
            self.step();
            let status = self
                .check_copy_target(case, drive, protected)
                .map_err(|error| format!("{error}\nLast independent comparison: {comparison:?}"))?;
            let last_error = match comparison {
                Ok(()) => {
                    println!(
                        "Independent comparison passed while DF{drive} was mounted: {status:?}"
                    );
                    return Ok(());
                }
                Err(error) if protected => return Err(error),
                Err(error) => error,
            };
            let remaining = deadline.saturating_duration_since(Instant::now());
            self.ticks(remaining.min(Duration::from_secs(1))).map_err(|error| {
                let status = self.harness.state().host.status.drives[drive];
                format!("{error}\nDF{drive} after comparison: {status:?}\nLast independent comparison: {last_error}")
            })?;
            let status = self
                .check_copy_target(case, drive, protected)
                .map_err(|error| format!("{error}\nLast independent comparison: {last_error}"))?;
            if Instant::now() >= deadline {
                return Err(format!(
                    "DF{drive} did not publish the expected copy within the verification window. Last drive status: {status:?}\n{last_error}"
                ));
            }
        }
    }

    fn check_copy_target(
        &self,
        case: &Case,
        drive: usize,
        protected: bool,
    ) -> Result<DriveStatus, String> {
        let app = self.harness.state();
        let target = case
            .directory
            .join("library")
            .join(&case.name)
            .join("disks")
            .join("target.adf");
        let mounted = Self::resolved_disk_path(Self::mounted_file(app, drive))?;
        if mounted != Some(target.canonicalize().map_err(|error| error.to_string())?) {
            return Err(format!(
                "DF{drive} does not contain the managed copy target"
            ));
        }
        let host = &app.host;
        let status = host.status.drives[drive];
        if !status.connected
            || !status.inserted
            || status.read_only != protected
            || (!protected && !status.write_access)
            || status.write_failed
            || status.write_conflict
        {
            let error = host
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.disk_write_error(drive));
            return Err(format!(
                "DF{drive} could not be verified as a mounted copy target: {status:?} {error:?}"
            ));
        }
        self.check_frontend()
            .map_err(|error| format!("{error}\nDF{drive}: {status:?}"))?;
        Ok(status)
    }

    fn button_event(&mut self, position: Pos2, pressed: bool) {
        if pressed {
            receive_pointer_press(&self.harness.ctx, position);
        }
        self.harness.event(Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        self.step();
    }

    fn capture_position(&self) -> Result<Pos2, String> {
        let id = egui::Id::unique("game-screen-input");
        self.harness
            .ctx
            .read_response(id)
            .map(|response| response.rect.center())
            .ok_or_else(|| "Amiga screen is not available for pointer capture".into())
    }

    pub(super) fn calibrate_pointer(&mut self) -> Result<(), String> {
        if self.harness.state().player.captured {
            return Ok(());
        }
        let position = self.capture_position()?;
        self.harness.event(Event::PointerMoved(position));
        self.step();
        self.button_event(position, true);
        self.button_event(position, false);
        self.wait_for_app("Capture pointer in Amiga screen", |app| app.player.captured)
    }

    fn observe_machine(&mut self) -> HostReply {
        common::settle_harness(&mut self.harness);
        common::idle_command(
            self.harness.state_mut(),
            HostCommand::Observe(HostObservation::MachineState),
        )
    }

    fn pointer(&mut self) -> Result<(i32, i32), String> {
        let samples = self.pointer_samples;
        let mut point = None;
        self.wait_for("visible guest pointer", HOST_WAIT, |frame| {
            let mut candidates = (0..frame.height.saturating_sub(16))
                .step_by(2)
                .flat_map(|y| {
                    (0..frame.width.saturating_sub(14))
                        .step_by(2)
                        .map(move |x| (x, y))
                });
            point = candidates.find(|&(x, y)| {
                samples.iter().all(|&(dx, dy, rgb)| {
                    frame.pixels[(y + dy) * frame.width + x + dx] & 0x00ff_ffff == rgb
                })
            });
            point.is_some()
        })?;
        let (x, y) = point.ok_or("No guest pointer in the completed frame")?;
        Ok((x as i32, y as i32))
    }

    pub(super) fn move_pointer(&mut self, x: usize, y: usize) -> Result<(), String> {
        self.move_pointer_with_tolerance(x, y, 4).map(|_| ())
    }

    fn move_pointer_with_tolerance(
        &mut self,
        x: usize,
        y: usize,
        tolerance: i32,
    ) -> Result<(i32, i32), String> {
        self.calibrate_pointer()?;
        for _ in 0..16 {
            let (current_x, current_y) = self.pointer()?;
            let dx = x as i32 - current_x;
            let dy = y as i32 - current_y;
            if dx.abs() <= tolerance && dy.abs() <= tolerance {
                return Ok((current_x, current_y));
            }
            // The PAL framebuffer doubles the guest mouse raster on each axis.
            self.harness.event(Event::MouseMoved(egui::vec2(
                (dx / 2).clamp(-60, 60) as f32,
                (dy / 2).clamp(-60, 60) as f32,
            )));
            self.ticks(Duration::from_millis(80))?;
        }
        Err(format!(
            "Guest pointer did not reach ({x}, {y}). Sprite observed at {:?}",
            self.pointer()?
        ))
    }

    pub(super) fn click(&mut self, x: usize, y: usize) -> Result<(), String> {
        self.move_pointer(x, y)?;
        self.click_here()
    }

    pub(super) fn click_for_fields(
        &mut self,
        x: usize,
        y: usize,
        fields: u64,
    ) -> Result<u64, String> {
        // X-Copy's controls accept one PAL mouse step in either direction.
        let (cursor_x, cursor_y) = self.move_pointer_with_tolerance(x, y, 2)?;
        let position = self.capture_position()?;
        let aim_field = self
            .frame()
            .ok_or("Missing guest pointer framebuffer")?
            .field;
        println!(
            "Pressing guest mouse at ({cursor_x}, {cursor_y}) after completed field {aim_field}"
        );
        self.button_event(position, true);
        let pressed_at = self.frame().map_or(aim_field, |frame| frame.field);
        let held = self.wait_for(
            "guest fields with the pointer button held",
            HOST_WAIT,
            |frame| frame.field.saturating_sub(pressed_at) >= fields,
        );
        self.button_event(position, false);
        held?;
        let released_at = self
            .frame()
            .ok_or("Missing guest frame after mouse release")?
            .field;
        println!(
            "Released guest mouse at ({cursor_x}, {cursor_y}) with completed field {released_at}"
        );
        self.ticks(Duration::from_millis(30))?;
        Ok(released_at)
    }

    pub(super) fn double_click(&mut self, x: usize, y: usize) -> Result<(), String> {
        self.move_pointer(x, y)?;
        self.click_here()?;
        self.click_here()
    }

    fn click_here(&mut self) -> Result<(), String> {
        let position = self.capture_position()?;
        self.button_event(position, true);
        self.ticks(Duration::from_millis(30))?;
        self.button_event(position, false);
        self.ticks(Duration::from_millis(30))
    }

    fn physical_key(&mut self, physical: &str, pressed: bool) -> Result<(), String> {
        let generation = self.harness.state().host.status.generation;
        let _ = receive_key(
            &self.harness.ctx,
            common::keyboard::key(physical, pressed),
            Some(generation),
        );
        self.ticks(Duration::from_millis(35))
    }

    pub(super) fn key(&mut self, key: Key) -> Result<(), String> {
        self.tap(key.name(), false)
    }

    fn tap(&mut self, key: &str, shifted: bool) -> Result<(), String> {
        let position = if key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() {
            format!("Key{}", key.to_ascii_uppercase())
        } else if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() {
            format!("Digit{key}")
        } else {
            key.to_owned()
        };
        if shifted {
            self.physical_key("ShiftLeft", true)?;
        }
        self.physical_key(&position, true)?;
        self.physical_key(&position, false)?;
        if shifted {
            self.physical_key("ShiftLeft", false)?;
        }
        Ok(())
    }

    pub(super) fn type_command(&mut self, command: &str) -> Result<(), String> {
        println!("Typing AmigaDOS command {command:?}");
        for character in command.chars() {
            match character {
                ' ' => self.tap("Space", false)?,
                ':' => self.tap("Semicolon", true)?,
                '.' => self.tap("Period", false)?,
                '/' => self.tap("Slash", false)?,
                letter if letter.is_ascii_alphanumeric() => {
                    self.tap(&letter.to_string(), letter.is_ascii_uppercase())?
                }
                other => return Err(format!("Unsupported AmigaDOS command character {other:?}")),
            }
        }
        self.key(Key::Enter)
    }
}
