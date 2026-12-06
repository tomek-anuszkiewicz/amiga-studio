"""Prepare and check the media used by the native floppy application tests."""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import sys
import tempfile
from importlib.metadata import PackageNotFoundError, version
from pathlib import Path

from app_disk_fixture import read_fixed


APPS = Path(__file__).resolve().parent
ROOT = APPS.parent.parent
sys.path.insert(0, str(ROOT / "tools/verify"))
from kickstart_fixture import KICKSTART_PATH, read_kickstart

CASES = ("workbench", "xcopy-ndos")
WORKBENCH = Path("tests/apps/workbench-1.3.adf")
XCOPY = Path("tests/apps/x-copy-1.2-19881001.adf")
AMITOOLS = "0.9.1"
SECTOR_BYTES = 512
SECTORS_PER_TRACK = 11
SECTORS = 80 * 2 * SECTORS_PER_TRACK
ADF_BYTES = SECTORS * SECTOR_BYTES


class MediaError(Exception):
    pass


def digest(data):
    return hashlib.sha256(data).hexdigest()


def check_amitools(report):
    try:
        installed = version("amitools")
    except PackageNotFoundError as error:
        raise MediaError(f"Missing amitools=={AMITOOLS} for {sys.executable}") from error
    if installed != AMITOOLS:
        raise MediaError(f"Expected amitools=={AMITOOLS}, found {installed} for {sys.executable}")
    report.append(f"amitools {installed} via {sys.executable}")


def payload_files():
    return {
        "known.txt": b"DESKTOP-FLOPPY-PAYLOAD-20261126\n",
        "payload.bin": hashlib.shake_256(b"desktop-floppy-binary").digest(65537),
        "nested/note.txt": b"A file inside the source directory.\n",
    }


def create_ofs(path, label, payload):
    from amitools.fs.ADFSVolume import ADFSVolume
    from amitools.fs.blkdev.ADFBlockDevice import ADFBlockDevice
    from amitools.fs.DosType import DOS_OFS
    from amitools.fs.FSError import FSError
    from amitools.fs.FSString import FSString
    from amitools.fs.MetaInfo import MetaInfo
    from amitools.fs.RootMetaInfo import RootMetaInfo
    from amitools.fs.TimeStamp import TimeStamp

    stamp = TimeStamp(days=4000)
    device = ADFBlockDevice(str(path))
    device.create()
    volume = ADFSVolume(device)
    try:
        volume.create(FSString(label), RootMetaInfo(stamp, stamp, stamp), dos_type=DOS_OFS)
        initial_free = volume.get_free_blocks()
        root = volume.get_root_dir()
        entry_meta = MetaInfo(protect=0, mod_ts=stamp)
        if payload:
            nested = root.create_dir(FSString("nested"), entry_meta, update_ts=False)
            for relative, data in payload.items():
                name = Path(relative)
                parent = nested if name.parent == Path("nested") else root
                parent.create_file(FSString(name.name), data, entry_meta, update_ts=False)
        remaining_free = volume.get_free_blocks()
        volume.close()
    except FSError as error:
        raise MediaError(f"{path.name}: cannot prepare OFS: {error}") from error
    finally:
        device.close()
    return initial_free, remaining_free


def prepare_workbench(directory, report):
    check_amitools(report)
    source_path = directory / "source.adf"
    target_path = directory / "target.adf"
    payload = payload_files()
    initial_free, remaining_free = create_ofs(source_path, "Source", payload)
    used = initial_free - remaining_free
    report.append(
        f"Source OFS: initial free {initial_free}, remaining free {remaining_free}, "
        f"occupied {used}/{initial_free} initially free blocks ({used / initial_free:.2%})"
    )
    for relative, data in payload.items():
        report.append(f"Source file {relative}: {len(data)} bytes, SHA-256 {digest(data)}")
        expected = directory / "expected" / relative
        expected.parent.mkdir(parents=True, exist_ok=True)
        expected.write_bytes(data)
    target_free, _ = create_ofs(target_path, "Target", {})
    report.append(f"Target OFS: {target_free} free blocks for the {used}-block source tree")
    if target_free < used:
        raise MediaError("The Workbench target has insufficient free blocks for the source tree")
    return source_path.read_bytes(), target_path.read_bytes()


