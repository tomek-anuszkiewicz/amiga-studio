use floppy::Track;
use serde_json::Value;

/// Count bytes from the serialized backing buffers. A present off-grid buffer
/// occupies space even if all its bits are zero.
pub fn magnetic_storage_bytes(track: &Track) -> Option<(usize, usize)> {
    let track = serde_json::to_value(track).ok()?;
    if track == "Silent" {
        return Some((0, 0));
    }

    let bytes = |data: &Value| data.as_array().map(Vec::len);
    if let Some(raw) = track.get("Uniform") {
        return Some((bytes(&raw["data"])?, 0));
    }

    let grid = track.get("SevenCck").or_else(|| track.get("Sector"))?;
    let exceptions = match grid.get("exceptions")? {
        Value::Null => 0,
        data => bytes(data)?,
    };
    Some((bytes(&grid["data"])?, exceptions))
}
