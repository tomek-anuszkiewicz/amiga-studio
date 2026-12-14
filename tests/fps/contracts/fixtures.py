"""Install Verify and its FPS package in a fixture checkout."""

import shutil

from fps import execution, field_trace, observations, peak as runner_peak, selection

from . import ROOT


def copy_verifier(root):
    for directory in ("tools", "tools/verify", "tools/artifacts", "tools/test_launchers", "tests/kickstarts"):
        target = root / directory
        target.mkdir(parents=True, exist_ok=True)
        for script in (ROOT / directory).glob("*.py"):
            shutil.copyfile(script, target / script.name)
    for script in (ROOT / "tests/fps").rglob("*.py"):
        relative = script.relative_to(ROOT)
        if "contracts" not in relative.parts and "fixtures" not in relative.parts:
            target = root / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(script, target)
    return root / "tools/verify/verify.py"


# Expected suite, ID, platform, group and workload from the approved table.
FPS_CASES = (
    ("mixed_load_fps", "MX-FPS-01", "native", "engine", "mixed_load"),
    ("mixed_load_fps", "MX-FPS-02", "native", "game", "mixed_load"),
    ("mixed_load_fps", "MX-FPS-03", "browser", "engine", "mixed_load"),
    ("mixed_load_fps", "MX-FPS-04", "browser", "game", "mixed_load"),
    ("floppy_fps", "FL-FPS-01", "native", "engine", "read"),
    ("floppy_fps", "FL-FPS-02", "native", "game", "read"),
    ("floppy_fps", "FL-FPS-03", "browser", "engine", "read"),
    ("floppy_fps", "FL-FPS-04", "browser", "game", "read"),
    ("floppy_fps", "FL-FPS-05", "native", "engine", "write"),
    ("floppy_fps", "FL-FPS-06", "native", "game", "write"),
    ("floppy_fps", "FL-FPS-07", "browser", "engine", "write"),
    ("floppy_fps", "FL-FPS-08", "browser", "game", "write"),
    ("floppy_fps", "FL-FPS-09", "native", "engine", "inserted_stopped"),
    ("floppy_fps", "FL-FPS-10", "browser", "engine", "inserted_stopped"),
    ("floppy_fps", "FL-FPS-11", "native", "engine", "inserted_spinning"),
    ("floppy_fps", "FL-FPS-12", "browser", "engine", "inserted_spinning"),
    ("floppy_fps", "FL-FPS-13", "native", "engine", "ejected_spinning"),
    ("floppy_fps", "FL-FPS-14", "browser", "engine", "ejected_spinning"),
)


NS = field_trace.SECOND_NS
SOURCE = {"revision": "a" * 40, "worktree_sha256": "b" * 64, "dirty": True}
PROFILE_SHA256 = "c" * 64


def native_build_artifact(executable, *, profile_sha256=PROFILE_SHA256):
    pgo = {"profile_sha256": profile_sha256, "mode": "profile-use", "settings": {"target": "fixture-target"}}
    return executable, {"sha256": execution.sha256(executable), "cargo_lock_sha256": "d" * 64, "pgo": pgo}


def case(name):
    return next(row for row in selection.CASES if row.id == name)


def trace(rate=100, seconds=24, start=80):
    return [[start + field, round(field * NS / rate)] for field in range(rate * seconds + 1)]


def floppy_game_write(pristine):
    points = trace()
    return {
        "workload": "write", "fullscreen": True, "scene_field": 24, "write_flushed": True,
        "renderer": "Glow WebGL", "display": {"pixels_per_point": 1.0, "screen_scale": "Fit"},
        "field_boundaries_ns": points,
        "reopened_adf": {
            "source": "indexeddb", "revision": 3,
            "adf": observations.disk_observations(pristine[:10752] + bytes(
                (index & 255) ^ 0xA5 for index in range(512)
            ) + pristine[11264:]),
        },
        "sample": {
            "seconds": 24.0, "midpoint_seconds": 12.0, "fields": 2400, "fps": 100.0,
            **{name: {"field": points[offset][0], "ready": True,
                      "guest": {"marker": 0x4652, "transfers": count, "fault": 0}}
               for name, offset, count in (("start", 0, 3), ("midpoint", 1200, 30), ("end", 2400, 57))},
        },
    }


def mixed_engine(rate=100):
    return {
        "mode": "peak", "standard": "Pal", "halted": False, "warmup_fields": 32,
        "field_boundaries_ns": trace(rate),
        "guest_before": {"fields": 10, "work_loops": 200, "fault": 0},
        "guest_after": {"fields": 10 + rate * 24, "work_loops": 500_000, "fault": 0},
        "checkpoint": {
            "fields": 120, "emulated_ccks": 8_000_000, "height": 240, "width": 640, "pc": 4112,
            "guest": {"fields": 130, "work_loops": 10_000, "fault": 0},
        },
    }


def mixed_game(rate):
    boundaries = trace(rate)

    def progress(field):
        return {"field_number": field, "cck": field * 70000, "fault": 0,
                "fields": field - 1, "work_loops": field * 30}

    return {
        "generation": 2, "renderer": "Glow WebGL",
        "display": {"pixels_per_point": 1.0, "screen_scale": "Fit"},
        "boot_first": progress(15), "guest_before": progress(30), "guest_after": progress(boundaries[-1][0]),
        "field_boundaries_ns": boundaries,
        "sample": {"warmup_start_field": 48, "start_field": 80, "end_field": boundaries[-1][0],
                   "seconds": 24.0, "speed": 4.0},
    }


def prepared_with(cases, directory, *, references=None):
    setups = {}
    for item in cases:
        inputs = {"protocol": dict(field_trace.PROTOCOL), "launch_mode": runner_peak.launch_mode(item),
                  "artifact": {"sha256": "binary"}}
        if item.platform == "browser":
            inputs["browser"] = {"version": "fixture-browser"}
        setups[item] = runner_peak.CaseSetup(directory / "executable", None, None, inputs)
    return runner_peak.Prepared(directory, SOURCE, execution.Settings(directory / "private.rom", None, None),
                          setups, cases, references, {case.suite: "synthetic digest" for case in cases})
