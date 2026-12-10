//! Read and update the Library metadata without decoding the emulated machine.

use crate::save_metadata::SaveStateHeader;
use serde::Deserialize;

/// Reads the document metadata without decoding the machine payload.
pub fn read_save_header(bytes: &[u8]) -> Result<SaveStateHeader, String> {
    #[derive(Deserialize)]
    struct Document {
        header: SaveStateHeader,
    }

    serde_json::from_slice::<Document>(bytes)
        .map(|document| document.header)
        .map_err(|error| error.to_string())
}

pub fn read_save_preview(bytes: &[u8]) -> Result<Vec<u8>, String> {
    read_save_header(bytes).map(|header| header.screenshot_png)
}

/// Rewrites only the header of a save whose association the host has checked.
#[cfg(not(target_arch = "wasm32"))]
pub fn replace_save_description(bytes: &[u8], text: &str) -> Result<Vec<u8>, String> {
    use serde_json::value::{to_raw_value, RawValue};
    use std::collections::BTreeMap;

    let mut document: BTreeMap<String, Box<RawValue>> =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let header = document.get("header").ok_or("Missing save header")?;
    let mut header: SaveStateHeader =
        serde_json::from_str(header.get()).map_err(|error| error.to_string())?;
    let description = text.trim();
    header.description = (!description.is_empty()).then(|| description.to_owned());
    document.insert(
        "header".into(),
        to_raw_value(&header).map_err(|error| error.to_string())?,
    );
    serde_json::to_vec(&document).map_err(|error| error.to_string())
}
