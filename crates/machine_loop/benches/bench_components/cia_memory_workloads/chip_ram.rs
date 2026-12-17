use super::super::measurement::{measure, Options, Report, Workload};
use super::{extend_digest, RamImage, DIGEST_START};
use config::chip_ram::ChipRamAccess;
use physical_memory::{A500Config, PhysicalMemory, VideoStandard};
use serde_json::{json, Value};

pub(super) const CONTIGUOUS: &str = "MEM-01-contiguous";
pub(super) const STRIDE: &str = "MEM-01-stride";

const START: usize = 0x2000;
const WORDS: usize = 4096;

struct Work {
    reads: u64,
    writes: u64,
    read_digest: u64,
}

impl Work {
    fn observation(&self) -> Value {
        json!({
            "units": self.reads + self.writes,
            "ccks": self.reads + self.writes,
            "word_reads": self.reads,
            "word_writes": self.writes,
            "read_digest": self.read_digest,
        })
    }
}

fn prepare(image: &RamImage) -> Result<PhysicalMemory, String> {
    let mut memory = PhysicalMemory::from_config(A500Config::bare_512k(VideoStandard::Pal));
    memory.map_chip_ram_to_low_memory();
    image.initialize(&mut memory)?;
    Ok(memory)
}

fn transfer(
    memory: &mut PhysicalMemory,
    words: &[(u32, u16)],
    mut observe: impl FnMut(&PhysicalMemory, u64, u32, u16) -> Result<(), String>,
) -> Result<Work, String> {
    let mut work = Work {
        reads: 0,
        writes: 0,
        read_digest: DIGEST_START,
    };
    for &(address, value) in words {
        memory.chip_ram_for_dma().write_chip_word(address, value);
        work.writes += 1;
        observe(memory, work.reads + work.writes, address, value)?;
    }
    for &(address, _) in words {
        let value = memory.chip_ram_for_dma().read_chip_word(address);
        work.reads += 1;
        work.read_digest = extend_digest(work.read_digest, value);
        observe(memory, work.reads + work.writes, address, value)?;
    }
    Ok(work)
}

pub(super) fn run(options: &Options, strided: bool) -> Result<Report, String> {
    let stride = if strided { 62 } else { 2 };
    let mut image = RamImage::new(START, (WORDS - 1) * stride + 2);
    let words: Vec<_> = (0..WORDS)
        .map(|index| {
            let address = START + index * stride;
            let value = (index as u16).wrapping_mul(40503).wrapping_add(0x392b);
            image.expect_word(address, value);
            (address as u32, value)
        })
        .collect();
    let mut replay = prepare(&image)?;
    let replay_end = transfer(&mut replay, &words, |memory, cck, address, value| {
        let index = (cck as usize - 1) % WORDS;
        let expected_address = START + index * stride;
        let expected_value = u16::from_be_bytes([
            image.expected[expected_address],
            image.expected[expected_address + 1],
        ]);
        if address as usize != expected_address
            || value != expected_value
            || memory.read_chip_word_debug(address) != expected_value
        {
            return Err(format!("Chip RAM word transfer mismatch at CCK {cck}"));
        }
        Ok(())
    })?;
    image.verify(&replay)?;

    let read_digest = image.expected[START..]
        .chunks_exact(2)
        .step_by(stride / 2)
        .take(WORDS)
        .fold(DIGEST_START, |digest, bytes| {
            extend_digest(digest, u16::from_be_bytes([bytes[0], bytes[1]]))
        });
    let expected = Work {
        reads: WORDS as u64,
        writes: WORDS as u64,
        read_digest,
    }
    .observation();
    if replay_end.observation() != expected {
        return Err("Chip RAM replay did not complete the prescribed transfers".to_owned());
    }
    measure(
        options,
        Workload {
            id: if strided { STRIDE } else { CONTIGUOUS },
            fixture: if strided {
                "512 KiB Chip RAM, direct word writes and readback at a 62-byte stride"
            } else {
                "512 KiB Chip RAM, direct contiguous word writes and readback"
            },
            unit: "word_transfer",
            expected: expected.clone(),
        },
        || prepare(&image),
        |memory| transfer(memory, &words, |_, _, _, _| Ok(())),
        |memory, work| {
            image.verify(memory)?;
            let actual = work.observation();
            if actual != expected {
                return Err(format!(
                    "Chip RAM transfer work was {actual}, expected {expected}"
                ));
            }
            Ok(actual)
        },
    )
}
