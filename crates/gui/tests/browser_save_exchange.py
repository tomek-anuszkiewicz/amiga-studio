"""Exchange one generated save through Chromium, native Studio and Chromium."""

import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright

from browser_player_workflow import (
    check_media_restore,
    check_native_exchange,
    check_native_export,
)
from browser_test_server import serve_distribution
from browser_test_support import DIST, REPO_ROOT, TEMP_ROOT, chromium_options


EDITED_D7 = 0x1234ABCD


def run(output):
    if not (DIST / "index.html").is_file():
        raise FileNotFoundError("Build the browser distribution with python tools/web.py build")

    media = output / "media"
    with serve_distribution(DIST) as url, sync_playwright() as playwright:
        browser = playwright.chromium.launch(**chromium_options(playwright.chromium))
        try:
            media_result = check_media_restore(browser, url, media)
            subprocess.run(
                [
                    "cargo", "run", "--locked", "-p", "gui", "--example", "browser-save-exchange",
                    "--", str(media), str(EDITED_D7),
                ],
                cwd=REPO_ROOT,
                check=True,
            )
            check_native_export(media / "native-unchanged.json")
            native_output = output / "native-exchange"
            native_output.mkdir()
            native_result = check_native_exchange(
                browser, url, media / "native.json", native_output, edited_d7=EDITED_D7,
            )
            return {"browser": browser.version, "media_restore": media_result,
                    "native_exchange": native_result, "edited_d7": EDITED_D7}
        finally:
            browser.close()


def main():
    if sys.argv[1:]:
        raise SystemExit("The browser save exchange takes no arguments")
    if not __debug__:
        raise SystemExit("The browser save exchange requires Python assertions")
    TEMP_ROOT.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix="browser-save-exchange-", dir=TEMP_ROOT) as directory:
        output = Path(directory)
        try:
            result = run(output)
        except Exception:
            failure = output.with_name(output.name + "-failure")
            output.rename(failure)
            print(f"Browser save exchange diagnostics: {failure.relative_to(REPO_ROOT)}", file=sys.stderr)
            raise
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
