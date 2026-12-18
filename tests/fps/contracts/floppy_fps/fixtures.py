"""Synthetic peak observations for Floppy FPS contracts."""

import hashlib

from contracts.fixtures import FPS_CASES
from fps import execution, observations
from fps.floppy_fps import suite

FLOPPY_CASES = tuple(row[1:] for row in FPS_CASES if row[0] == "floppy_fps")
PRISTINE = bytes(880 * 1024)


def case_observations(case, rate, pristine=PRISTINE):
    _, platform, group, workload = next(row for row in FLOPPY_CASES if row[0] == case)
    fields = rate * 24
    points = [[40 + field, round(field * 1_000_000_000 / rate)] for field in range(fields + 1)]
    boundaries = {}
    idle = workload in suite.IDLE_WORKLOADS
    for name, offset, transfers in (("start", 0, 4), ("midpoint", fields // 2, 20), ("end", fields, 45)):
        boundaries[name] = {
            "ready": True, "field": points[offset][0],
            "guest": {"marker": 0x4652 if workload == "write" else 0x4651,
                      "fault": 0, "transfers": 0 if idle else transfers},
        }
    raw = {"error": None, "field_boundaries_ns": points, "sample": {
        **boundaries, "midpoint_seconds": 12.0, "seconds": 24.0, "fields": fields, "fps": float(rate),
    }}
    if idle:
        stopped = workload == "inserted_stopped"
        state = {"inserted": workload != "ejected_spinning", "ready": workload == "inserted_spinning",
                 "motor_on": not stopped, "disk_dma_disabled": True,
                 "angle_start": 50, "angle_end": 50 if stopped else 100,
                 "index_high": True, "data_high": True}
        raw.update(state_at_start=state, state_at_end=state.copy())
    if group == "game":
        raw.update(window_mode="windowed", workload=workload, scene_field=27,
                   display={"pixels_per_point": 1.0, "screen_scale": "Fit"},
                   renderer="Glow WebGL" if platform == "browser" else "Wgpu")
        if platform == "native":
            raw["boot_mode"] = execution.NATIVE_LIBRARY_BOOT_MODE
        else:
            raw.update(
                generation=2, boot_mode=execution.BROWSER_PACKAGE_BOOT_MODE, browser_device_scale_factor=1,
                package_boot={
                    "game_id": case.lower(), "disk_id": execution.BROWSER_DF0_ID, "write_access": True,
                    "storage_route": execution.BROWSER_DISK_STORAGE,
                    "previous_generation": 1,
                    "base_adf_sha256": hashlib.sha256(pristine).hexdigest(),
                    "rom_sha256": hashlib.sha256(b"fixture ROM").hexdigest(),
                },
            )
            if workload == "read":
                raw["reopened_adf"] = {"source": "package", "adf": observations.disk_observations(pristine)}
    if workload == "write":
        start = suite.SCRATCH_OFFSET
        end = start + suite.SECTOR_BYTES
        written = observations.disk_observations(pristine[:start] + suite.WRITE_PATTERN + pristine[end:])
        if group == "game":
            raw["write_flushed"] = True
            if platform == "browser":
                raw["reopened_adf"] = {"source": "indexeddb", "revision": 1, "adf": written}
            else:
                raw["external_adf"] = written
        else:
            raw["writeback"] = {"scratch_matches": True, "completed_gates": 46, "guest_transfers": 46,
                                "output_adf": written}
    return raw
