use floppy::{FloppyInputs, ScheduledFloppy};

pub fn capture(floppy: &mut ScheduledFloppy, update: impl FnOnce(&mut FloppyInputs)) {
    let pins = floppy.pins;
    let mut inputs = pins.incoming.unwrap_or(FloppyInputs {
        control: pins.control_input,
        write_data_high: pins.write_data_high,
        write_enable_high: pins.write_enable_high,
    });
    update(&mut inputs);
    floppy.capture_inputs(inputs);
}
