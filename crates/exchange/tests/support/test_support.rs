//! Owned startup values for native integration fixtures.

#[cfg(feature = "native-test-observation")]
use crate::media::SourceImage;
#[cfg(feature = "native-test-observation")]
use crate::{
    commands::StorageFailure,
    machine_config::{DeviceKind, MachineConfig},
};
#[cfg(feature = "native-test-observation")]
use binary_fixture::LoadBinaryFixture;
#[cfg(feature = "native-test-observation")]
use debugger::DebuggerSession;
use machine_loop::A500State;

#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
#[path = "test_support/disk_write.rs"]
mod disk_write;
#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
pub use disk_write::indexed_sector_write;

#[cfg(feature = "native-test-observation")]
pub use crate::worker::machine::run_player_disk_scenario;

/// Build one detached recording for a native host-storage fixture.
#[cfg(feature = "native-test-observation")]
pub fn completed_track(
    mount: crate::commands::MountAccepted,
    sequence: u64,
    surface: usize,
    clock_hz: u32,
    packed_bits: Vec<u8>,
    exceptional_positions: Vec<u32>,
) -> crate::commands::CompletedTrack {
    let grid = config::floppy_geometry::SevenCckGrid::new(clock_hz);
    crate::commands::CompletedTrack {
        mount_id: mount.mount_id,
        binding: Some(mount.binding),
        sequence,
        drive: mount.drive,
        name: mount.disk_id.clone(),
        disk_id: mount.disk_id,
        surface,
        clock_hz,
        turn_cck: grid.turn_cck(),
        bit_count: grid.bit_count(),
        packed_bits,
        exceptional_positions,
    }
}

#[path = "test_support/input.rs"]
mod input;
pub use input::{MouseObservation, PortInputs};
#[path = "test_support/player_media.rs"]
mod player_media;
pub use player_media::{
    DiskDmaObservation, DriveObservation, PictureObservation, TestMediaSources, TestSave,
};

#[path = "../../../debugger/tests/support/binary_fixture.rs"]
pub(crate) mod binary_fixture;
pub(crate) mod drive_activity_fixture;
#[cfg(feature = "native-test-observation")]
pub use drive_activity_fixture::DriveActivityFixture;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod player_restore_owner;

#[derive(Debug, Default)]
#[cfg(feature = "native-test-observation")]
pub struct NativeFixture {
    contents: Vec<(u32, Vec<u8>)>,
    d_registers: Vec<(usize, u32)>,
    program: Option<(u32, Vec<u8>)>,
    drive_activity: Option<DriveActivityFixture>,
    kickstart: Option<SourceImage>,
    retired_instructions: Option<u64>,
    ports: Option<[DeviceKind; 2]>,
    fatal_instruction_read: bool,
    duplicate_chip_read: bool,
    picture_color: Option<u32>,
    picture_pixels: Option<([usize; 2], Vec<u32>)>,
    monitor_pattern: Option<bool>,
    storage_reports: Vec<StorageFailure>,
    #[cfg(feature = "fps-benchmark")]
    floppy_write_gate_open: bool,
}

#[cfg(feature = "native-test-observation")]
impl NativeFixture {
    /// Loads the program and primes the CPU at its first instruction.
    pub fn program(mut self, address: u32, bytes: &[u8]) -> Self {
        self.program = Some((address, bytes.to_vec()));
        self
    }

    /// Loads data before the program's first instruction is fetched.
    pub fn memory(mut self, address: u32, bytes: &[u8]) -> Self {
        self.contents.push((address, bytes.to_vec()));
        self
    }

    pub fn kickstart(mut self, image: SourceImage) -> Self {
        self.kickstart = Some(image);
        self
    }

    pub fn data_register(mut self, register: usize, value: u32) -> Self {
        self.d_registers.push((register, value));
        self
    }

    pub fn retired_instructions(mut self, count: u64) -> Self {
        self.retired_instructions = Some(count);
        self
    }

    pub fn ports(mut self, ports: [DeviceKind; 2]) -> Self {
        self.ports = Some(ports);
        self
    }

