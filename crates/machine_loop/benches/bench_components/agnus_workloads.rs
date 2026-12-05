use agnus::dma::{DmaChannel, DmaScheduler};
use agnus::{Agnus, AgnusModel};
use physical_memory::{A500Config, PhysicalMemory, VideoStandard};
use serde_json::{json, Value};

use super::measurement::{measure, Options, Report, Workload};

#[path = "agnus_workloads/copper.rs"]
mod copper;
#[path = "agnus_workloads/peripheral_dma.rs"]
mod peripheral_dma;
#[path = "agnus_workloads/video_dma.rs"]
mod video_dma;

pub const CASES: &[&str] = &[
    "COP-02",
    "AGN-01-light",
    "AGN-01-contended",
    "AGN-02-lores",
    "AGN-02-hires",
    "AGN-03",
    "AGN-04-pal",
    "AGN-04-ntsc",
    "AGN-05-audio",
    "AGN-05-disk-read",
    "AGN-05-disk-write",
];

pub fn run(case: &str, options: &Options) -> Result<Report, String> {
    match case {
        "COP-02" => copper::run(options),
        "AGN-01-light" => arbitration(options, false),
        "AGN-01-contended" => arbitration(options, true),
        "AGN-02-lores" => video_dma::bitplane(options, false),
        "AGN-02-hires" => video_dma::bitplane(options, true),
        "AGN-03" => video_dma::sprites(options),
        "AGN-04-pal" => beam(options, false),
        "AGN-04-ntsc" => beam(options, true),
        "AGN-05-audio" => peripheral_dma::audio(options),
        "AGN-05-disk-read" => peripheral_dma::disk(options, false),
        "AGN-05-disk-write" => peripheral_dma::disk(options, true),
        _ => Err(format!("Unknown Agnus workload {case}")),
    }
}

const PAL_LINE_CCKS: u16 = 227;

fn make_ram() -> PhysicalMemory {
    PhysicalMemory::from_config(A500Config::bare_512k(VideoStandard::Pal))
}

fn step(agnus: &mut Agnus, ram: &mut PhysicalMemory) {
    ram.set_cck(ram.memory_cck().wrapping_add(1));
    agnus.step_cck(ram);
}

fn require(condition: bool, message: impl FnOnce() -> String) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message())
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Owners {
    signature: u64,
    refresh: u16,
    disk: u16,
    audio: [u16; 4],
    bitplane: [u16; 2],
    sprite: [u16; 8],
    copper: u16,
    blitter: u16,
    cpu: u16,
    idle: u16,
    unexpected: u16,
}

impl Owners {
    fn record(&mut self, owner: DmaChannel, blocked: bool) {
        let (count, code) = match owner {
            DmaChannel::Refresh => (&mut self.refresh, 1),
            DmaChannel::Disk => (&mut self.disk, 2),
            DmaChannel::Audio(channel @ 0..=3) => {
                (&mut self.audio[usize::from(channel)], 3 + channel)
            }
            DmaChannel::Bitplane(plane @ 0..=1) => {
                (&mut self.bitplane[usize::from(plane)], 7 + plane)
            }
            DmaChannel::Sprite(sprite @ 0..=7) => {
                (&mut self.sprite[usize::from(sprite)], 9 + sprite)
            }
            DmaChannel::Copper => (&mut self.copper, 17),
            DmaChannel::Blitter => (&mut self.blitter, 18),
            DmaChannel::Cpu => (&mut self.cpu, 19),
            DmaChannel::None => (&mut self.idle, 20),
            _ => (&mut self.unexpected, 21),
        };
        *count += 1;
        self.signature = self.signature.rotate_left(7) ^ u64::from(code + 32 * u8::from(blocked));
        self.signature = self.signature.wrapping_mul(0x0000_0100_0000_01b3);
    }

    fn work(&self) -> Value {
        json!({
            "units": PAL_LINE_CCKS, "refresh_slots": self.refresh, "disk_slots": self.disk,
            "audio_slots": self.audio, "bitplane_slots": self.bitplane, "sprite_slots": self.sprite,
            "copper_slots": self.copper, "blitter_slots": self.blitter, "cpu_slots": self.cpu,
            "idle_slots": self.idle,
        })
    }
}

/// The fixed slot table and two-plane lores sequence follow HRM 6 and the
/// existing scheduler tests. CPU requests stay asserted until an idle grant.
fn expected_owner(hpos: u16, contended: bool, last_cpu_grant: i16) -> DmaChannel {
    use DmaChannel::{Audio, Bitplane, Blitter, Copper, Cpu, Disk, None, Refresh, Sprite};

    match hpos {
        1 | 3 | 5 | 226 => Refresh,
        _ if !contended => {
            if hpos % 16 == 0 {
                Cpu
            } else {
                None
            }
        }
        7 | 9 | 11 => Disk,
        13 => Audio(0),
        17 => Audio(2),
        21 | 23 => Sprite(0),
        37 | 39 => Sprite(4),
        59..=215 if hpos % 8 == 3 => Bitplane(1),
        63..=215 if hpos % 8 == 7 => Bitplane(0),
        _ if hpos % 2 == 0 && hpos != 224 => Copper,
        _ if hpos as i16 - last_cpu_grant <= 3 => Blitter,
        _ => Cpu,
    }
}