def prepare_ndos(directory, report):
    source = hashlib.shake_256(b"desktop-xcopy-ndos-v1").digest(ADF_BYTES)
    # The disk begins with generated data instead of an AmigaDOS boot block.
    report.append(f"X-Copy NDOS source: {SECTORS} data sectors, first four bytes {source[:4].hex()}")
    # Invert each byte to make every sector observably different before DOSCOPY.
    target = source.translate(bytes(range(255, -1, -1)))
    distinct = sum(
        source[offset : offset + SECTOR_BYTES] != target[offset : offset + SECTOR_BYTES]
        for offset in range(0, ADF_BYTES, SECTOR_BYTES)
    )
    report.append(f"X-Copy target differs from source in {distinct}/{SECTORS} sectors")
    if distinct != SECTORS:
        raise MediaError("The X-Copy target must differ from the source in every sector")
    (directory / "source.adf").write_bytes(source)
    (directory / "target.adf").write_bytes(target)
    return source, target


def prepare(case, directory, report):
    kickstart = read_kickstart(ROOT)
    report.append(f"Fixed input {KICKSTART_PATH.as_posix()}: {len(kickstart)} bytes, SHA-256 {digest(kickstart)}")
    boot_path = WORKBENCH if case == "workbench" else XCOPY
    boot = read_fixed(ROOT, boot_path)
    report.append(f"Fixed input {boot_path.as_posix()}: {len(boot)} bytes, SHA-256 {digest(boot)}")
    images = {"kickstart.rom": kickstart, "boot.adf": boot}
    media_paths = (*images, "source.adf", "target.adf", "source-before.adf", "target-before.adf", "expected")
    for name in media_paths:
        path = directory / name
        if path.exists() or path.is_symlink():
            raise MediaError(f"Preparation requires fresh media paths. Already present: {path}")

    if case == "workbench":
        source, target = prepare_workbench(directory, report)
    else:
        source, target = prepare_ndos(directory, report)

    for name, data in (("source-before.adf", source), ("target-before.adf", target)):
        if len(data) != ADF_BYTES:
            raise MediaError(f"{name}: expected {ADF_BYTES} bytes, got {len(data)}")
        images[name] = data
        report.append(f"Initial {name}: {len(data)} bytes, SHA-256 {digest(data)}")
    for name, data in images.items():
        (directory / name).write_bytes(data)


def compare(expected, actual, label, *, adf=False):
    if actual == expected and (not adf or len(expected) == ADF_BYTES):
        return
    sizes = f"expected {len(expected)} bytes, got {len(actual)} bytes"
    if adf and len(expected) != ADF_BYTES:
        sizes += f" (standard ADF size is {ADF_BYTES} bytes)"
    if actual == expected:
        raise MediaError(f"{label}: {sizes}")
    offset = next(
        (i for i, (before, after) in enumerate(zip(expected, actual)) if before != after),
        min(len(expected), len(actual)),
    )
    location = f"first difference at byte offset {offset}"
    if adf and offset < ADF_BYTES:
        sector = offset // SECTOR_BYTES
        track, within_track = divmod(sector, SECTORS_PER_TRACK)
        cylinder, side = divmod(track, 2)
        location += f", sector {sector}, cylinder {cylinder}, side {side}, track sector {within_track}"
    elif adf:
        location += ", beyond the last standard ADF sector"
    before = f"0x{expected[offset]:02x}" if offset < len(expected) else "EOF"
    after = f"0x{actual[offset]:02x}" if offset < len(actual) else "EOF"
    raise MediaError(f"{label}: {location} (expected {before}, got {after}). {sizes}.")


