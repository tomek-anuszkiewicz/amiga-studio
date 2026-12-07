"""Check Chromium disk media, local restore and guest ADF writes.

Build the observation distribution with python tests/e2e/browser_support.py build before running.
"""

import argparse
import json
from pathlib import Path
import sys

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tests/e2e"))
sys.path.insert(0, str(ROOT / "crates/gui/tests"))

from browser_player_workflow import (
    check_archive_imports, check_browser_disk_write_back, check_manual_restore_with_handles, check_media_restore,
)
from browser_test_server import serve_distribution
from browser_support import OBSERVATION_DIST, browser_test_output, chromium_options, require_distribution


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--visible", action="store_true", default=True, help="Open a Chromium window (default)")
    args = parser.parse_args()
    if not __debug__:
        raise SystemExit("The browser disk write-back test requires Python assertions")
    require_distribution(OBSERVATION_DIST)
    with browser_test_output("browser-disk-write-back") as output:
        with serve_distribution(OBSERVATION_DIST) as url, sync_playwright() as playwright:
            chromium = playwright.chromium
            archives = output / "archives"
            archives.mkdir()
            browser = chromium.launch(**chromium_options(chromium, visible=args.visible))
            try:
                result = {
                    "archive_guest_sector_digests": check_archive_imports(browser, url, archives),
                    "media_restore": check_media_restore(browser, url, output / "manual-media"),
                }
            finally:
                browser.close()

            result.update({
                "disk_write_back": check_browser_disk_write_back(
                    chromium, None, url, output / "write-back", visible=args.visible,
                ),
                "manual_restore_with_handles": check_manual_restore_with_handles(
                    chromium, None, url, output / "manual-restore", visible=args.visible,
                ),
            })
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