fn arbitration(options: &Options, contended: bool) -> Result<Report, String> {
    let mut expected = Owners::default();
    let mut last_cpu_grant = -1;
    let mut first_cpu_grant = None;
    for hpos in 0..PAL_LINE_CCKS {
        let owner = expected_owner(hpos, contended, last_cpu_grant);
        if owner == DmaChannel::Cpu {
            first_cpu_grant.get_or_insert(hpos);
            last_cpu_grant = hpos as i16;
        }
        expected.record(owner, !matches!(owner, DmaChannel::Cpu | DmaChannel::None));
    }
    let id = if contended {
        "AGN-01-contended"
    } else {
        "AGN-01-light"
    };
    let fixture = if contended {
        "scheduler-pal-contended-line-v1"
    } else {
        "scheduler-pal-light-line-v1"
    };

    measure(
        options,
        Workload {
            id,
            fixture,
            unit: "cck",
            expected: expected.work(),
        },
        || {
            let mut dma = DmaScheduler::new();
            if contended {
                dma.write_dmacon(0x83ff);
                dma.set_bplcon0(0x2000);
            }
            Ok(dma)
        },
        |dma| {
            let mut observed = Owners::default();
            let mut first_cpu = None;
            for hpos in 0..PAL_LINE_CCKS {
                let owner = dma.step_cck(
                    hpos,
                    100,
                    contended,
                    [contended, false, contended, false],
                    if contended { 0x11 } else { 0 },
                    contended,
                    contended,
                    contended || hpos % 16 == 0,
                    PAL_LINE_CCKS,
                );
                if owner == DmaChannel::Cpu {
                    first_cpu.get_or_insert(hpos);
                }
                observed.record(owner, dma.chip_ram_blocked);
            }
            Ok((observed, first_cpu))
        },
        |_, (observed, first_cpu)| {
            require(
                observed == &expected && *first_cpu == first_cpu_grant,
                || {
                    format!("Expected owner sequence {expected:?}, first CPU grant {first_cpu_grant:?}; got {observed:?}, {first_cpu:?}")
                },
            )?;
            Ok(observed.work())
        },
    )
}

const MAX_LINES: usize = 625;

struct BeamProgress {
    line_lengths: [u16; MAX_LINES],
    line_count: usize,
    fields: [usize; 2],
    field_count: usize,
    refresh: usize,
    other_owners: usize,
}

impl BeamProgress {
    fn new() -> Self {
        Self {
            line_lengths: [0; MAX_LINES],
            line_count: 0,
            fields: [0; 2],
            field_count: 0,
            refresh: 0,
            other_owners: 0,
        }
    }
}

fn beam(options: &Options, ntsc: bool) -> Result<Report, String> {
    let (id, fixture, model, short_field_lines, total_ccks) = if ntsc {
        (
            "AGN-04-ntsc",
            "beam-ntsc-two-interlaced-fields-v1",
            AgnusModel::OcsNtsc8370,
            262,
            119_437,
        )
    } else {
        (
            "AGN-04-pal",
            "beam-pal-two-interlaced-fields-v1",
            AgnusModel::OcsPal8371,
            312,
            141_875,
        )
    };
    let line_count = 2 * short_field_lines + 1;
    let mut ram = make_ram();
    let expected_work = json!({
        "units": total_ccks, "lines": line_count, "fields": 2, "refresh_slots": 4 * line_count,
    });

    measure(
        options,
        Workload {
            id,
            fixture,
            unit: "cck",
            expected: expected_work,
        },
        || {
            let mut agnus = Agnus::new(model);
            agnus.dma.set_bplcon0(4);
            Ok((agnus, BeamProgress::new()))
        },
        |(agnus, progress)| {
            for _ in 0..total_ccks {
                let previous_hpos = agnus.hpos;
                step(agnus, &mut ram);
                match agnus.dma.current_owner {
                    DmaChannel::Refresh => progress.refresh += 1,
                    DmaChannel::None => {}
                    _ => progress.other_owners += 1,
                }
                if agnus.hpos == 0 {
                    if let Some(length) = progress.line_lengths.get_mut(progress.line_count) {
                        *length = previous_hpos + 1;
                    }
                    progress.line_count += 1;
                    if agnus.vpos == 0 {
                        if let Some(boundary) = progress.fields.get_mut(progress.field_count) {
                            *boundary = progress.line_count;
                        }
                        progress.field_count += 1;
                    }
                }
            }
            Ok(())
        },
        |(agnus, progress), ()| {
            require(
                (agnus.hpos, agnus.vpos, agnus.lof, agnus.lol) == (0, 0, false, ntsc),
                || {
                    format!(
                        "Beam finished at ({}, {}), LOF={}, LOL={}",
                        agnus.hpos, agnus.vpos, agnus.lof, agnus.lol
                    )
                },
            )?;
            require(
                progress.line_count == line_count
                    && progress.field_count == 2
                    && progress.fields == [short_field_lines, line_count],
                || {
                    format!("Expected {line_count} lines across two fields, got {} lines with field boundaries {:?}", progress.line_count, progress.fields)
                },
            )?;
            for (index, &actual) in progress.line_lengths[..line_count].iter().enumerate() {
                let expected = 227 + u16::from(ntsc && index % 2 == 1);
                require(actual == expected, || {
                    format!("Line {index} took {actual} CCKs instead of {expected}")
                })?;
            }
            require(
                progress.refresh == 4 * line_count && progress.other_owners == 0,
                || {
                    format!(
                        "Expected refresh-only DMA, got {} refresh grants and {} other grants",
                        progress.refresh, progress.other_owners
                    )
                },
            )?;
            Ok(json!({
                "units": total_ccks, "lines": progress.line_count, "fields": progress.field_count,
                "refresh_slots": progress.refresh,
            }))
        },
    )
}
