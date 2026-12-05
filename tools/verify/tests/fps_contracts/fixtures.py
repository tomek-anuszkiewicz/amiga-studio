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
