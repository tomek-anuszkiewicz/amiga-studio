#[derive(Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub units: usize,
    pub lines: usize,
    pub ccks: usize,
    pub bitplane_words: usize,
    pub active_channels: usize,
    pub output_samples: usize,
    pub stored_samples: usize,
    pub cleared_samples: usize,
    pub fields: usize,
    pub buffer_exchanges: usize,
}

pub fn verify_row(row: usize, actual: &[u32], expected: &[u32]) -> Result<(), String> {
    if let Some((x, (actual, expected))) = actual
        .iter()
        .zip(expected)
        .enumerate()
        .find(|(_, (actual, expected))| actual != expected)
    {
        return Err(format!(
            "pixel ({x}, {row}): expected {expected:#010x}, got {actual:#010x}"
        ));
    }
    if actual.len() != expected.len() {
        return Err(format!(
            "row {row}: expected {} samples, got {}",
            expected.len(),
            actual.len()
        ));
    }
    Ok(())
}
