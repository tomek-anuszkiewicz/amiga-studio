use paula::InterruptController;
use serde_json::json;

use super::super::measurement::{measure, Options, Report, Workload};

const REPEATS: usize = 1024;
const LEVELS: [u8; 8] = [0, 0, 1, 1, 3, 6, 3, 1];
const PENDING: [u16; LEVELS.len()] = [
    0x2001, 0x2001, 0x2001, 0x2041, 0x2041, 0x2041, 0x0041, 0x0001,
];

fn delivery() -> [InterruptController; LEVELS.len()] {
    let mut controller = InterruptController::new();
    controller.request(0x2001);
    let master_disabled = controller;
    controller.write_intena(0x8001);
    let source_enabled = controller;
    controller.write_intena(0xc000);
    let master_enabled = controller;
    controller.request(0x0040);
    let masked_blitter = controller;
    controller.write_intena(0x8040);
    let enabled_blitter = controller;
    controller.write_intena(0xa000);
    let enabled_external = controller;
    controller.write_intreq(0x2000);
    let external_acknowledged = controller;
    controller.write_intreq(0x0040);
    [
        master_disabled,
        source_enabled,
        master_enabled,
        masked_blitter,
        enabled_blitter,
        enabled_external,
        external_acknowledged,
        controller,
    ]
}

pub(super) fn run(options: &Options, changing: bool) -> Result<Report, String> {
    let (id, fixture) = if changing {
        ("PAU-04-changing", "paula-ipl-interleaved-v1")
    } else {
        ("PAU-04-stable", "paula-ipl-grouped-v1")
    };
    let states = delivery();
    for (index, controller) in states.iter().enumerate() {
        if controller.read_intreqr() != PENDING[index] {
            return Err(format!(
                "pending IRQ bits differed at delivery step {index}"
            ));
        }
    }

    // Both runs evaluate the same input states equally often. Grouped inputs
    // retain the same level over long spans. Interleaved inputs revisit the
    // full priority sequence each time. Delivery and acknowledgments occur
    // above so timing covers the priority encoder and its input/output loop.
    let units = REPEATS * LEVELS.len();
    let mut input = Vec::with_capacity(units);
    let mut levels = Vec::with_capacity(units);
    for slot in 0..units {
        let index = if changing {
            slot % LEVELS.len()
        } else {
            slot / REPEATS
        };
        input.push(states[index]);
        levels.push(LEVELS[index]);
    }
    let expected = json!({
        "units": units,
        "level_changes": levels.windows(2).filter(|pair| pair[0] != pair[1]).count(),
    });
    measure(
        options,
        Workload {
            id,
            fixture,
            unit: "ipl_evaluation",
            expected: expected.clone(),
        },
        || Ok(vec![u8::MAX; units]),
        |output| {
            for (slot, controller) in output.iter_mut().zip(&input) {
                *slot = controller.pending_level();
            }
            Ok(())
        },
        |output, _| {
            if *output != levels {
                return Err(
                    "Paula priority evaluations differed from the expected level sequence".into(),
                );
            }
            Ok(expected.clone())
        },
    )
}
