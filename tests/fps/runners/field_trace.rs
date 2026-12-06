//! Completed-field boundaries on the measuring host's monotonic clock.

use std::time::Duration;

pub const HORIZON: Duration = Duration::from_secs(24);

#[derive(Debug, Default)]
pub struct FieldTrace {
    origin: Option<Duration>,
    boundaries: Vec<(u64, u64)>,
}

impl FieldTrace {
    /// Record the boundary that reaches or crosses the horizon, then stop.
    pub fn record(&mut self, field: u64, now: Duration) -> Result<bool, String> {
        let start = *self.origin.get_or_insert(now);
        let elapsed = now
            .checked_sub(start)
            .ok_or("The field clock moved backwards")?;
        let ns = u64::try_from(elapsed.as_nanos()).map_err(|error| error.to_string())?;
        if let Some(&(last_field, last_ns)) = self.boundaries.last() {
            if field.checked_sub(last_field) != Some(1) || ns <= last_ns {
                return Err("Missing completed field or non-monotonic field time".into());
            }
        }
        self.boundaries.push((field, ns));
        Ok(elapsed >= HORIZON)
    }

    pub fn into_boundaries(self) -> Vec<(u64, u64)> {
        self.boundaries
    }
}
