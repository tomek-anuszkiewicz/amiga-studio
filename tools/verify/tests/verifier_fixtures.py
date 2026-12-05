"""Copy the verifier CLI and its startup dependencies into a test workspace."""

from pathlib import Path
import shutil


VERIFY_ROOT = Path(__file__).resolve().parents[1]


def copy_verifier_cli(destination, *, modules=None):
    destination.mkdir(parents=True, exist_ok=True)
    scripts = VERIFY_ROOT.glob("*.py") if modules is None else (
        VERIFY_ROOT / f"{name}.py" for name in modules
    )
    for script in scripts:
        shutil.copyfile(script, destination / script.name)
    package = destination / "fps"
    package.mkdir()
    for name in ("__init__.py", "selection.py"):
        shutil.copyfile(VERIFY_ROOT / "fps" / name, package / name)
