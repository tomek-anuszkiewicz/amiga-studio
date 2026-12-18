"""Verify same-field disk writes in a running native Library game."""

import argparse
import json
from pathlib import Path
import sys
from time import monotonic

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tests/e2e"))
sys.path.insert(0, str(ROOT / "crates/gui/tests"))

from frame_fixture import GAME_ID, assert_image, check_handoff, prepare_library, wait_for_handoff
from native_support import build_native, evidence_directory, native_window


def wait_for_publication(window, output, handoff, generation):
    remaining = set(range(len(handoff["ready"])))
    reports = {}
    deadline = monotonic() + 30
    try:
        while remaining and monotonic() < deadline:
            for drive in sorted(remaining):
                report = window.request("disk_settlement", drive=drive)
                if report is None:
                    continue
                reports[drive] = report
                assert report["generation"] == generation, report
                assert report["mount_id"] == handoff["ready"][drive]["mount_id"], report
                assert report["recordings"] == 1 and not report["write_failed"], report
                if not report["pending"]:
                    remaining.remove(drive)
        assert not remaining, f"Native disk publication still pending: {reports}"
    finally:
        (output / "disk-settlement.json").write_text(json.dumps(reports, indent=2), encoding="utf-8")


def check_native(executable, output, paths):
    with native_window(executable, output, "game-floppy") as window:
        window.wait(screen="Library", game=GAME_ID, idle=True)
        window.request("start_floppy_frame_observation")
        window.request("start_game")
        running = {"screen": "Session", "view": "ScreenOnly", "active_game": GAME_ID, "running": True}
        generation = window.wait(**running)["generation"]
        handoff, expected = wait_for_handoff(
            lambda: window.request("floppy_frame_observation"), output, generation,
        )
        wait_for_publication(window, output, handoff, generation)
        for drive, (path, image) in enumerate(zip(paths, expected, strict=True)):
            (output / f"expected-df{drive}.adf").write_bytes(image)
            assert_image(drive, path.read_bytes(), image)
        window.wait(**running, generation=generation, idle=True)
        final = window.request("floppy_frame_observation")
        (output / "final-handoff.json").write_text(json.dumps(final, indent=2), encoding="utf-8")
        check_handoff(final, generation)
    print("GAME-FLOPPY-01: both native files matched their same-field recordings")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--executable", type=Path, help="Use an existing native-app-tests build")
    args = parser.parse_args()
    if not __debug__:
        parser.error("The native Game floppy case requires Python assertions")
    output = evidence_directory("native-game-floppy-01")
    _, paths = prepare_library(output)
    executable = args.executable.resolve() if args.executable else build_native()
    check_native(executable, output, paths)


if __name__ == "__main__":
    main()
