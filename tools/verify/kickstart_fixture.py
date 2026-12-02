"""Copy the verified Kickstart 1.3 fixture for a reference emulator run."""

import argparse
import hashlib
import json
from pathlib import Path
import sys


KICKSTART_PATH = Path("tests/kickstarts/kickstart-1.3.rom")
MANIFEST_PATH = KICKSTART_PATH.with_name("manifest.json")


def read_kickstart(root: Path) -> bytes:
    """Return the exact bytes that pass the tracked fixture checks."""
    name = KICKSTART_PATH.as_posix()
    manifest = MANIFEST_PATH.as_posix()
    try:
        entry = json.loads((root / MANIFEST_PATH).read_text(encoding="utf-8"))[name]
        size, expected_digest = entry["bytes"], entry["sha256"]
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise ValueError(f"{name}: unable to read its fixture entry in {manifest}.") from error

    guidance = f"{name} must be a readable {size}-byte Kickstart 1.3 ROM matching {manifest}."
    try:
        data = (root / KICKSTART_PATH).read_bytes()
    except OSError:
        raise FileNotFoundError(f"{guidance} The file is missing or unreadable.") from None
    if len(data) != size:
        raise ValueError(f"{guidance} Size check failed. Found {len(data)} bytes.")
    actual_digest = hashlib.sha256(data).hexdigest()
    if actual_digest != expected_digest:
        raise ValueError(
            f"{guidance} SHA-256 checksum failed. Expected {expected_digest}, found {actual_digest}."
        )
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output_rom", type=Path, help="New file in the private run directory")
    args = parser.parse_args()
    try:
        data = read_kickstart(Path(__file__).resolve().parents[2])
        with args.output_rom.open("xb") as output:
            output.write(data)
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1
    print(f"Verified {KICKSTART_PATH.as_posix()}, {len(data)} bytes, SHA-256 {hashlib.sha256(data).hexdigest()}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
