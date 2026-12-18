"""Identify Floppy FPS inputs and validate the drive and transfer observations."""

from pathlib import Path

from tools.repository import REPO_ROOT
from tools.web import WEB_ENVIRONMENT

from ..execution import BROWSER_PACKAGE_BOOT_MODE, NATIVE_LIBRARY_BOOT_MODE, build_settings, positive_number, sha256
from ..field_trace import HORIZON_NS, SECOND_NS
from ..selection import FLOPPY_FPS_CASES

FIXTURES = REPO_ROOT / "tests/fps/floppy_fps/fixtures"
CASES = {case.id: case for case in FLOPPY_FPS_CASES}
IDLE_WORKLOADS = ("inserted_stopped", "inserted_spinning", "ejected_spinning")
SECTOR_BYTES = 512
SCRATCH_OFFSET = 21 * SECTOR_BYTES
WRITE_PATTERN = bytes((index & 255) ^ 0xA5 for index in range(SECTOR_BYTES))
GAME_CAP = 190
SETTLING_SECONDS = 1
BOUNDARY_TOLERANCE_SECONDS = 0.25


def validate_sample(case, raw, *, peak_fps, launch_mode=None):
    sample_seconds = HORIZON_NS // SECOND_NS
    definition = CASES[case]
    name, game = definition.workload, definition.group == "game"
    if error := raw.get("error"):
        raise ValueError(error)
    sample = raw["sample"]
    midpoint_time, elapsed = sample["midpoint_seconds"], sample["seconds"]
    midpoint = sample_seconds / 2
    if (not positive_number(midpoint_time) or not positive_number(elapsed)
            or not midpoint <= midpoint_time <= midpoint + BOUNDARY_TOLERANCE_SECONDS
            or not sample_seconds <= elapsed <= sample_seconds + BOUNDARY_TOLERANCE_SECONDS):
        raise ValueError("The sample is missing a timely start, midpoint or end")
    points = [sample[key] for key in ("start", "midpoint", "end")]
    fields = [point["field"] for point in points]
    if not all(type(count) is int and count >= 0 for count in fields) or not fields[0] < fields[1] < fields[2]:
        raise ValueError("Completed PAL fields did not advance in both halves")
    count = fields[2] - fields[0]
    fps = count / elapsed
    if sample["fields"] != count or sample["fps"] != fps:
        raise ValueError("The recorded field count or FPS does not match the sample")
    guests = [point["guest"] for point in points]
    if any(guest["fault"] != 0 for guest in guests):
        raise ValueError("The floppy guest recorded a fault")
    transfers = [guest["transfers"] for guest in guests]
    if name in IDLE_WORKLOADS:
        if transfers != [0, 0, 0]:
            raise ValueError("An idle drive case performed guest transfers")
        for boundary in ("state_at_start", "state_at_end"):
            state = raw[boundary]
            expected_ready = name == "inserted_spinning"
            ejected = name == "ejected_spinning"
            stopped = name == "inserted_stopped"
            if (state["inserted"] is not (not ejected) or state["ready"] is not expected_ready
                    or state["motor_on"] is not (not stopped) or state["disk_dma_disabled"] is not True
                    or (state["angle_start"] == state["angle_end"]) is not stopped
                    or ejected and (state["index_high"] is not True or state["data_high"] is not True)):
                raise ValueError(f"Incorrect DF0 state at {boundary}")
    else:
        marker = 0x4651 if name == "read" else 0x4652
        if (not all(point["ready"] is True and guest["marker"] == marker
                    for point, guest in zip(points, guests))
                or not 0 < transfers[0] < transfers[1] < transfers[2]):
            raise ValueError("The requested transfer workload did not advance in both halves")
        if game:
            if peak_fps >= GAME_CAP:
                raise ValueError(f"Game reached {peak_fps:.3f} FPS, too close to the 4× PAL playback limit")
            legacy_fullscreen = ("native-fullscreen" if definition.platform == "native"
                                 else "foreground-persistent-fullscreen")
            legacy_report = launch_mode == legacy_fullscreen or launch_mode is None and "window_mode" not in raw
            confirmed_mode = (raw.get("fullscreen") is True and "window_mode" not in raw if legacy_report
                              else raw.get("window_mode") == "windowed" and "fullscreen" not in raw)
            if (not confirmed_mode or raw["workload"] != name
                    or not positive_number(raw["scene_field"]) or not raw["renderer"]
                    or not raw["display"]):
                raise ValueError("Game did not confirm the requested window mode, workload and scene")
            if name == "write" and raw["write_flushed"] is not True:
                raise ValueError("Game did not confirm completed write publication")
        elif name == "write" and raw["writeback"]["scratch_matches"] is not True:
            raise ValueError("The windowless write did not publish the expected scratch sector")
    return fps


def case_inputs(case):
    definition = CASES[case]
    name, game = definition.workload, definition.group == "game"
    program = FIXTURES / f"{name}.bin"
    adf = FIXTURES / ("write.adf" if name == "write" else "read.adf")
    workload = {
        "program_sha256": sha256(program),
        "adf_sha256": sha256(adf),
        "boot_mode": "direct-chip-ram",
        "model": "A500",
        "memory_mib": 1,
        "standard": "PAL",
    }
    if game:
        workload["boot_mode"] = (
            NATIVE_LIBRARY_BOOT_MODE if definition.platform == "native" else BROWSER_PACKAGE_BOOT_MODE
        )
    return adf, workload


def disposable_adf(directory, case, adf):
    case_dir = directory / case
    case_dir.mkdir()
    disposable = case_dir / adf.name
    disposable.write_bytes(adf.read_bytes())
    return disposable


def managed_game_disk(report, sample):
    if not isinstance(report, dict):
        raise ValueError("The floppy runner did not report an observation object")
    if report.get("error"):
        raise ValueError(report["error"])
    relative = report.get("managed_disk")
    if report.get("boot_mode") != NATIVE_LIBRARY_BOOT_MODE or not isinstance(relative, str):
        raise ValueError("Native floppy Game did not report its managed Library disk")
    path = Path(relative)
    if (path.is_absolute() or path.drive or ".." in path.parts
            or len(path.parts) != 4 or path.parts[0] != "library" or path.parts[2] != "disks"):
        raise ValueError("Native floppy Game reported a disk outside its managed Library")
    return sample / path


def expected_write_adf(pristine):
    end = SCRATCH_OFFSET + SECTOR_BYTES
    if pristine[SCRATCH_OFFSET:end] == WRITE_PATTERN:
        raise ValueError("The pristine ADF already contains the expected scratch sector.")
    return pristine[:SCRATCH_OFFSET] + WRITE_PATTERN + pristine[end:]


def wasm_build_settings():
    return {
        **build_settings(True),
        "rustflags": WEB_ENVIRONMENT["RUSTFLAGS"],
        "build_std": WEB_ENVIRONMENT["CARGO_UNSTABLE_BUILD_STD"],
    }
