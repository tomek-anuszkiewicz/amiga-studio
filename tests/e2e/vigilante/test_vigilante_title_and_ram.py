"""Compare Vigilante's title image and both RAM banks from one paused machine."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from native_support import ROOT, build_native, evidence_directory
from prepare_vigilante_media import DISK, prepare, read_fixed, read_kickstart


REFERENCE = Path(__file__).with_name("vigilante_reference.json")
TITLE_CAPTURES = ("title-chip.bin", "title-slow.bin", "title.rgb")


def verify_checkpoint(directory, reference):
    expected = reference["checkpoint"]
    observed = json.loads((directory / "checkpoint.json").read_text(encoding="utf-8"))
    if observed != expected:
        raise ValueError(f"Vigilante paused checkpoint differs. Expected {expected}, found {observed}")
    for name in TITLE_CAPTURES:
        expected = reference["files"][name]
        actual = (directory / name).read_bytes()
        observed = {"bytes": len(actual), "sha256": sha256(actual).hexdigest()}
        if observed != expected:
            raise ValueError(f"{name} differs. Expected {expected}, found {observed}")
        print(f"{name} matched {observed['bytes']} bytes and SHA-256 {observed['sha256']}")


def run(executable):
    reference = json.loads(REFERENCE.read_text(encoding="utf-8"))
    directory = evidence_directory("vigilante")
    rom, disk = prepare(ROOT, directory)
    if executable is None:
        executable = build_native()
    cck = reference["checkpoint"]["cck"]
    with (directory / "native.log").open("w", encoding="utf-8") as log:
        subprocess.run([executable, "--test-vigilante", directory, str(cck)], cwd=ROOT,
                       stdout=log, stderr=subprocess.STDOUT, check=True, timeout=180)
    verify_checkpoint(directory, reference)
    if rom.read_bytes() != read_kickstart(ROOT) or disk.read_bytes() != read_fixed(ROOT, DISK):
        raise ValueError("The mounted media copies differ from their verified inputs")
    print(f"EXT-06 matched the title image and both RAM banks at CCK {cck}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--executable", type=Path, help="Use an existing native-app-tests build")
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("EXT-06 requires Windows")
    try:
        run(args.executable.resolve() if args.executable else None)
    except (FileNotFoundError, subprocess.TimeoutExpired) as error:
        print(f"EXT-06 unverified: {error}", file=sys.stderr)
        return 1
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"EXT-06: {error}", file=sys.stderr)
        return error.returncode if isinstance(error, subprocess.CalledProcessError) else 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
