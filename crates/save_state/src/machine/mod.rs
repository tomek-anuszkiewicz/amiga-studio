//! Prepare machine startup and mount source images outside CCK execution.

mod mount;

use machine_loop::config::{A500Config, FLOPPY_DRIVE_COUNT};
use machine_loop::game_ports::{Joystick, Mouse, PortDevice};
use machine_loop::A500Machine;
pub use mount::{mount_prepared, PreparedDisk};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceKind {
    Disconnected,
    Mouse,
    Joystick,
}

#[derive(Debug)]
pub struct MachineSetup {
    pub config: A500Config,
    pub ports: [DeviceKind; 2],
    pub drives: [bool; FLOPPY_DRIVE_COUNT],
    pub rom: Vec<u8>,
    pub disks: [Option<PreparedDisk>; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug)]
pub struct PreparedMachine {
    pub machine: Box<A500Machine>,
    pub sources: MediaSources,
}

impl MachineSetup {
    /// Builds a detached machine with the complete prepared disk assignment.
    pub fn prepare(self) -> Result<PreparedMachine, String> {
        let mut machine = Box::new(A500Machine::new(self.config));
        let mut sources = MediaSources::default();
        install_rom(
            &mut machine,
            &mut sources,
            SourceImage {
                name: None,
                bytes: self.rom,
            },
        )
        .map_err(|error| error.to_string())?;
        reconcile_ports(&mut machine, self.ports);
        machine.floppy.set_connections(self.drives)?;
        for (drive, disk) in self.disks.into_iter().enumerate() {
            mount_prepared(&mut machine, &mut sources, drive, disk)?;
        }
        Ok(PreparedMachine { machine, sources })
    }
}

/// Replaces changed endpoints only; receiver registers and device phases stay local.
pub fn reconcile_ports(machine: &mut A500Machine, kinds: [DeviceKind; 2]) {
    let previous = port_kinds(&machine.game_ports);
    for (index, kind) in kinds.into_iter().enumerate() {
        if previous[index] != kind {
            if let Some(device) = machine.game_ports.device_mut(index) {
                *device = match kind {
                    DeviceKind::Disconnected => PortDevice::None,
                    DeviceKind::Mouse => PortDevice::Mouse(Mouse::new()),
                    DeviceKind::Joystick => PortDevice::Joystick(Joystick::new()),
                };
            }
        }
    }
}

pub fn port_kinds(ports: &machine_loop::game_ports::GamePorts) -> [DeviceKind; 2] {
    [&ports.state.port1, &ports.state.port2].map(|device| match device {
        PortDevice::None => DeviceKind::Disconnected,
        PortDevice::Mouse(_) => DeviceKind::Mouse,
        PortDevice::Joystick(_) => DeviceKind::Joystick,
    })
}

/// Install a complete Kickstart and record the source after validation.
pub fn install_rom(
    machine: &mut A500Machine,
    sources: &mut MediaSources,
    source: SourceImage,
) -> Result<(), machine_loop::physical_memory::KickstartSizeError> {
    machine.physical_memory.write_bytes_debug(
        machine_loop::config::address_map::KICKSTART_BASE,
        &source.bytes,
    )?;
    sources.rom = Some(source);
    machine.reset();
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceImage {
    /// ROM display label supplied by the frontend.
    pub name: Option<String>,
    pub bytes: Vec<u8>,
}

/// Identifies an available disk source without retaining its image or tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSource {
    /// A named source uses a locator. An anonymous source resolves by drive.
    pub locator: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaSources {
    pub rom: Option<SourceImage>,
    /// Available disk sources for capture, already validated by the caller.
    pub disks: [Option<DiskSource>; FLOPPY_DRIVE_COUNT],
}

impl MediaSources {
    pub fn name_images(
        &mut self,
        rom: Option<String>,
        disks: [Option<String>; FLOPPY_DRIVE_COUNT],
    ) {
        if let Some(source) = &mut self.rom {
            source.name = rom;
        }
        for (source, name) in self.disks.iter_mut().zip(disks) {
            if let Some(source) = source {
                source.locator = name;
            }
        }
    }
}

/// Current source media prepared for the video standard held in the save.
#[derive(Debug, Clone, Default)]
pub struct RestoreSources {
    pub rom: Option<SourceImage>,
    pub disks: [Option<PreparedDisk>; FLOPPY_DRIVE_COUNT],
}

impl RestoreSources {
    /// Capture metadata for the resolved sources before transferring their tracks.
    pub fn media_sources(&self) -> MediaSources {
        MediaSources {
            rom: self.rom.clone(),
            disks: self
                .disks
                .each_ref()
                .map(|disk| disk.as_ref().map(|disk| disk.source().clone())),
        }
    }
}
