"""Synthetic observations for Floppy FPS contracts."""

IDLE_CASES = ("FD-FPS-03", "FD-FPS-04", "FD-FPS-05")
COMMIT_CASES = ("FD-FPS-01", "FD-FPS-02", *IDLE_CASES)
MILESTONE_CASES = ("FD-FPS-06", "FD-FPS-07")
ALL_CASES = (*COMMIT_CASES, *MILESTONE_CASES)
EXPECTED_WORKLOADS = {
    "FD-FPS-01": "read",
    "FD-FPS-02": "write",
    "FD-FPS-03": "inserted_stopped",
    "FD-FPS-04": "inserted_spinning",
    "FD-FPS-05": "ejected_spinning",
    "FD-FPS-06": "read",
    "FD-FPS-07": "write",
}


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
    if case in IDLE_CASES:
        stopped = case == "FD-FPS-03"
        state = {"inserted": case != "FD-FPS-05", "ready": case == "FD-FPS-04",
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
    if case in MILESTONE_CASES:
        raw.update(fullscreen=True, workload=workload, scene_field=27,
                   display={"pixels_per_point": 1.0, "screen_scale": "Fit"}, renderer="Wgpu")
    return raw
