"""Install Verify and its FPS package in a fixture checkout."""

from pathlib import Path
import shutil


VERIFY_ROOT = Path(__file__).resolve().parents[2]


def copy_verifier(root):
    fixture_verify = root / "tools/verify"
    fixture_verify.mkdir(parents=True)
    for script in VERIFY_ROOT.glob("*.py"):
        shutil.copyfile(script, fixture_verify / script.name)
    shutil.copytree(VERIFY_ROOT / "fps", fixture_verify / "fps", ignore=shutil.ignore_patterns("__pycache__"))
    return fixture_verify / "verify.py"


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
