//! Validation and file updates for ordinary double-density ADFs.
use crate::media::encode_disk;
use crate::{
    FloppyDisk, FloppyRecording, FORMATTED_DISK_BYTES, SECTORS_PER_TRACK, SECTOR_DATA_BYTES,
    TRACKS_PER_DISK,
};

/// Check the image before preparing its magnetic surfaces or updating sectors.
pub fn validate_adf(bytes: &[u8]) -> Result<(), String> {
    if bytes.starts_with(b"UAE-1ADF") || bytes.starts_with(b"UAE--ADF") {
        return Err("Unsupported Extended ADF format".into());
    }
    if bytes.len() != FORMATTED_DISK_BYTES {
        return Err(format!("Unsupported ADF length: {} bytes", bytes.len()));
    }
    Ok(())
}

impl FloppyDisk {
    pub fn from_adf(bytes: &[u8]) -> Result<Self, String> {
        validate_adf(bytes)?;
        Ok(Self {
            tracks: encode_disk(bytes),
            write_protected: false,
        })
    }
}

impl FloppyRecording {
    /// Merge the changed sector payloads into the file the host currently has permission to write.
    pub fn apply_to(&self, bytes: &mut [u8]) -> Result<(), String> {
        validate_adf(bytes)?;
        if self.sectors.iter().any(|sector| {
            usize::from(sector.track) >= TRACKS_PER_DISK
                || usize::from(sector.sector) >= SECTORS_PER_TRACK
        }) {
            return Err("Recorded sector is outside the ordinary ADF geometry".into());
        }
        for sector in &self.sectors {
            let offset = (usize::from(sector.track) * SECTORS_PER_TRACK
                + usize::from(sector.sector))
                * SECTOR_DATA_BYTES;
            bytes[offset..offset + SECTOR_DATA_BYTES].copy_from_slice(&sector.data);
        }
        Ok(())
    }
}
