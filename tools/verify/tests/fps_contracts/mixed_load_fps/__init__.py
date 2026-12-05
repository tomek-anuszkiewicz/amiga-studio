"""Discovery paths for the Mixed Load FPS contracts."""

from pathlib import Path
import sys


TESTS_ROOT = Path(__file__).resolve().parents[2]
VERIFY_ROOT = TESTS_ROOT.parent
sys.path[:0] = [str(VERIFY_ROOT), str(TESTS_ROOT)]
