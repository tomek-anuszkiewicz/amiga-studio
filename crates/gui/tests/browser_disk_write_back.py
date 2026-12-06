"""Check Chromium disk media, local restore and the native Studio transition during an ADF write.

Build the observation distribution with browser_test_support.py build before running.
"""

import json
import subprocess
import sys

from playwright.sync_api import sync_playwright

from browser_player_workflow import (
    check_archive_imports, check_browser_disk_write_back, check_manual_restore_with_handles, check_media_restore,
)
from browser_test_server import serve_distribution
from browser_test_support import OBSERVATION_DIST, REPO_ROOT, browser_test_output, chromium_options, require_distribution


def main():
    if sys.argv[1:]:
        raise SystemExit("The browser disk write-back test takes no arguments")
    if not __debug__:
        raise SystemExit("The browser disk write-back test requires Python assertions")
    require_distribution(OBSERVATION_DIST)
    with browser_test_output("browser-disk-write-back") as output:
        with serve_distribution(OBSERVATION_DIST) as url, sync_playwright() as playwright:
            chromium = playwright.chromium
            archives = output / "archives"
            archives.mkdir()
            browser = chromium.launch(**chromium_options(chromium))
            try:
                result = {
                    "archive_guest_sector_digests": check_archive_imports(browser, url, archives),
                    "media_restore": check_media_restore(browser, url, output / "manual-media"),
                }
            finally:
                browser.close()

            result.update({
                "disk_write_back": check_browser_disk_write_back(chromium, None, url, output / "write-back"),
                "manual_restore_with_handles": check_manual_restore_with_handles(
                    chromium, None, url, output / "manual-restore",
                ),
            })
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
