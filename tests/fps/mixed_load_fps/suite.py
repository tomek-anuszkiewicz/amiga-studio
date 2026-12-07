"""Identify Mixed Load inputs and validate the guest and Game observations."""

from tools.repository import REPO_ROOT

from ..execution import positive_number
from ..field_trace import HORIZON_NS, SECOND_NS

FIXTURES = REPO_ROOT / "tests/fps/mixed_load_fps/fixtures"
PROGRAM = FIXTURES / "program.bin"
ADF = FIXTURES / "mixed_load_fps.adf"
WARMUP = 32
FIELDS = 120
GAME_SPEED = 4.0
GAME_CAP_WARNING_FPS = 190
GAME_PROGRESS_COUNTERS = ("cck", "field_number", "fields", "work_loops")
GAME_PROGRESS_KEYS = ("boot_first", "guest_before", "guest_after")
NATIVE_GAME_INTERRUPTION_EVENTS = {
    "focus_lost": "window lost focus",
    "pointer_moved": "pointer moved",
    "pointer_button": "pointer button input arrived",
    "pointer_scroll": "pointer scroll input arrived",
    "keyboard_input": "keyboard input arrived",
    "touch_input": "touch input arrived",
    "window_input": "window input arrived",
}
NATIVE_GAME_INTERRUPTION_STAGES = {"guest_startup": "guest startup", "warmup": "warmup", "timing": "timing"}


def check_progress(report):
    before, after = report["guest_before"], report["guest_after"]
    if (before["fault"] != 0 or after["fault"] != 0
            or before["fields"] >= after["fields"] or before["work_loops"] >= after["work_loops"]):
        raise ValueError("Guest counters failed to advance or guest fault flag is set")


def unsigned_64(value):
    return type(value) is int and 0 <= value < (1 << 64)


def check_game_observation(observation):
    if not isinstance(observation, dict) or any(
        not unsigned_64(observation.get(key))
        for key in (*GAME_PROGRESS_COUNTERS, "fault")
    ):
        raise ValueError("Incomplete Game boot or post-timing observation")
    if observation["fault"]:
        raise ValueError("Game guest fault flag is set")


def check_game_advances(before, after):
    if any(before[key] >= after[key] for key in GAME_PROGRESS_COUNTERS):
        raise ValueError("Game boot or post-timing counters failed to advance")


def game_sample(result):
    seconds_required = HORIZON_NS // SECOND_NS
    if result.get("error"):
        raise RuntimeError(result["error"])
    generation, sample = result.get("generation"), result.get("sample")
    if not unsigned_64(generation) or generation <= 1 or not isinstance(sample, dict):
        raise ValueError("Expected a fresh Game generation and a timed interval")
    warmup_start, start, end = (sample.get(key) for key in (
        "warmup_start_field", "start_field", "end_field",
    ))
    seconds = sample.get("seconds")
    if not all(unsigned_64(field) for field in (warmup_start, start, end)):
        raise ValueError("Expected completed-field boundary counts for the Game interval")
    if not positive_number(seconds) or seconds < seconds_required:
        raise ValueError(f"Expected a Game interval of at least {seconds_required} seconds")
    if sample.get("speed") != GAME_SPEED:
        raise ValueError("Expected the Game interval at 4x speed")

    observed = [result.get(key) for key in GAME_PROGRESS_KEYS]
    for observation in observed:
        check_game_observation(observation)
    for before, after in zip(observed, observed[1:]):
        check_game_advances(before, after)
    _, before, after = observed
    if not before["field_number"] <= warmup_start <= start <= end <= after["field_number"]:
        raise ValueError("Game field boundaries regressed or fall outside guest observations")
    if start - warmup_start < WARMUP:
        raise ValueError(f"Expected at least {WARMUP} completed Game fields before timing")
    return sample


def check_interrupted_game(report, event, stage):
    # Treat a reported timed interval as evidence even if it is marked interrupted.
    if report.get("sample") is not None:
        game_sample(report)
        raise ValueError("Interrupted Game returned a timed sample")
    observations = [report.get(key) for key in GAME_PROGRESS_KEYS]
    for observation in observations:
        if observation is not None:
            check_game_observation(observation)
    generation = report.get("generation")
    if event == "initial_focus_timeout" and stage == "initial_focus":
        if generation != 0 or any(item is not None for item in observations) or report.get("display") is not None:
            raise ValueError("Initial focus timeout contained evidence of a launched guest")
        return "initial focus deadline expired"
    if event not in NATIVE_GAME_INTERRUPTION_EVENTS or stage not in NATIVE_GAME_INTERRUPTION_STAGES:
        raise ValueError("Unrecognized native Game interruption")
    if not unsigned_64(generation) or generation <= 1:
        raise ValueError("Interrupted Game did not confirm a fresh generation")
    first, before, after = observations
    if (first is None) != (before is None) or (before is not None and after is None):
        raise ValueError("Incomplete interrupted Game boot observations")
    if stage != "guest_startup" and (before is None or report.get("display") is None):
        raise ValueError("Missing Game boot or display evidence for the interrupted measurement")
    if before is not None:
        check_game_advances(first, before)
        if stage == "timing":
            check_game_advances(before, after)
        elif any(before[key] > after[key] for key in GAME_PROGRESS_COUNTERS):
            raise ValueError("Interrupted Game guest counters went backwards")
    return f"{NATIVE_GAME_INTERRUPTION_EVENTS[event]} during {NATIVE_GAME_INTERRUPTION_STAGES[stage]}"
