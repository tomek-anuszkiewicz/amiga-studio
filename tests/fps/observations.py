"""Validate the workload observations associated with peak FPS traces."""

import hashlib
import math

from . import field_trace
from .execution import BROWSER_PACKAGE_BOOT_MODE, NATIVE_GAME_LAUNCH_MODE, NATIVE_LIBRARY_BOOT_MODE, positive_number
from .floppy_fps import suite as floppy
from .mixed_load_fps import suite as mixed
from .selection import FLOPPY_FPS


def disk_observations(content):
    start = floppy.SCRATCH_OFFSET
    end = start + floppy.SECTOR_BYTES
    return {
        "bytes": len(content),
        "prefix_sha256": hashlib.sha256(content[:start]).hexdigest(),
        "scratch_sha256": hashlib.sha256(content[start:end]).hexdigest(),
        "suffix_sha256": hashlib.sha256(content[end:]).hexdigest(),
    }


def validate_writeback(written, pristine):
    expected = disk_observations(floppy.expected_write_adf(pristine))
    if not isinstance(written, dict) or written.get("scratch_sha256") != expected["scratch_sha256"]:
        raise ValueError("The published ADF did not receive all 512 expected scratch bytes.")
    if written != expected:
        raise ValueError("The write changed the image length or bytes outside the floppy scratch sector.")


def validate_floppy(case, raw, peak, pristine, launch_mode):
    floppy.validate_sample(case.id, raw, peak_fps=peak["fps"], launch_mode=launch_mode)
    points = raw["field_boundaries_ns"]
    sample = raw["sample"]
    midpoint_field, midpoint_ns = next(point for point in points if point[1] >= field_trace.HALF_NS)
    if (sample["start"]["field"] != points[0][0] or sample["end"]["field"] != points[-1][0]
            or sample["midpoint"]["field"] != midpoint_field
            or not close_ns(sample["midpoint_seconds"], midpoint_ns)
            or not close_ns(sample["seconds"], peak["observed_ns"])):
        raise ValueError("Floppy validity observations do not match the timed field boundaries.")
    if case.group == "game" and case.platform == "browser":
        validate_reopened_adf(raw.get("reopened_adf"), pristine, case.workload)
        return
    if case.workload == "write":
        if case.group == "engine":
            writeback = raw["writeback"]
            gates, transfers = writeback.get("completed_gates"), writeback.get("guest_transfers")
            if (type(gates) is not int or type(transfers) is not int
                    or gates != transfers or gates < sample["end"]["guest"]["transfers"]):
                raise ValueError("Closed recordings do not match the guest DMA completion count.")
        written = raw.get("external_adf") or raw.get("writeback", {}).get("output_adf")
        validate_writeback(written, pristine)


def validate_reopened_adf(reopened, pristine, workload):
    if not isinstance(reopened, dict) or pristine is None:
        raise ValueError("The browser Game did not independently reopen its ADF.")
    image = reopened.get("adf")
    if workload == "read":
        if reopened.get("source") != "package" or image != disk_observations(pristine):
            raise ValueError("The reopened read workload ADF differs from the original image.")
    else:
        if (reopened.get("source") != "indexeddb" or type(reopened.get("revision")) is not int
                or reopened["revision"] < 1):
            raise ValueError("The browser Game did not find a committed IndexedDB ADF revision.")
        validate_writeback(image, pristine)


def validate_package(case, raw, workload):
    boot = raw.get("package_boot")
    previous = boot.get("previous_generation") if isinstance(boot, dict) else None
    expected_boot = {
        "game_id": workload["game_id"], "disk_id": workload["df0"],
        "base_adf_sha256": workload["adf_sha256"], "storage_route": workload["storage"],
        "rom_sha256": workload["rom_sha256"], "previous_generation": previous,
        "write_access": case.suite == FLOPPY_FPS,
    }
    generation = raw.get("generation")
    if (raw.get("boot_mode") != BROWSER_PACKAGE_BOOT_MODE or boot != expected_boot
            or not mixed.unsigned_64(previous) or previous < 1
            or not mixed.unsigned_64(generation) or generation != previous + 1):
        raise ValueError("Browser Game did not confirm the expected package, DF0 and storage route.")


def close_ns(seconds, nanoseconds):
    return math.isclose(seconds, nanoseconds / field_trace.SECOND_NS, rel_tol=0, abs_tol=1e-9)


