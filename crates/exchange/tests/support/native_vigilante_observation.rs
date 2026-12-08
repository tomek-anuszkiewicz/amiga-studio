//! Read both RAM banks from the native game owner at its paused checkpoint.

use super::MachineOwner;
use crate::host_commands::ViewMode;
use config::{A500Config, VideoStandard};
use machine_loop::A500Machine;
use save_state::launch::{DeviceKind, MachineSetup};
use std::{fs, io, path::PathBuf};

#[derive(Debug)]
pub(super) struct Checkpoint {
    cck: u64,
    directory: PathBuf,
}

impl Checkpoint {
    fn capture(&self, machine: &A500Machine) -> io::Result<()> {
        if machine.running || machine.cck != self.cck {
            return Err(io::Error::other(
                "Vigilante machine missed the paused checkpoint",
            ));
        }
        let (chip, slow, _, _) = machine.physical_memory.storage();
        let slow = slow
            .as_deref()
            .ok_or_else(|| io::Error::other("Missing Slow RAM"))?;
        fs::write(self.directory.join("title-chip.bin"), chip)?;
        fs::write(self.directory.join("title-slow.bin"), slow)?;
        let frame = &machine.denise.frame_builder;
        let width = frame.width as usize;
        let height = frame.height as usize;
        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                rgb.extend_from_slice(&frame.get_pixel(x, y).to_be_bytes()[1..]);
            }
        }
        fs::write(self.directory.join("title.rgb"), rgb)?;
        let report = serde_json::json!({
            "cck": machine.cck,
            "field": machine.denise.frame_builder.frame_number,
            "instruction_pc": machine.cpu.state.instruction_pc(),
            "running": machine.running,
        });
        let pending = self.directory.join("checkpoint.pending");
        fs::write(&pending, report.to_string())?;
        fs::rename(pending, self.directory.join("checkpoint.json"))
    }
}

impl MachineOwner {
    pub(crate) fn for_vigilante_checkpoint(directory: PathBuf, cck: u64) -> Result<Self, String> {
        let image =
            |name| fs::read(directory.join(name)).map_err(|error| format!("{name}: {error}"));
        let prepared = MachineSetup {
            config: A500Config::standard_1mb(VideoStandard::Pal),
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            drives: [true, false, false, false],
            rom: image("kickstart.rom")?,
            disks: [Some(image("mounted.adf")?), None, None, None],
        }
        .prepare()?;
        let mut machine = prepared.machine;
        machine.rtc.set_time(631_152_000);
        machine.floppy.drive_mut(0).write_protected = true;
        machine.run();
        let mut owner = Self::new(machine, ViewMode::ScreenOnly);
        owner.sources = prepared.sources;
        owner.playback.uncapped_test_run = true;
        owner.vigilante_checkpoint = Some(Checkpoint { cck, directory });
        Ok(owner)
    }

    pub(super) fn advance_to_vigilante_checkpoint(
        &mut self,
        now: f64,
        elapsed: impl Fn() -> f64,
    ) -> bool {
        let Some(checkpoint) = &self.vigilante_checkpoint else {
            return false;
        };
        let present = self
            .playback
            .advance(now, &mut self.machine, elapsed, |machine, budget| {
                let remaining = checkpoint.cck.saturating_sub(machine.cck);
                let retired = machine.run_slice(remaining.min(budget as u64) as usize);
                if machine.cck == checkpoint.cck {
                    machine.stop();
                }
                retired
            });
        if !self.machine.running {
            if let Some(checkpoint) = self.vigilante_checkpoint.take() {
                if let Err(error) = checkpoint.capture(&self.machine) {
                    eprintln!("Vigilante checkpoint: {error}");
                }
            }
        }
        present
    }
}
