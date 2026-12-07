"""Make the repository tools and FPS suites available to these contracts."""

from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[3]
for directory in (ROOT, ROOT / "tests", ROOT / "tools/verify"):
    if str(directory) not in sys.path:
        sys.path.insert(0, str(directory))
