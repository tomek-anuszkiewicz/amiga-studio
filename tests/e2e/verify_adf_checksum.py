"""Read private application disks using the tracked size and digest checks."""

import hashlib
import json
from pathlib import Path


def read_fixed(root: Path, path: Path) -> bytes:
    name = path.as_posix()
    manifest = path.with_name("manifest.json")
    try:
        entry = json.loads((root / manifest).read_text(encoding="utf-8"))[name]
        size, expected_digest = entry["bytes"], entry["sha256"]
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise ValueError(f"{name}: unable to read its entry in {manifest.as_posix()}.") from error

    try:
        data = (root / path).read_bytes()
    except OSError:
        raise FileNotFoundError(f"{name}: presence check failed. File missing or unreadable.") from None
    if len(data) != size:
        raise ValueError(f"{name}: size check failed. Expected {size} bytes, found {len(data)}.")
    actual_digest = hashlib.sha256(data).hexdigest()
    if actual_digest != expected_digest:
        raise ValueError(
            f"{name}: SHA-256 check failed. Expected {expected_digest}, found {actual_digest}."
        )
    return data
