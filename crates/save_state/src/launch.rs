//! Atomic host launch preparation, outside CCK execution.

use crate::{MediaSources, SourceImage};
use machine_loop::config::{A500Config, FLOPPY_DRIVE_COUNT};
use machine_loop::floppy::FloppyDisk;
use machine_loop::game_ports::{Joystick, Mouse, PortDevice};
use machine_loop::A500Machine;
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
    pub disks: [Option<Vec<u8>>; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug)]
pub struct PreparedMachine {
    pub machine: Box<A500Machine>,
    pub sources: MediaSources,
}

impl MachineSetup {
    /// Construction and all image preparation succeed before a live owner changes.
    pub fn prepare(self) -> Result<PreparedMachine, String> {
        self.prepare_with_disk_names(&Default::default())
    }

    /// Include the player's disk label and drive in errors from image preparation.
    pub fn prepare_with_disk_names(
        self,
        disk_names: &[Option<String>; FLOPPY_DRIVE_COUNT],
    ) -> Result<PreparedMachine, String> {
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
        for (drive, bytes) in self.disks.into_iter().enumerate() {
            let disk = bytes
                .map(|bytes| prepare_disk(SourceImage { name: None, bytes }))
                .transpose()
                .map_err(|error| match &disk_names[drive] {
                    Some(name) => {
                        format!("Startup disk {name} for DF{drive} is an unsupported ADF: {error}")
                    }
                    None => error,
                })?;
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

/// Validated tracks and the corresponding source for subsequent player saves.
#[derive(Debug)]
pub struct PreparedDisk {
    medium: FloppyDisk,
    source: SourceImage,
}

pub fn prepare_disk(source: SourceImage) -> Result<PreparedDisk, String> {
    let medium = FloppyDisk::from_adf(&source.bytes)?;
    Ok(PreparedDisk { medium, source })
}

pub fn mount(
    machine: &mut A500Machine,
    sources: &mut MediaSources,
    drive: usize,
    bytes: Option<&[u8]>,
) -> Result<(), String> {
    mount_with_name(machine, sources, drive, bytes, None)
}

/// Mounts an ADF and records the frontend's source locator for file saves.
pub fn mount_with_name(
    machine: &mut A500Machine,
    sources: &mut MediaSources,
    index: usize,
    bytes: Option<&[u8]>,
    locator: Option<&str>,
) -> Result<(), String> {
    let disk = bytes
        .map(|bytes| {
            prepare_disk(SourceImage {
                name: locator.map(str::to_owned),
                bytes: bytes.to_vec(),
            })
        })
        .transpose()?;
    mount_prepared(machine, sources, index, disk)
}

/// Install a validated medium after preparation of the whole startup assignment.
pub fn mount_prepared(
    machine: &mut A500Machine,
    sources: &mut MediaSources,
    index: usize,
    disk: Option<PreparedDisk>,
) -> Result<(), String> {
    if index >= FLOPPY_DRIVE_COUNT {
        return Err("Invalid drive number".into());
    }
    if !machine.floppy.drive(index).connected {
        return if disk.is_some() {
            Err("Drive is disconnected; edit the configuration".into())
        } else {
            Ok(())
        };
    }
    machine.floppy.finish_floppy_recording(index);
    let (medium, source) = disk.map(|disk| (disk.medium, disk.source)).unzip();
    {
        let mut drive = machine.floppy.drive_mut(index);
        let write_protected = drive.write_protected;
        drive.replace_disk(medium);
        drive.write_protected = write_protected;
    }
    sources.disks[index] = source;
    let recipients = machine
        .floppy
        .disk_activity_recipients(machine.cia_b.port_b_output_pins());
    machine.paula.disk_activity.set_recipients(recipients);
    Ok(())
}

#[derive(Debug)]
pub struct StartupDisk {
    pub id: String,
    pub bytes: Option<Vec<u8>>,
    pub name: Option<String>,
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
