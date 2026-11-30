"""Check ADF writes, permissions and save restoration using Chromium file handles.

Build the browser distribution with python tools/web.py build before running.
"""

import json
import sys

from playwright.sync_api import sync_playwright

from browser_player_workflow import check_browser_disk_write_back, check_manual_restore_with_handles
from browser_test_server import serve_distribution
from browser_test_support import DIST, browser_test_output, require_distribution


def main():
    if sys.argv[1:]:
        raise SystemExit("The browser disk write-back test takes no arguments")
    if not __debug__:
        raise SystemExit("The browser disk write-back test requires Python assertions")
    require_distribution(DIST)
    with browser_test_output("browser-disk-write-back") as output:
        with serve_distribution(DIST) as url, sync_playwright() as playwright:
            chromium = playwright.chromium
            result = {
                "disk_write_back": check_browser_disk_write_back(chromium, None, url, output / "write-back"),
                "manual_restore_with_handles": check_manual_restore_with_handles(
                    chromium, None, url, output / "manual-restore",
                ),
            }
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
