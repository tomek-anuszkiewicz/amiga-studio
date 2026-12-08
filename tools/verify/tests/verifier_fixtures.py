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
    root = destination.parents[1]
    sources = (
        "tools/repository.py",
        "tools/artifacts/verification_case_report.py",
        "tools/test_launchers/run_rust_tests.py",
        "tools/test_launchers/run_python_unit_tests.py",
        "tests/fps/__init__.py",
        "tests/fps/selection.py",
        ".config/nextest.toml",
    )
    for name in sources:
        target = root / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(VERIFY_ROOT.parents[1] / name, target)
