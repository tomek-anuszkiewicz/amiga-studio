"""Select FPS benchmark cases and describe their workloads."""

from dataclasses import dataclass


@dataclass(frozen=True)
class Case:
    suite: str
    id: str
    platform: str
    group: str
    workload: str
    description: str


MIXED_LOAD_FPS = "mixed_load_fps"
FLOPPY_FPS = "floppy_fps"
MIXED_LOAD_FPS_CASES = (
    Case(MIXED_LOAD_FPS, "MX-FPS-01", "native", "engine", "mixed_load",
         "Run Mixed Load in the uncapped machine loop."),
    Case(MIXED_LOAD_FPS, "MX-FPS-02", "native", "game", "mixed_load",
         "Boot Mixed Load from the native Library and measure Game at 4×."),
    Case(MIXED_LOAD_FPS, "MX-FPS-03", "browser", "engine", "mixed_load",
         "Measure Mixed Load in a headless worker and verify matching native guest work."),
    Case(MIXED_LOAD_FPS, "MX-FPS-04", "browser", "game", "mixed_load",
         "Boot Mixed Load in browser Game at 4×."),
)
FLOPPY_FPS_CASES = (
    Case(FLOPPY_FPS, "FL-FPS-01", "native", "engine", "read",
         "Read and verify two alternating disk sectors."),
    Case(FLOPPY_FPS, "FL-FPS-02", "native", "game", "read",
         "Boot the read workload from the native Library in fullscreen Game at 4×."),
    Case(FLOPPY_FPS, "FL-FPS-03", "browser", "engine", "read",
         "Read and verify two alternating sectors in a headless worker."),
    Case(FLOPPY_FPS, "FL-FPS-04", "browser", "game", "read",
         "Boot the read workload in fullscreen browser Game at 4×."),
    Case(FLOPPY_FPS, "FL-FPS-05", "native", "engine", "write",
         "Write a scratch sector and check the resulting disk image."),
    Case(FLOPPY_FPS, "FL-FPS-06", "native", "game", "write",
         "Write a scratch sector in fullscreen Game at 4× and verify the managed Library disk."),
    Case(FLOPPY_FPS, "FL-FPS-07", "browser", "engine", "write",
         "Write and verify a scratch sector in a headless worker."),
    Case(FLOPPY_FPS, "FL-FPS-08", "browser", "game", "write",
         "Write a scratch sector in fullscreen browser Game at 4× and verify the saved disk."),
    Case(FLOPPY_FPS, "FL-FPS-09", "native", "engine", "inserted_stopped",
         "Keep an inserted disk stopped and verify inactive READY."),
    Case(FLOPPY_FPS, "FL-FPS-10", "browser", "engine", "inserted_stopped",
         "Keep an inserted disk stopped in a headless worker."),
    Case(FLOPPY_FPS, "FL-FPS-11", "native", "engine", "inserted_spinning",
         "Turn an inserted disk and verify READY and advancing spindle angle."),
    Case(FLOPPY_FPS, "FL-FPS-12", "browser", "engine", "inserted_spinning",
         "Turn an inserted disk in a headless worker."),
    Case(FLOPPY_FPS, "FL-FPS-13", "native", "engine", "ejected_spinning",
         "Eject a disk and keep the empty drive turning with READY inactive."),
    Case(FLOPPY_FPS, "FL-FPS-14", "browser", "engine", "ejected_spinning",
         "Keep the empty drive turning after ejecting the disk in a headless worker."),
)
CASES = MIXED_LOAD_FPS_CASES + FLOPPY_FPS_CASES
SUITES = (MIXED_LOAD_FPS, FLOPPY_FPS, "all")
GROUPS = ("engine", "game")
PLATFORMS = ("native", "browser", "all")


def resolve_selection(target, group, platform):
    if target in SUITES:
        suite = target
        selector = None if group == "all" else group
    else:
        case = next((case for case in CASES if case.id == target), None)
        if case is None:
            raise ValueError(f"Unknown FPS suite or case ID {target!r}. Choose a case ID or one of: {', '.join(SUITES)}.")
        if group not in ("all", case.group):
            raise ValueError(f"FPS case {case.id} belongs to the {case.group} group, so it cannot run with {group}.")
        suite, selector = case.suite, case.id
    if platform is None:
        platform = "native" if target == FLOPPY_FPS else "all"
    # Keep the platform value used in existing worker arguments and reports.
    return suite, selector, "both" if platform == "all" else platform


def select_cases(suite, selector=None, platform=None):
    if suite not in SUITES:
        raise ValueError(f"Unknown FPS suite {suite!r}. Choose {', '.join(SUITES)}.")
    if platform is None:
        platform = "native" if suite == FLOPPY_FPS and selector in (None, *GROUPS) else "all"
    elif platform == "both":
        platform = "all"
    if platform not in PLATFORMS:
        raise ValueError(f"Unknown FPS platform {platform!r}. Choose {', '.join(PLATFORMS)}.")
    in_suite = [case for case in CASES if suite in ("all", case.suite)]
    if selector is not None and selector not in GROUPS and not any(
        case.id == selector for case in in_suite
    ):
        raise ValueError(f"Unknown FPS case or group {selector!r} in suite {suite!r}.")
    selected = tuple(case for case in in_suite
                     if (selector is None or selector in (case.id, case.group))
                     and platform in ("all", case.platform))
    if not selected:
        raise ValueError(f"The FPS selection {suite} {selector or ''} has no {platform} cases.")
    return selected