def validate_mixed_engine(raw, peak):
    if (raw.get("mode") != "peak" or raw.get("standard") != "Pal" or raw.get("halted") is not False
            or raw.get("warmup_fields") != mixed.WARMUP):
        raise ValueError("Unexpected Mixed Load engine workload or execution status.")
    mixed.check_progress(raw)
    checkpoint = raw["checkpoint"]
    if (not isinstance(checkpoint, dict) or checkpoint.get("fields") != mixed.FIELDS
            or peak["observed_fields"] < mixed.FIELDS
            or any(not positive_number(checkpoint.get(key)) for key in ("emulated_ccks", "height", "width"))
            or not mixed.unsigned_64(checkpoint.get("pc"))):
        raise ValueError("Missing or invalid fixed-field Mixed Load checkpoint.")
    mixed.check_progress({"guest_before": raw["guest_before"], "guest_after": checkpoint["guest"]})


def verify_matching_work(native, browser):
    native_checkpoint = native["checkpoint"]
    browser_checkpoint = browser["checkpoint"]
    differences = [
        key for key in ("fields", "emulated_ccks", "guest", "height", "width", "pc")
        if native_checkpoint[key] != browser_checkpoint[key]
    ]
    if native["guest_before"] != browser["guest_before"]:
        differences.append("guest_before")
    if differences:
        raise ValueError("Native and browser guest work differs in " + ", ".join(differences))


def validate_mixed_game(raw, peak):
    sample = mixed.game_sample(raw)
    points = raw["field_boundaries_ns"]
    if (sample["start_field"] != points[0][0] or sample["end_field"] != points[-1][0]
            or not close_ns(sample["seconds"], peak["observed_ns"])):
        raise ValueError("The Game sample does not match the timed field boundaries.")
    if peak["fps"] >= mixed.GAME_CAP_WARNING_FPS:
        raise ValueError(f"Game reached {peak['fps']:.3f} FPS, too close to the 4x PAL playback limit.")


def validate(case, raw, pristine=None, *, launch_mode=None):
    if not isinstance(raw, dict):
        raise ValueError("The FPS runner did not report an observation object.")
    if raw.get("error"):
        raise ValueError(raw["error"])
    if interruption := raw.get("interruption"):
        if (not isinstance(interruption, dict) or set(interruption) != {"event", "stage"}
                or any(not isinstance(value, str) for value in interruption.values())):
            raise ValueError("Unreadable Game interruption.")
        event, stage = interruption["event"], interruption["stage"]
        if case.suite != FLOPPY_FPS and case.platform == "native" and case.group == "game":
            if launch_mode == NATIVE_GAME_LAUNCH_MODE and (event == "focus_lost" or stage == "initial_focus"):
                raise ValueError("A windowed Game report contained a legacy focus interruption.")
            mixed.check_interrupted_game(raw, event, stage)
            if stage != "initial_focus" and raw.get("boot_mode") != NATIVE_LIBRARY_BOOT_MODE:
                raise ValueError("Interrupted Game did not confirm a Library launch.")
        raise InterruptedError(f"Game interrupted by {event} during {stage}.")
    if case.group == "game" and case.platform == "native" and raw.get("boot_mode") != NATIVE_LIBRARY_BOOT_MODE:
        raise ValueError("Native Game did not confirm a Library launch.")

    peak = field_trace.peak(raw.get("field_boundaries_ns"))
    if case.suite == FLOPPY_FPS:
        validate_floppy(case, raw, peak, pristine, launch_mode)
    elif case.group == "game":
        validate_mixed_game(raw, peak)
    else:
        validate_mixed_engine(raw, peak)

    runtime = {}
    if case.group == "game":
        renderer, display = raw.get("renderer"), raw.get("display")
        if (not isinstance(renderer, str) or not renderer or not isinstance(display, dict)
                or set(display) != {"pixels_per_point", "screen_scale"}
                or not positive_number(display["pixels_per_point"]) or not display["screen_scale"]):
            raise ValueError("Missing or invalid Game renderer or display settings.")
        if case.platform == "browser" and renderer != "Glow WebGL":
            raise ValueError("The browser Game did not confirm the WebGL renderer.")
        runtime.update(renderer=renderer, display=display)
    return peak, runtime
