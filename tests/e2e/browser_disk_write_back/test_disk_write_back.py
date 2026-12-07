"""Check packaged Player progress, guest ADF writes and committed disk images."""

import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tests/e2e"))
sys.path.insert(0, str(ROOT / "crates/gui/tests"))

from browser_player_workflow import run
from browser_support import browser_test_output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--visible", action="store_true", default=True, help="Open a Chromium window (default)")
    args = parser.parse_args()
    if not __debug__:
        raise SystemExit("The browser disk write-back test requires Python assertions")
    with browser_test_output("browser-disk-write-back") as output:
        result = run(None, output, visible=args.visible)
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
