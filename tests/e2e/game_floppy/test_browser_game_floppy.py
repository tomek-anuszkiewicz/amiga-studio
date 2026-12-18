"""Verify same-field disk writes in a running packaged Chromium game."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from time import monotonic

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tests/e2e"))
sys.path.insert(0, str(ROOT / "crates/gui/tests"))

from browser_player_workflow import (
    FIRST_GAME_GENERATION, assert_single_worker, browser_record, disk_record, observe_video,
    persistent_player_context, start_page, wait_gameplay_input,
)
from browser_support import browser_test_output, build_browser_distribution, observed_context
from browser_test_server import serve_distribution
from frame_fixture import DISK_IDS, GAME_ID, ORIGINALS, assert_image, check_handoff, prepare_library, wait_for_handoff


def wait_for_committed_disks(page, output):
    deadline = monotonic() + 30
    rows = {}
    try:
        while monotonic() < deadline:
            rows = {disk: disk_record(page, GAME_ID, disk) for disk in DISK_IDS}
            if all(row is not None for row in rows.values()):
                return rows
            page.wait_for_timeout(25)
        raise AssertionError(f"Timed out waiting for committed disk records: {list(disk for disk in rows if rows[disk])}")
    finally:
        metadata = {disk: {key: value for key, value in row.items() if key != "bytes"} if row else None
                    for disk, row in rows.items()}
        (output / "disk-records.json").write_text(json.dumps(metadata, indent=2), encoding="utf-8")
        for disk, row in rows.items():
            if row is not None:
                (output / f"committed-{disk}.adf").write_bytes(row["bytes"])


def check_browser(chromium, output):
    game, paths = prepare_library(output)
    site = output / "dist"
    build_browser_distribution(site, game=game, observation=True)
    module = site / "index.wasm"
    package = module.read_bytes()
    assert all(original in package for original in ORIGINALS), "The package omitted an original disk image"
    with serve_distribution(site) as url, TemporaryDirectory(prefix="chrome-", dir=output) as profile:
        context = persistent_player_context(chromium, None, profile, visible=True, floppy_frame=True)
        with observed_context(context, output):
            errors = []
            page = start_page(context, url, errors, generation=FIRST_GAME_GENERATION)
            wait_gameplay_input(page, True)
            _, expected = wait_for_handoff(
                lambda: page.evaluate("observeFloppyFrame()"), output, FIRST_GAME_GENERATION,
            )
            rows = wait_for_committed_disks(page, output)
            keys = browser_record(page, "disks", None)
            assert sorted(keys) == sorted([[GAME_ID, disk] for disk in DISK_IDS]), keys
            requests = set()
            for drive, disk in enumerate(DISK_IDS):
                row = rows[disk]
                assert row["base"] == sha256(ORIGINALS[drive]).hexdigest(), disk
                assert row["revision"] == 1 and isinstance(row["request"], str) and row["request"], disk
                requests.add(row["request"])
                (output / f"expected-df{drive}.adf").write_bytes(expected[drive])
                assert_image(drive, row["bytes"], expected[drive])
            assert len(requests) == len(DISK_IDS), requests
            state = observe_video(page)
            assert state["running"] and state["generation"] == FIRST_GAME_GENERATION, state
            final = page.evaluate("observeFloppyFrame()")
            (output / "final-handoff.json").write_text(json.dumps(final, indent=2), encoding="utf-8")
            check_handoff(final, FIRST_GAME_GENERATION)
            assert_single_worker(page, errors)
    for drive, path in enumerate(paths):
        assert_image(drive, path.read_bytes(), ORIGINALS[drive])
    assert module.read_bytes() == package, "The packaged originals changed on disk"
    print("GAME-FLOPPY-01: both committed Chromium images matched their same-field recordings")
    print(json.dumps({
        "field": final["target"]["field"],
        "previous_field_cck": final["previous"]["cck"],
        "target_field_cck": final["target"]["cck"],
        "gate_lengths_cck": [gate["ticks"] for gate in final["gates"]],
        "enqueue_ccks": [event["cck"] for event in final["enqueued"]],
    }))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    if not __debug__:
        parser.error("The Chromium Game floppy case requires Python assertions")
    with browser_test_output("browser-game-floppy-01") as output, sync_playwright() as playwright:
        check_browser(playwright.chromium, output)


if __name__ == "__main__":
    main()
