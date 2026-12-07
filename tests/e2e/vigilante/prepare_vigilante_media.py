"""Prepare verified Kickstart and Vigilante media for a fresh cold boot."""

import argparse
from pathlib import Path
import stat
import sys

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tests/e2e"))
sys.path.insert(0, str(ROOT / "tests/kickstarts"))
from kickstart_copy import read_kickstart
from verify_adf_checksum import read_fixed

DISK = Path("tests/apps/vigilante.adf")


def prepare(root: Path, directory: Path) -> tuple[Path, Path]:
    """Validate both inputs before writing new copies, then protect the mounted disk."""
    rom = read_kickstart(root)
    disk = read_fixed(root, DISK)
    rom_copy = directory / "kickstart.rom"
    mounted = directory / "mounted.adf"
    for path in (rom_copy, mounted):
        if path.exists() or path.is_symlink():
            raise FileExistsError(f"{path}: a fresh media path is required.")
    with rom_copy.open("xb") as output:
        output.write(rom)
    with mounted.open("xb") as output:
        output.write(disk)
    mounted.chmod(stat.S_IREAD)
    return rom_copy, mounted


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="Existing private run directory")
    parser.add_argument("--input-root", type=Path, default=ROOT)
    args = parser.parse_args()
    try:
        prepare(args.input_root, args.directory)
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