def verify_workbench(directory, managed, report):
    check_amitools(report)
    evidence = Path(tempfile.mkdtemp(prefix="workbench-readback-", dir=directory))
    report.append(f"Workbench readback evidence: {evidence}")
    adf = (managed / "target.adf").read_bytes()
    snapshot = evidence / "target.adf"
    snapshot.write_bytes(adf)
    report.append(f"Mounted target.adf: {len(adf)} bytes, SHA-256 {digest(adf)}")
    if len(adf) != ADF_BYTES or adf[:4] != b"DOS\0":
        raise MediaError(f"target.adf is not a standard {ADF_BYTES}-byte OFS image")
    extracted = evidence / "files"
    command = [sys.executable, "-m", "amitools.tools.xdftool", "-r", str(snapshot), "unpack", str(extracted)]
    report.append(f"Command arguments: {json.dumps(command)}")
    result = subprocess.run(
        command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        encoding="utf-8", errors="replace", timeout=30,
    )
    if result.stdout:
        report.append(result.stdout.rstrip())
    if result.returncode:
        raise MediaError(f"xdftool unpack failed with exit code {result.returncode}")

    payload = payload_files()
    files = {path.relative_to(extracted).as_posix() for path in extracted.rglob("*") if path.is_file()}
    directories = {path.relative_to(extracted).as_posix() for path in extracted.rglob("*") if path.is_dir()}
    if files != payload.keys() or directories != {"nested"}:
        raise MediaError(
            f"Unexpected OFS tree. Expected files {sorted(payload)} and directory nested. "
            f"Extracted files {sorted(files)}, directories {sorted(directories)}."
        )
    for relative, original in payload.items():
        expected = (directory / "expected" / relative).read_bytes()
        compare(original, expected, f"Host original expected/{relative}")
        actual = (extracted / relative).read_bytes()
        compare(expected, actual, f"Copied {relative}")
        report.append(f"Matched {relative}: {len(actual)} bytes, SHA-256 {digest(actual)}")
    report.append("Matched the Workbench tree against the host originals")


def verify(case, directory, protected, report):
    library = directory / "library"
    managed = library / case / "disks"
    boot_path = WORKBENCH if case == "workbench" else XCOPY
    comparisons = [
        (directory / "source-before.adf", directory / "source.adf"),
        (directory / "target-before.adf", directory / "target.adf"),
        (directory / "source-before.adf", managed / "source.adf"),
    ]
    if protected:
        comparisons.append((directory / "target-before.adf", managed / "target.adf"))
    elif case != "workbench":
        comparisons.append((directory / "source-before.adf", managed / "target.adf"))

    errors = []

    def check(expected, observed, expected_name, *, adf):
        actual = observed.read_bytes()
        observed_name = observed.relative_to(directory).as_posix()
        compare(expected, actual, f"{expected_name} vs {observed_name}", adf=adf)
        report.append(f"Matched {expected_name} and {observed_name}: {len(actual)} bytes, SHA-256 {digest(actual)}")

    try:
        boot = read_fixed(ROOT, boot_path)
        check(boot, directory / "boot.adf", boot_path.name, adf=True)
        check(boot, managed / "boot.adf", boot_path.name, adf=True)
        kickstart = read_kickstart(ROOT)
        check(kickstart, directory / "kickstart.rom", KICKSTART_PATH.name, adf=False)
        check(kickstart, library / "kickstarts/kickstart.rom", KICKSTART_PATH.name, adf=False)
    except (MediaError, OSError, ValueError) as error:
        errors.append(str(error))
    for before, after in comparisons:
        try:
            check(before.read_bytes(), after, before.name, adf=True)
        except (MediaError, OSError) as error:
            errors.append(str(error))
    if case == "workbench" and not protected:
        try:
            verify_workbench(directory, managed, report)
        except (MediaError, OSError, subprocess.TimeoutExpired) as error:
            errors.append(str(error))
    if errors:
        raise MediaError("\n".join(errors))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("prepare", "verify"):
        operation = commands.add_parser(name)
        operation.add_argument("case", choices=CASES)
        operation.add_argument("directory", type=Path)
        if name == "verify":
            operation.add_argument("--protected", action="store_true", help="compare protected Workbench images")
    args = parser.parse_args()
    directory = args.directory.resolve()
    if args.command == "verify" and args.protected and args.case != "workbench":
        parser.error("--protected applies only to the Workbench case")

    phase = "verify-protected" if getattr(args, "protected", False) else args.command
    report = [f"{phase} {args.case}. Media directory: {directory}"]
    try:
        directory.mkdir(parents=True, exist_ok=True)
        if args.command == "prepare":
            prepare(args.case, directory, report)
        else:
            verify(args.case, directory, args.protected, report)
    except (MediaError, OSError, ValueError) as error:
        report.append(f"FAILED. {error}")
        status = 1
    else:
        report.append("PASSED.")
        status = 0

    output = "\n".join(report) + "\n"
    try:
        with (directory / f"{phase}.txt").open("a", encoding="utf-8") as log:
            log.write(output)
    except OSError as error:
        print(f"Could not save the media report: {error}", file=sys.stderr)
        status = 1
    print(output, end="", file=sys.stderr if status else sys.stdout)
    return status


if __name__ == "__main__":
    raise SystemExit(main())
