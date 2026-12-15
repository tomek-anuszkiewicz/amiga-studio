use crate::drive::MagneticRecording;
use config::floppy_geometry::nominal_turn_cck;

/// Read pulses before the first write sample, after any track normalization.
/// The gate records prior values inside its arc and leaves the rest unchanged.
pub fn track_before<'a>(gate: &'a MagneticRecording<'_>) -> impl Fn(u32) -> bool + 'a {
    let clock_hz = gate.clock_hz();
    let turn = nominal_turn_cck(clock_hz);
    let first = gate.first_tick();
    move |tick| {
        let offset = (tick + turn - first) % turn;
        if offset < gate.count() {
            gate.sample(offset).0
        } else {
            gate.track().pulse_at(tick, clock_hz)
        }
    }
}
