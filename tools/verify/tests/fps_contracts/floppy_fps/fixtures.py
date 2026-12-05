"""Synthetic observations for Floppy FPS contracts."""

from fps_contracts.fixtures import FPS_CASES

FLOPPY_CASES = tuple(row[1:] for row in FPS_CASES if row[0] == "floppy_fps")
NATIVE_CASES = tuple(case for case, platform, _, _ in FLOPPY_CASES if platform == "native")
COMMIT_CASES = ("FL-FPS-01", "FL-FPS-05", "FL-FPS-09", "FL-FPS-11", "FL-FPS-13")
MILESTONE_CASES = ("FL-FPS-02", "FL-FPS-06")
EXPECTED_WORKLOADS = {case: workload for case, _, _, workload in FLOPPY_CASES}
GAME_CASES = {case for case, _, group, _ in FLOPPY_CASES if group == "game"}


def read_result(end_field=474):
    points = []
    for field, transfers in ((40, 4), (250, 20), (end_field, 45)):
        points.append({"ready": True, "field": field, "guest": {
            "marker": 0x4651, "fault": 0, "transfers": transfers,
        }})
    start, midpoint, end = points
    return {"error": None, "sample": {
        "start": start, "midpoint": midpoint, "end": end,
        "midpoint_seconds": 2.015, "seconds": 4.0,
        "fields": end_field - 40, "fps": (end_field - 40) / 4,
    }}

def compatibility(case):
    return {"workload": case, "build": {"profile": "release"}, "sampling": {"seconds": 4}}

def case_observations(case, rate):
    raw = read_result(end_field=40 + int(4 * rate))
    workload = EXPECTED_WORKLOADS[case]
    if workload in ("inserted_stopped", "inserted_spinning", "ejected_spinning"):
        stopped = workload == "inserted_stopped"
        state = {"inserted": workload != "ejected_spinning", "ready": workload == "inserted_spinning",
                 "motor_on": not stopped, "disk_dma_disabled": True,
                 "angle_start": 50, "angle_end": 50 if stopped else 100,
                 "index_high": True, "data_high": True}
        raw.update(state_at_start=state, state_at_end=state.copy())
        for boundary in ("start", "midpoint", "end"):
            raw["sample"][boundary]["guest"]["transfers"] = 0
    elif workload == "write":
        for boundary in ("start", "midpoint", "end"):
            raw["sample"][boundary]["guest"]["marker"] = 0x4652
        raw.update(writeback={"scratch_matches": True}, write_flushed=True)
    if case in GAME_CASES:
        raw.update(fullscreen=True, workload=workload, scene_field=27,
                   display={"pixels_per_point": 1.0, "screen_scale": "Fit"}, renderer="Wgpu")
    return raw