    /// Makes the next chip-memory instruction fetch report a fatal invariant.
    pub fn fail_instruction_read(mut self) -> Self {
        self.fatal_instruction_read = true;
        self
    }

    /// Performs two chip accesses in the same bus operation to trigger the timing invariant.
    pub fn duplicate_chip_read(mut self) -> Self {
        self.duplicate_chip_read = true;
        self
    }

    /// Sets the existing raster's pixels before the machine performs any drawing.
    pub fn picture_color(mut self, argb: u32) -> Self {
        self.picture_color = Some(argb);
        self
    }

    /// Copies the test's row-major ARGB pixels into the initial raster.
    pub fn picture_pixels(mut self, width: usize, height: usize, pixels: Vec<u32>) -> Self {
        self.picture_pixels = Some(([width, height], pixels));
        self
    }

    /// Sets up the monitor's borders and alternating rows after two fields.
    pub fn monitor_pattern(mut self, interlaced: bool) -> Self {
        self.monitor_pattern = Some(interlaced);
        self
    }

    /// Seeds attributed messages for host storage reporting tests.
    pub fn with_storage_reports(
        mut self,
        failures: impl IntoIterator<Item = StorageFailure>,
    ) -> Self {
        self.storage_reports.extend(failures);
        self
    }

    #[cfg(feature = "fps-benchmark")]
    pub fn with_floppy_write_gate_open(mut self, open: bool) -> Self {
        self.floppy_write_gate_open = open;
        self
    }

    pub(crate) fn build(
        self,
        config: MachineConfig,
    ) -> Result<(DebuggerSession, Vec<StorageFailure>), String> {
        let mut session = DebuggerSession::from_config(config.into_core());
        if let Some(image) = self.kickstart {
            save_state::machine::install_rom(
                &mut session.machine,
                &mut session.sources,
                image.into_core(),
            )
            .map_err(|error| error.to_string())?;
        }
        for (address, bytes) in self.contents {
            session
                .load_binary(address, &bytes, false)
                .map_err(|error| error.to_string())?;
        }
        if let Some((address, bytes)) = self.program {
            session
                .load_binary(address, &bytes, true)
                .map_err(|error| error.to_string())?;
        }
        if let Some(fixture) = self.drive_activity {
            fixture.prepare(&mut session)?;
        }
        for (register, value) in self.d_registers {
            if register >= crate::inspection::REGISTER_COUNT {
                return Err("Invalid fixture data register index".into());
            }
            session.machine.cpu.state.set_d_long(register, value);
        }
        if let Some(count) = self.retired_instructions {
            session.machine.instructions = count;
        }
        if let Some(ports) = self.ports {
            save_state::machine::reconcile_ports(
                &mut session.machine,
                ports.map(DeviceKind::into_core),
            );
        }
        if self.fatal_instruction_read {
            session.machine.physical_memory.bank_map[0].read_word = fail_read;
        }
        if self.duplicate_chip_read {
            session.machine.physical_memory.bank_map[0].read_word = read_chip_twice;
        }
        if let Some(color) = self.picture_color {
            session
                .machine
                .denise
                .frame_builder
                .frame_buffer_mut()
                .fill(color);
        }
        if let Some(([width, height], pixels)) = self.picture_pixels {
            let frame = &mut session.machine.denise.frame_builder;
            let stride = frame.row_stride();
            if width == 0
                || width > frame.width as usize
                || height > frame.height as usize
                || pixels.len() != width * height
            {
                return Err("The fixture picture does not fit the initial raster".into());
            }
            for (row, source) in frame
                .frame_buffer_mut()
                .chunks_mut(stride)
                .zip(pixels.chunks(width))
            {
                row[..width].copy_from_slice(source);
            }
        }
        if let Some(interlaced) = self.monitor_pattern {
            prepare_monitor_pattern(&mut session, config.video, interlaced);
        }
        #[cfg(feature = "fps-benchmark")]
        {
            session.machine.paula.pins.disk_write_enable = self.floppy_write_gate_open;
        }
        Ok((session, self.storage_reports))
    }
}

