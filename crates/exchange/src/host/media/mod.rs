//! Native Kickstart access for launch and restore.

#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{self, Read};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

#[cfg(not(target_arch = "wasm32"))]
pub fn read_native_kickstart(path: &Path) -> Result<crate::media::SourceImage, String> {
    use crate::machine_config::{validate_kickstart_size, KICKSTART_ROM_SIZE};

    let location = path.display();
    let read = || -> io::Result<_> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("expected a file"));
        }
        Ok((file, metadata.len()))
    };
    let (file, size) = read().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            format!("Could not read Kickstart {location}: file is missing")
        } else {
            format!("Could not read Kickstart {location}: {error}")
        }
    })?;
    let validate = |size| {
        if usize::try_from(size).is_ok_and(|value| validate_kickstart_size(value).is_ok()) {
            return Ok(());
        }
        Err(format!("Unsupported Kickstart {location}: expected {KICKSTART_ROM_SIZE} bytes (256 KiB), got {size} bytes."))
    };
    validate(size)?;
    let mut bytes = Vec::with_capacity(KICKSTART_ROM_SIZE);
    file.take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read Kickstart {location}: {error}"))?;
    validate(bytes.len() as u64)?;
    Ok(crate::media::SourceImage {
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        bytes,
    })
}

#[cfg(not(target_arch = "wasm32"))]
impl crate::commands::ReadRestoreRom {
    pub(super) fn read_on_host(self) -> Result<crate::media::SourceImage, String> {
        use sha2::{Digest, Sha256};
        let asset = self.name.as_ref().map_or_else(
            || "Kickstart ROM".into(),
            |name| format!("Kickstart ROM ({name})"),
        );
        let has_saved_digest =
            |candidate: &crate::media::RomFile| candidate.sha256.as_ref() == Some(&self.sha256);
        let candidates = self.candidates.iter();
        let matching = candidates
            .clone()
            .filter(|candidate| has_saved_digest(candidate));
        let unindexed = candidates
            .clone()
            .filter(|candidate| candidate.sha256.is_none());
        let remaining = candidates
            .filter(|candidate| candidate.sha256.is_some() && !has_saved_digest(candidate));
        let mut failure = None;
        for candidate in matching.chain(unindexed).chain(remaining) {
            match read_native_kickstart(candidate.path()) {
                Ok(image)
                    if Sha256::digest(&image.bytes)
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>()
                        == self.sha256 =>
                {
                    return Ok(image)
                }
                Ok(_) => {
                    failure
                        .get_or_insert_with(|| format!("{asset} content does not match the save"));
                }
                Err(error) if has_saved_digest(candidate) => {
                    failure.get_or_insert(error);
                }
                Err(_) => {}
            }
        }
        Err(failure.unwrap_or_else(|| format!("{asset} source is unavailable")))
    }
}
