"""Check Chromium ADF write-back and the native Studio transition during an ADF write.

Build the browser distribution with python tools/web.py build before running.
"""

import json
import subprocess
import sys

from playwright.sync_api import sync_playwright

from browser_player_workflow import check_browser_disk_write_back, check_manual_restore_with_handles
from browser_test_server import serve_distribution
from browser_test_support import DIST, REPO_ROOT, browser_test_output, require_distribution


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
        subprocess.run(
            [
                sys.executable, "tools/verify/run_rust_tests.py", "--",
                "cargo", "nextest", "run", "--locked", "-p", "gui",
                "--features", "desktop-app-tests", "--test", "test_player_drives",
                "-E", "test(=delayed_write::game_waits_for_the_real_adf_commit_before_opening_studio)",
                "--no-tests", "fail",
            ],
            cwd=REPO_ROOT,
            stdout=sys.stderr,
            check=True,
        )
        result["native_studio_switch"] = "passed"
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