#[cfg(feature = "native-test-observation")]
fn prepare_monitor_pattern(
    session: &mut DebuggerSession,
    standard: crate::machine_config::VideoStandard,
    interlaced: bool,
) {
    let (lines, blanks, ccks) = match standard {
        crate::machine_config::VideoStandard::Pal => (313, 26, 227),
        crate::machine_config::VideoStandard::Ntsc => (263, 21, 228),
    };
    let denise = &mut session.machine.denise;
    denise.bplcon0 = (if interlaced { 4 } else { 0 }).into();
    for _ in 0..2 {
        for line in 0..lines {
            if line == 0 {
                denise.strobe_strequ();
            } else if line < blanks {
                denise.strobe_strvbl();
            } else {
                denise.strobe_strhor();
            }
            for _ in 0..ccks {
                denise.step_cck();
            }
        }
    }
    denise.strobe_strequ();
    for _ in 0..19 {
        denise.step_cck();
    }
    let frame = &mut denise.frame_builder;
    let stride = frame.row_stride();
    let height = frame.height as usize;
    frame.frame_buffer_mut().fill(0xff00ff00);
    for (y, pixels) in frame
        .frame_buffer_mut()
        .chunks_exact_mut(stride)
        .take(height)
        .enumerate()
    {
        pixels.fill(if y % 2 == 0 { 0xff0000ff } else { 0xffff0000 });
        pixels[0] = 0xffffffff;
        pixels[719] = 0xffffffff;
    }
}

#[cfg(feature = "native-test-observation")]
fn fail_read(_: &mut physical_memory::PhysicalMemory, _: u32) -> physical_memory::BusResult<u16> {
    config::fatal_emulation_error(format_args!("Injected internal invariant for GUI shutdown"));
}

#[cfg(feature = "native-test-observation")]
fn read_chip_twice(
    memory: &mut physical_memory::PhysicalMemory,
    address: u32,
) -> physical_memory::BusResult<u16> {
    use config::chip_ram::ChipRamAccess;
    memory.read_chip_word(address);
    physical_memory::BusResult::Ready(memory.read_chip_word(address))
}

/// A detached state for comparing exact results in native integration tests.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineObservation(Box<A500State>);

impl MachineObservation {
    pub(crate) fn new(state: A500State) -> Self {
        Self(Box::new(state))
    }

    pub fn cpu(&self) -> crate::inspection::CpuInspection {
        crate::inspection::CpuInspection::capture(&self.0.cpu)
    }

    pub fn cck(&self) -> u64 {
        self.0.cck
    }

    pub fn beam_position(&self) -> (u16, u16) {
        (self.0.agnus.hpos, self.0.agnus.vpos)
    }

    pub fn field_finished(&self) -> bool {
        self.0.denise.frame_cursor.field_finished
    }

    pub fn frame_matches(&self, before: &Self) -> bool {
        self.0.denise.frame_builder == before.0.denise.frame_builder
    }

    pub fn memory_matches(&self, before: &Self) -> bool {
        self.0.physical_memory == before.0.physical_memory
    }

    pub fn resident_memory_matches(&self, before: &Self) -> bool {
        self.0.physical_memory.storage() == before.0.physical_memory.storage()
    }

    pub fn same_except_attached_port_states(&self, other: &Self) -> bool {
        let mut expected = other.0.clone();
        expected.game_ports.state.port1 = self.0.game_ports.state.port1;
        expected.game_ports.state.port2 = self.0.game_ports.state.port2;
        self.0 == expected
    }

    pub fn memory_byte(&self, address: u32) -> u8 {
        self.0
            .physical_memory
            .read_byte_debug(address & physical_memory::MASK_PHYSICAL_ADDRESS)
    }

    pub fn memory_word(&self, address: u32) -> u16 {
        self.0
            .physical_memory
            .read_word_debug(address & physical_memory::MASK_PHYSICAL_ADDRESS)
    }

    pub fn save_with_game(bytes: &[u8], game_id: String) -> Result<String, String> {
        let mut save =
            save_state::SaveState::from_bytes(bytes).map_err(|error| error.to_string())?;
        save.header.association.game_id = Some(game_id);
        save.to_json().map_err(|error| error.to_string())
    }
}
